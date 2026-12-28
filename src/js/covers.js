/* Library cover loading: progressive two-stage queue + observer. */
// <imports>
import { $, hooks, library, scanGen, view } from './state.js';
// </imports>

/* Cover loading is the LOWEST priority work, but fills progressively
   (v1.6.0): stage 1 asks for a 160px preview (or any cached row) so
   cells fill fast; stage 2 upgrades to 480px in the background.
   Max 4 at a time (was 2), previews always ahead of upgrades, and
   the observer prefetches well past the viewport in the scroll
   direction. Opening a book or leaving the library cancels
   everything queued and in flight (backend generation token), so
   thumbnails never compete with the book being opened.
   While a folder scan is streaming (v2.5.0) covers yield harder:
   previews only, at most 2 at a time, full upgrades stay queued
   until the scan finishes (library.js kicks pumpCoverQueue on
   scan-done/error). After a thumbnail-cache clear every cover is
   a regeneration; without this they starved the scan itself and
   the list appeared late, all at once. */
export const coverQueue = []; // {el, stage} — previews before upgrades
export let coverActive = 0;
export let coverBackendGen = 0;
export let coverCancelPromise = null;
export let coverPumpScheduled = false;
export let coverResyncForGen = -1;
const COVER_CONCURRENCY = 4;
const COVER_CONCURRENCY_SCANNING = 2;
/* Cover URL cache (item id -> {url, quality}), bounded FIFO. Virtual
   window cells are recreated as they scroll in and out; without this
   every re-entry would re-ask the backend and flash the icon. */
const coverUrlCache = new Map();
const COVER_CACHE_CAP = 1500;
function cacheCover(item, url, quality) {
  if (!item || !url) return;
  const prev = coverUrlCache.get(item.id);
  if (prev && prev.quality === 'full' && quality !== 'full') return;
  if (coverUrlCache.size >= COVER_CACHE_CAP && !coverUrlCache.has(item.id)) {
    coverUrlCache.delete(coverUrlCache.keys().next().value);
  }
  coverUrlCache.set(item.id, { url, quality });
}
/* Items whose cover URL already failed to decode once this
   session and were auto-regenerated. A poisoned cache row
   (truncated bytes stored as "full") rendered as a blank cell
   forever because nothing listened for the img error; one
   regeneration heals it, and the set keeps a genuinely
   undecodable cover from looping. */
const coverHealAttempted = new Set();
export function applyCoverUrl(el, url) {
  const cover = el.querySelector('.cover');
  if (!cover) return;
  const img = document.createElement('img');
  img.alt = '';
  img.decoding = 'async';
  img.addEventListener('error', () => {
    const item = el._item;
    if (!item || coverHealAttempted.has(item.id)) return;
    if (coverHealAttempted.size > 500) coverHealAttempted.clear();
    coverHealAttempted.add(item.id);
    refreshItemCover(item);
  }, { once: true });
  img.src = url;
  // Keep the resume progress bar and folder badge (library-cell)
  // over the cover image.
  const keep = cover.querySelectorAll
    ? [...cover.querySelectorAll('.resume-progress, .kind-badge, .dup-badge, .mark-badge, .pair-badge, .raw-badge, .video-badge')] : [];
  cover.replaceChildren(img, ...keep);
}
function queueCover(el, stage) {
  if (el._coverQueuedStage === stage) return;
  el._coverQueuedStage = stage;
  const entry = { el, stage };
  if (stage === 'preview') {
    // Previews jump ahead of pending upgrades. No per-queue sort
    // (v2.5.0): observer entries already arrive roughly in DOM
    // order, and re-sorting the preview block on every cell made
    // queueing O(n^2 log n) during a scan.
    let at = coverQueue.findIndex((q) => q.stage !== 'preview');
    if (at < 0) at = coverQueue.length;
    coverQueue.splice(at, 0, entry);
  } else {
    coverQueue.push(entry);
  }
  pumpCoverQueue();
}
function dequeueCover(el) {
  for (let i = coverQueue.length - 1; i >= 0; i -= 1) {
    if (coverQueue[i].el === el) coverQueue.splice(i, 1);
  }
  el._coverQueuedStage = null;
}
/* Observe a window cell for cover loading, or fill it instantly from
   cache. A cached preview still queues its full upgrade.
   unobserveCover is the virtualization exit path: dwell timer and
   queue entry die with the cell. */
export function observeCover(el) {
  const hit = el._item && coverUrlCache.get(el._item.id);
  if (hit) {
    applyCoverUrl(el, hit.url);
    el._coverQuality = hit.quality;
    if (hit.quality !== 'full') queueCover(el, 'full');
    return;
  }
  coverObserver.observe(el);
}
export function unobserveCover(el) {
  coverObserver.unobserve(el);
  if (el._coverTimer) { clearTimeout(el._coverTimer); el._coverTimer = null; }
  dequeueCover(el);
}
export function cancelAllCovers() {
  coverQueue.length = 0;
  coverObserver.disconnect();
  let promise;
  promise = window.viewer.cancelCovers()
    .then((gen) => { coverBackendGen = gen; })
    .catch(() => {})
    .finally(() => {
      // A newer cancel may have superseded this one; only the
      // latest clears the gate and restarts the pump.
      if (coverCancelPromise === promise) {
        coverCancelPromise = null;
        pumpCoverQueue();
      }
    });
  coverCancelPromise = promise;
  return coverCancelPromise;
}
export function pumpCoverQueue() {
  if (coverPumpScheduled) return;
  coverPumpScheduled = true;
  const run = () => {
    coverPumpScheduled = false;
    if (coverCancelPromise) return; // wait for the new generation
    const scanning = !!(library && library.scanning);
    const limit = scanning ? COVER_CONCURRENCY_SCANNING : COVER_CONCURRENCY;
    while (coverActive < limit && coverQueue.length) {
      // While scanning, full upgrades wait in queue (previews are
      // at the front, so this only stops at the upgrade block).
      const at = scanning
        ? coverQueue.findIndex((q) => q.stage === 'preview') : 0;
      if (at < 0) break;
      const { el, stage } = coverQueue.splice(at, 1)[0];
      if (el._coverQueuedStage === stage) el._coverQueuedStage = null;
      if (!el.isConnected || el._coverGen !== scanGen) continue;
      if (el._coverQuality === 'full') continue;
      coverActive += 1;
      window.viewer.getCover(el._item, coverBackendGen, stage).then((res) => {
        if (!res) return;
        cacheCover(el._item, res.url, res.quality);
        if (el.isConnected && el._coverGen === scanGen) {
          applyCoverUrl(el, res.url);
          el._coverQuality = res.quality;
          // Preview landed: queue the upgrade behind other previews.
          if (res.quality !== 'full' && view === 'library') {
            queueCover(el, 'full');
          }
        }
      }).catch((err) => {
        // Backend generation moved on (book opened meanwhile): resync
        // once per library generation and rebuild, instead of every
        // cover silently staying blank.
        if (String((err && err.message) || err).includes('COVER_STALE')
            && view === 'library' && coverResyncForGen !== scanGen) {
          coverResyncForGen = scanGen;
          cancelAllCovers().then(() => {
            if (view === 'library') if (hooks.coverResync) hooks.coverResync();
          });
        }
      }).finally(() => {
        coverActive -= 1;
        pumpCoverQueue();
      });
    }
  };
  // Short idle wait only: previews are the visible fill, not deep
  // background work. Upgrades ride the same pump behind previews.
  // While scanning, give chunk merging first claim on the main
  // thread: a longer idle timeout lets scan flushes run first.
  const timeout = library && library.scanning ? 400 : 120;
  if (window.requestIdleCallback) requestIdleCallback(run, { timeout });
  else setTimeout(run, 30);
}
/* Per-item thumbnail refresh (v2.9.1): backend drops this
   item's cached rows, the URL cache entry dies, and any live
   cell re-queues its cover at full stage. */
export async function refreshItemCover(item) {
  if (!item) return;
  coverUrlCache.delete(item.id);
  try { await window.viewer.refreshCover(item); } catch { /* regenerate anyway */ }
  const grid = $('libraryGrid');
  for (const el of (grid ? grid.children : [])) {
    if (el._item && el._item.id === item.id) {
      el._coverQuality = null;
      dequeueCover(el);
      queueCover(el, 'preview');
    }
  }
}
export const coverObserver = new IntersectionObserver((entries) => {
  for (const entry of entries) {
    const el = entry.target;
    if (entry.isIntersecting) {
      // Short dwell: items merely flung past never generate a cover;
      // anything still near the viewport after 60ms queues a preview.
      if (!el._coverQueuedStage && el._coverQuality !== 'full' && !el._coverTimer) {
        el._coverTimer = setTimeout(() => {
          el._coverTimer = null;
          if (!el.isConnected || el._coverQuality === 'full') return;
          if (view !== 'library' || el._coverGen !== scanGen) return;
          queueCover(el, el._coverQuality === 'preview' ? 'full' : 'preview');
        }, 60);
      }
    } else {
      if (el._coverTimer) { clearTimeout(el._coverTimer); el._coverTimer = null; }
      dequeueCover(el);
    }
  }
}, { root: $('libraryMain'), rootMargin: '1200px 0px' });

/* Sync the backend cover generation once at startup. After a
   WebView reload (Ctrl+R) the backend counter has moved on while
   coverBackendGen restarts at 0; without this every first cover
   failed COVER_STALE and forced a resync rebuild of the list.
   This also cancels cover work left over from the old page. */
try {
  if (window.viewer && window.viewer.cancelCovers) cancelAllCovers();
} catch { /* bridge unavailable: first cover resyncs as before */ }
