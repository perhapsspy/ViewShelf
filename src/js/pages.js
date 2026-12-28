/* Streaming page loader + display/original variant (maxDim) wiring. */
// <imports>
import { t } from './i18n.js';
import { PasswordCancelled, withPasswordRetry } from './password.js';
import { $, els, hooks, reader, settings, zoom } from './state.js';
import { friendlyError, logEvent, toast } from './util.js';
import { bucketMaxDim } from './virtual.js';
// </imports>

/* ---------- streaming page loader ----------
   Archive books open from the entry listing only; page images are
   extracted on demand. Priority: the page on screen (urgent) preempts
   prefetch, and jumping cancels whatever extraction is in flight.
   Requests are batched into one backend call (one 7z run), which keeps
   solid 7z/RAR windows to a single pass over the solid block. */
/* ---------- page image variants (display downscale vs original) ----------
   Streaming pages can be extracted at a display size (backend
   PageRequest.maxDim, bucketed from viewport x devicePixelRatio) or
   at original size. Original is required for fit-original, zoom > 1,
   and the magnifier; fit modes and scroll mode use the display
   variant. Each page keeps every fetched variant URL (page.urls);
   page.url/page.urlVariant mirror the best one for legacy checks.
   Folder books arrive with original asset URLs and are not
   downscaled (no backend extraction step to cap). */
export const ORIGINAL_VARIANT = { key: 'original', maxDim: null, rank: Infinity };
export function displayVariant(needPx) {
  const maxDim = bucketMaxDim(needPx);
  return { key: `d${maxDim}`, maxDim, rank: maxDim };
}
export function variantRank(key) {
  if (key === 'original') return Infinity;
  return parseInt(String(key || '').slice(1), 10) || 0;
}
function refreshPageUrl(page) {
  let bestKey = null;
  let bestUrl = null;
  for (const [key, url] of Object.entries(page.urls || {})) {
    if (url && (bestKey === null || variantRank(key) > variantRank(bestKey))) {
      bestKey = key;
      bestUrl = url;
    }
  }
  page.url = bestUrl;
  page.urlVariant = bestKey;
}
export function initPageVariants(pages) {
  for (const page of pages || []) {
    page.urls = page.urls || {};
    if (page.url && !page.urls.original) page.urls.original = page.url;
    refreshPageUrl(page);
  }
}
export function pageBestUrl(page) {
  if (!page) return null;
  if (!page.urls) initPageVariants([page]);
  return page.url || null;
}
export function pageSatisfies(page, variant) {
  return !!page && variantRank(page.urlVariant) >= variant.rank;
}
export function storePageUrl(page, variant, url) {
  page.urls = page.urls || {};
  page.urls[variant.key] = url;
  page.failed = false;
  page.unsupported = false;
  if (page._variantFailed === variant.key) page._variantFailed = null;
  refreshPageUrl(page);
}
export function dropPageUrl(page, key) {
  if (page && page.urls && key) delete page.urls[key];
  if (page) refreshPageUrl(page);
}
/* Which variant the current view needs. Preload ignores transient
   zoom (next pages at display size; zooming into them upgrades). */
export function desiredVariant(opts = {}) {
  const dpr = window.devicePixelRatio || 1;
  const estRatio = (reader && reader.sampleRatio) || 1.4; // height/width
  const tallFactor = Math.max(estRatio, 1);
  // Backend maxDim caps the LONG side. For very tall pages the
  // largest bucket would shrink the width far below display size;
  // those pages are better served original than blurred.
  const widthGuard = (dispW) => {
    const variant = displayVariant(dispW * tallFactor * dpr);
    return variant.maxDim < dispW * dpr * estRatio * 0.5
      ? ORIGINAL_VARIANT : variant;
  };
  if (reader && reader.mode === 'webtoon') {
    const colW = Math.min(settings.webtoonWidth || 900,
      els.webtoonStage.clientWidth || settings.webtoonWidth || 900);
    return widthGuard(colW);
  }
  if (settings.fit === 'original' || settings.magnifier
      || (!opts.forPreload && zoom > 1)) {
    return ORIGINAL_VARIANT;
  }
  const w = els.bookStage.clientWidth || window.innerWidth || 1280;
  const h = els.bookStage.clientHeight || window.innerHeight || 800;
  const dispW = w / (settings.spread ? 2 : 1);
  let need;
  if (settings.fit === 'width') return widthGuard(dispW);
  else if (settings.fit === 'height') {
    need = h * Math.min(Math.max(1 / estRatio, 1), 2) * dpr;
  } else need = Math.max(dispW, h) * dpr; // fit screen (contain)
  return displayVariant(need);
}
function markVariantFailed(book, indices, variant) {
  for (const i of indices) {
    const page = book.pages[i];
    if (!page) continue;
    page._variantFailed = variant.key;
    // A failed upgrade must not blank a page that already shows a
    // smaller variant; only url-less pages become click-to-retry.
    if (!pageBestUrl(page)) page.failed = true;
  }
}

/* One backend extraction call is bounded by page count AND
   declared bytes: on a slow card, eight 25MB pages in one call
   meant the visible page waited for all of them (extraction +
   downscale) before anything showed. Urgent work also never
   merges with prefetch (see pumpPageQueue). */
export const MAX_PAGE_BATCH_PAGES = 8;
export const MAX_PAGE_BATCH_BYTES = 96 * 1024 * 1024;
/* Frontend watchdog for one extraction call, scaled by declared
   size at ~1MB/s (removable-media floor) with a 5-minute base.
   The old flat 300s killed legit slow-card extractions the
   backend (activity-aware, up to 30min) would have finished,
   and the pages were then marked failed. */
export function pageExtractTimeoutMs(totalBytes) {
  const scaled = 240000 + Math.max(0, totalBytes || 0) / 1024;
  return Math.min(3600000, Math.max(300000, scaled));
}
export let pageLoadGen = 0;
export const pageQueue = [];
export let pageActive = null;

export function setPageLoading(on) {
  const el = $('pageLoading');
  if (el) el.classList.toggle('hidden', !on);
}
export function cancelPageWork() {
  pageLoadGen += 1;
  while (pageQueue.length) pageQueue.shift().resolve(false);
  if (pageActive) {
    pageActive.cancelled = true;
    window.viewer.cancelPages().catch(() => {});
  }
  setPageLoading(false);
}
export function ensurePages(indices, urgent = false, variant = desiredVariant()) {
  /* Resolves true when extraction work was queued OR was already
     in flight for these pages and has now settled; false only
     when there was nothing to wait for (satisfied/failed) or the
     work was dropped/cancelled. Returning immediately for an
     already-queued page was the frontier freeze: the reader drew
     its placeholder, the prefetch batch completed later, and
     nobody re-rendered — "페이지 불러오는 중…" forever from the
     page where reading caught up with prefetch (large PNG books
     reach that frontier easily). Waiting for the real settle is
     not the v2.9.1 microtask loop: re-runs happen once per
     backend call, and by then the page is satisfied or failed. */
  if (!reader || !reader.streaming) return Promise.resolve(false);
  const coveringTask = (i) => {
    if (pageActive && pageActive.book === reader
        && pageActive.variant.rank >= variant.rank
        && pageActive.indices.includes(i)) return pageActive;
    return pageQueue.find((task) => task.book === reader
      && task.variant.rank >= variant.rank && task.indices.includes(i)) || null;
  };
  const waits = [];
  const waited = new Set();
  const missing = [...new Set(indices)]
    .filter((i) => {
      if (i < 0 || i >= reader.pages.length) return false;
      const page = reader.pages[i];
      if (pageSatisfies(page, variant)) return false;
      if (page._variantFailed === variant.key) return false;
      if (page.failed && !pageBestUrl(page)) return false;
      const covering = coveringTask(i);
      if (covering) {
        // The visible page must not wait behind queued prefetch
        // batches: promote its task so the pump takes it next.
        if (urgent && covering !== pageActive) covering.urgent = true;
        if (!waited.has(covering)) {
          waited.add(covering);
          waits.push(covering.promise);
        }
        return false;
      }
      return true;
    });
  if (!missing.length && !waits.length) return Promise.resolve(false);
  // The page on screen goes first within an urgent request
  // (webtoon load ranges arrive in index order, current page
  // somewhere in the middle).
  if (urgent) {
    missing.sort((a, b) => Math.abs(a - reader.page) - Math.abs(b - reader.page));
  }
  // Bound the queue: drop oldest non-urgent prefetch tasks.
  while (pageQueue.length >= 64) {
    const at = pageQueue.findIndex((task) => !task.urgent);
    if (at < 0) break;
    pageQueue.splice(at, 1)[0].resolve(false);
  }
  // Chunk into bounded backend calls (count + declared bytes);
  // the caller's promise resolves when every chunk settles.
  const chunks = [];
  let chunk = [];
  let chunkBytes = 0;
  for (const i of missing) {
    const size = reader.pages[i].size || 0;
    if (chunk.length && (chunk.length >= MAX_PAGE_BATCH_PAGES
        || chunkBytes + size > MAX_PAGE_BATCH_BYTES)) {
      chunks.push(chunk);
      chunk = [];
      chunkBytes = 0;
    }
    chunk.push(i);
    chunkBytes += size;
  }
  if (chunk.length) chunks.push(chunk);
  for (const chunkIndices of chunks) {
    const task = {
      indices: chunkIndices, urgent, variant,
      gen: pageLoadGen, book: reader,
    };
    task.promise = new Promise((resolve) => { task.resolve = resolve; });
    pageQueue.push(task);
    waits.push(task.promise);
  }
  if (urgent && pageActive && !pageActive.urgent
      && missing.some((i) => !pageActive.indices.includes(i)
        || pageActive.variant.rank < variant.rank)) {
    // User-visible page preempts prefetch: kill its 7z child now.
    pageActive.cancelled = true;
    window.viewer.cancelPages().catch(() => {});
  }
  pumpPageQueue();
  return Promise.all(waits).then((settled) => settled.some(Boolean));
}
export async function pumpPageQueue() {
  if (pageActive) return;
  // Drop stale tasks (book changed / jump cancelled them).
  for (let i = pageQueue.length - 1; i >= 0; i -= 1) {
    if (pageQueue[i].gen !== pageLoadGen || pageQueue[i].book !== reader) {
      pageQueue.splice(i, 1)[0].resolve(false);
    }
  }
  if (!pageQueue.length) { setPageLoading(false); return; }
  pageQueue.sort((a, b) => Number(b.urgent) - Number(a.urgent));
  const batch = [pageQueue.shift()];
  const indices = [...batch[0].indices];
  const batchBytes = () => indices.reduce(
    (sum, i) => sum + (batch[0].book.pages[i].size || 0), 0);
  // Merge queued work into the same extraction run, bounded by
  // count and bytes. An urgent batch NEVER absorbs prefetch:
  // the visible page must not wait for neighbour extraction +
  // downscale on slow media. Prefetch may absorb urgent work
  // queued behind it only when it is the same pages (already
  // covered by the covering-task wait); in practice urgent preempts.
  while (pageQueue.length && indices.length < MAX_PAGE_BATCH_PAGES) {
    const next = pageQueue[0];
    if (next.book !== batch[0].book) break;
    if (next.variant.key !== batch[0].variant.key) break;
    if (batch[0].urgent && !next.urgent) break;
    const nextBytes = next.indices.reduce(
      (sum, i) => sum + (next.book.pages[i].size || 0), 0);
    if (batchBytes() + nextBytes > MAX_PAGE_BATCH_BYTES) break;
    batch.push(pageQueue.shift());
    for (const i of next.indices) if (!indices.includes(i)) indices.push(i);
  }
  // Dequeue recheck: pages satisfied/failed since queueing drop out.
  for (let i = indices.length - 1; i >= 0; i -= 1) {
    const page = batch[0].book.pages[indices[i]];
    if (!page || pageSatisfies(page, batch[0].variant)
        || page._variantFailed === batch[0].variant.key) indices.splice(i, 1);
  }
  if (!indices.length) {
    for (const task of batch) task.resolve(true);
    return pumpPageQueue();
  }
  const active = {
    indices, urgent: batch.some((t) => t.urgent), cancelled: false,
    book: batch[0].book, variant: batch[0].variant,
    // Waiters who arrive mid-flight (reader catching up with
    // prefetch) settle with the batch, not immediately.
    promise: Promise.all(batch.map((t) => t.promise))
      .then((settled) => settled.some(Boolean)),
  };
  pageActive = active;
  if (active.urgent || (reader && active.indices.includes(reader.page))) setPageLoading(true);
  try {
    const requests = indices.map((i) => ({
      index: i, entry: active.book.pages[i].entry,
      size: active.book.pages[i].size || 0,
      // Display variant only; original requests omit maxDim entirely.
      ...(active.variant.maxDim ? { maxDim: active.variant.maxDim } : {}),
      ...(active.book.pages[i]._forceRetry ? { force: true } : {}),
    }));
    for (const i of indices) active.book.pages[i]._forceRetry = false;
    const fetchPages = () => {
      // A backend call that never settles must not wedge the queue
      // (and every later page) forever. Generous: solid archives can
      // legitimately take minutes. The password prompt itself is
      // outside this race, so typing time never counts. The timer
      // MUST be cleared when the call settles: left running, it
      // would fire minutes after a successful extraction and cancel
      // whatever unrelated extraction is in flight then.
      let timer = null;
      const totalBytes = requests.reduce((sum, r) => sum + (r.size || 0), 0);
      const timeout = new Promise((_, reject) => {
        timer = setTimeout(() => {
          window.viewer.cancelPages().catch(() => {});
          reject(new Error('PAGE_EXTRACT_TIMEOUT')); // internal token, classified in util.errorKind
        }, pageExtractTimeoutMs(totalBytes));
      });
      return Promise.race([
        window.viewer.getPages(
          active.book.item.path, requests, active.book.item.nestedEntry || null,
        ),
        timeout,
      ]).finally(() => clearTimeout(timer));
    };
    // A cancelled password prompt must not re-prompt on every prefetch:
    // only an explicit retry (placeholder click) asks again.
    const results = active.book.passwordDeclined
      ? await fetchPages()
      : await withPasswordRetry(fetchPages, active.book.item.name);
    if (active.book === reader) {
      const got = new Set(results.filter((r) => r.url).map((r) => r.index));
      for (const { index, url, notice } of results) {
        const page = reader.pages[index];
        if (!page) continue;
        if (url) storePageUrl(page, active.variant, url);
        if (notice === 'unsupported_format') {
          // e.g. HEIF with no shell renderer: explain once per
          // book, placeholder carries the reason after that.
          page.unsupported = true;
          page.failed = true;
          if (!active.book._unsupportedNotified) {
            active.book._unsupportedNotified = true;
            toast(t('reader.pageUnsupportedFormat'));
          }
        }
        if (notice === 'too_many_pixels') {
          // Over the decoded-pixel ceiling: withheld by the
          // backend. Explain once per book, placeholder carries
          // the reason after that.
          page.tooLarge = true;
          page.failed = true;
          if (!active.book._tooLargeNotified) {
            active.book._tooLargeNotified = true;
            toast(t('reader.pageTooLarge'));
          }
        }
      }
      // A page that could not be extracted must not spin forever:
      // mark it failed (urgent or prefetch alike) so observers stop
      // re-requesting it; the placeholder click is the retry path.
      if (!active.cancelled) {
        const missed = indices.filter((i) => !got.has(i));
        if (missed.length) {
          // Backend answered without these pages (no error):
          // log the shape so the failure is diagnosable.
          logEvent('page_extract_empty', new Error(
            `missed=${missed.length} of=${indices.length} variant=${active.variant.key}`));
        }
        markVariantFailed(reader, missed, active.variant);
      }
    }
  } catch (err) {
    if (err instanceof PasswordCancelled) {
      active.book.passwordDeclined = true;
      if (active.book === reader) {
        markVariantFailed(reader, indices, active.variant);
        if (reader.mode === 'book' && hooks.pageFailure) hooks.pageFailure();
      }
    } else if (ComicCore.passwordErrorKind(err)) {
      // Declined earlier (or prompt suppressed): fail quietly, the
      // placeholder click is the way back to the prompt.
      if (!active.cancelled && active.book === reader) {
        markVariantFailed(reader, indices, active.variant);
        if (reader.mode === 'book' && hooks.pageFailure) hooks.pageFailure();
      }
    } else if (!active.cancelled && active.book === reader
        && !String(err.message || err).includes('취소됨')) {
      markVariantFailed(reader, indices, active.variant);
      logEvent('page_extract_failed', err);
      if (active.urgent) toast(friendlyError(err, t('reader.pageLoadFailed')));
      if (reader.mode === 'book' && hooks.pageFailure) hooks.pageFailure();
    }
  } finally {
    if (pageActive === active) pageActive = null;
    for (const task of batch) task.resolve(!active.cancelled);
    if (!pageQueue.some((t) => t.urgent)) setPageLoading(false);
    pumpPageQueue();
  }
}
