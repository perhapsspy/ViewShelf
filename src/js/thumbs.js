/* Page thumbnail drawer (thumbnail DB backed), DOM-virtualized
   (v2.7.2): cells are absolutely positioned in a full-width track
   and only the visible window (plus overscan) materializes, so a
   book with thousands of pages keeps a bounded node count. */
// <imports>
import { formatNumber, t } from './i18n.js';
import { ensurePages, pageBestUrl } from './pages.js';
import { goToPage } from './reader.js';
import { $, els, reader } from './state.js';
import { thumbCellLeft, thumbWindow } from './virtual.js';
// </imports>

/* Bounded concurrency (v2.5.0): the drawer used to fire one
   getPageThumb per visible thumb with no cap, so opening it after
   a thumbnail-cache clear launched dozens of extractions at once,
   competing with the page being read (and with library covers).
   Queue FIFO, max 3 in flight; stale entries drop at dequeue. */
const THUMB_CONCURRENCY = 3;
const thumbQueue = [];
let thumbActive = 0;
export function loadThumb(img) {
  if (!img.isConnected || img._thumbDone || img._thumbLoading
      || img._thumbQueued || !reader) return;
  img._thumbQueued = true;
  thumbQueue.push(img);
  pumpThumbQueue();
}
function pumpThumbQueue() {
  while (thumbActive < THUMB_CONCURRENCY && thumbQueue.length) {
    const img = thumbQueue.shift();
    img._thumbQueued = false;
    if (!img.isConnected || img._thumbDone) continue;
    thumbActive += 1;
    loadThumbNow(img).finally(() => {
      thumbActive -= 1;
      pumpThumbQueue();
    });
  }
}
async function loadThumbNow(img) {
  if (!img.isConnected || img._thumbDone || img._thumbLoading || !reader) return;
  const index = Number(img.dataset.index);
  const book = reader;
  const page = book.pages[index];
  if (!page) return;
  img._thumbLoading = true;
  let url = null;
  const args = book.streaming
    ? {
      archivePath: book.item.path, nestedEntry: book.item.nestedEntry || null,
      index, entry: page.entry ?? null, size: page.size ?? null, filePath: null,
    }
    : {
      archivePath: null, nestedEntry: null, index,
      entry: null, size: null, filePath: page.path || null,
    };
  if (book.streaming || page.path) {
    try {
      url = await window.viewer.getPageThumb(args);
    } catch { url = null; }
  }
  if (!img.isConnected || reader !== book) { img._thumbLoading = false; return; }
  if (!url) url = pageBestUrl(page);
  if (!url && book.streaming) {
    await ensurePages([index], false);
    if (!img.isConnected || reader !== book) { img._thumbLoading = false; return; }
    url = pageBestUrl(page);
  }
  img._thumbLoading = false;
  if (url) {
    img._thumbDone = true;
    thumbObserver.unobserve(img);
    img.src = url;
  }
  // Still no image (extraction failed): stay observed; re-entering
  // the drawer viewport retries.
}
export const thumbObserver = new IntersectionObserver((entries) => {
  for (const entry of entries) {
    const img = entry.target;
    if (entry.isIntersecting) {
      if (!img._thumbDone && !img._thumbTimer) {
        img._thumbTimer = setTimeout(() => {
          img._thumbTimer = null;
          loadThumb(img);
        }, 150);
      }
    } else if (img._thumbTimer) {
      clearTimeout(img._thumbTimer);
      img._thumbTimer = null;
    }
  }
}, { root: $('thumbDrawer'), rootMargin: '200px' });

/* Virtual window state: one track div (full scroll width) plus a
   Map of materialized cells by page index. */
let drawerBook = null;
let drawerTrack = null;
const drawerCells = new Map(); // index -> .thumb element

function makeThumbCell(i) {
  const thumb = document.createElement('div');
  thumb.className = 'thumb';
  thumb.dataset.index = String(i);
  thumb.style.left = `${thumbCellLeft(i)}px`;
  thumb.tabIndex = 0;
  thumb.setAttribute('role', 'button');
  thumb.setAttribute('aria-label', t('reader.goToPage', { page: formatNumber(i + 1) }));
  if (reader && i === reader.page) thumb.classList.add('current');
  const img = document.createElement('img');
  img.loading = 'lazy';
  img.decoding = 'async';
  img.alt = '';
  img.dataset.index = String(i);
  thumbObserver.observe(img); // DB thumb only for thumbs actually seen
  const label = document.createElement('div');
  label.textContent = String(i + 1);
  thumb.append(img, label);
  thumb.addEventListener('click', () => goToPage(i));
  thumb.addEventListener('keydown', (e) => {
    if (e.key !== 'Enter' && e.key !== ' ') return;
    e.preventDefault();
    e.stopPropagation();
    goToPage(i);
  });
  return thumb;
}

function dropThumbCell(i) {
  const thumb = drawerCells.get(i);
  if (!thumb) return;
  drawerCells.delete(i);
  const img = thumb.children[0];
  if (img) {
    if (img._thumbTimer) { clearTimeout(img._thumbTimer); img._thumbTimer = null; }
    thumbObserver.unobserve(img);
    img.removeAttribute('src'); // release the decoded bitmap
  }
  thumb.remove();
}

/* Materialize exactly the window for the current scroll position;
   cells outside it are removed (node count stays viewport-bound). */
export function renderThumbWindow() {
  if (!drawerTrack || !reader || drawerBook !== reader) return;
  const drawer = els.thumbDrawer;
  const win = thumbWindow({
    count: reader.pages.length,
    scrollLeft: drawer.scrollLeft,
    viewportW: drawer.clientWidth,
  });
  drawerTrack.style.width = `${win.totalWidth}px`;
  for (const i of [...drawerCells.keys()]) {
    if (i < win.start || i >= win.end) dropThumbCell(i);
  }
  for (let i = win.start; i < win.end; i += 1) {
    if (!drawerCells.has(i)) {
      const cell = makeThumbCell(i);
      drawerCells.set(i, cell);
      drawerTrack.appendChild(cell);
    }
  }
}

export function buildThumbs() {
  thumbObserver.disconnect();
  // Queued thumbs belong to the previous book/drawer build.
  for (const img of thumbQueue) img._thumbQueued = false;
  thumbQueue.length = 0;
  drawerCells.clear();
  els.thumbDrawer.replaceChildren();
  drawerBook = reader;
  drawerTrack = null;
  if (!reader) return;
  drawerTrack = document.createElement('div');
  drawerTrack.className = 'thumb-track';
  els.thumbDrawer.appendChild(drawerTrack);
  renderThumbWindow();
}

/* Center a page's cell in the drawer, materializing its window.
   Works even when the cell was not rendered (virtualization). */
export function scrollThumbIntoView(page) {
  if (!reader || drawerBook !== reader || !drawerTrack) return;
  const drawer = els.thumbDrawer;
  const left = thumbCellLeft(page);
  drawer.scrollLeft = Math.max(0,
    left - (drawer.clientWidth - 72) / 2);
  renderThumbWindow();
  syncThumbCurrent();
}

export function syncThumbCurrent() {
  if (!reader) return;
  for (const [i, cell] of drawerCells) {
    cell.classList.toggle('current', i === reader.page);
  }
}

let thumbScrollRaf = null;
els.thumbDrawer.addEventListener('scroll', () => {
  if (thumbScrollRaf) return;
  thumbScrollRaf = requestAnimationFrame(() => {
    thumbScrollRaf = null;
    renderThumbWindow();
  });
}, { passive: true });
window.addEventListener('resize', () => {
  if (!els.thumbDrawer.classList.contains('hidden')) renderThumbWindow();
});
