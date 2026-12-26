/* Library thumbnail size: CSS variables + anchor-preserving resize.
   Library-internal helpers arrive via registerThumbSizeContext to
   avoid a circular import with library.js. */
import { $, els, librarySelectedId, settings, view } from './state.js';
import { saveSettings } from './util.js';
import { itemRowTop } from './virtual.js';

let ctx = null;
export function registerThumbSizeContext(c) { ctx = c; }

/* Thumbnail size: CSS variable; anchor item keeps its offset. */
export let thumbSizeSaveTimer = null;
export function applyLibraryThumbSize() {
  const size = settings.libraryThumbSize;
  document.documentElement.style.setProperty('--lib-thumb-size', `${size}px`);
  const listW = Math.min(96, Math.max(32, Math.round(size * 0.35)));
  document.documentElement.style.setProperty('--lib-list-thumb-w', `${listW}px`);
  document.documentElement.style.setProperty(
    '--lib-list-thumb-h', `${Math.round(listW * 4 / 3)}px`);
  const slider = $('setLibraryThumbSize');
  if (slider) slider.value = size;
  const val = $('libraryThumbSizeVal');
  if (val) val.textContent = `${size}px`;
}

export function setLibraryThumbSize(size, anchorEl = null) {
  const next = Math.min(360, Math.max(80, Math.round(size) || 170));
  if (next === settings.libraryThumbSize) return;
  const main = els.libraryMain;
  let anchorIndex = -1;
  let offset = null;
  if (view === 'library' && ctx.libView.metrics) {
    const anchor = anchorEl && anchorEl.closest
      ? anchorEl.closest('.lib-item') : null;
    anchorIndex = anchor && anchor._index !== undefined ? anchor._index
      : ctx.indexOfItemId(librarySelectedId);
    if (anchorIndex < 0) anchorIndex = ctx.firstVisibleIndex();
    if (anchorIndex >= 0) {
      offset = itemRowTop(anchorIndex, ctx.libView.metrics.cols,
        ctx.libView.metrics.rowPitch, ctx.libTopOffset()) - main.scrollTop;
    }
  }
  settings.libraryThumbSize = next;
  applyLibraryThumbSize();
  if (view === 'library') {
    ctx.libView.metrics = ctx.currentMetrics();
    if (anchorIndex >= 0 && offset !== null) {
      main.scrollTop = itemRowTop(anchorIndex, ctx.libView.metrics.cols,
        ctx.libView.metrics.rowPitch, ctx.libTopOffset()) - offset;
    }
    ctx.renderLibraryWindow();
  }
  clearTimeout(thumbSizeSaveTimer);
  thumbSizeSaveTimer = setTimeout(() => {
    saveSettings({ libraryThumbSize: settings.libraryThumbSize });
  }, 400);
}
/* Ctrl+wheel in library resizes thumbnails. */
els.libraryMain.addEventListener('wheel', (e) => {
  if (view !== 'library' || !e.ctrlKey) return;
  e.preventDefault();
  const raw = e.deltaMode === 1 ? e.deltaY * 16 : e.deltaY;
  const step = Math.sign(raw)
    * Math.min(25, Math.max(5, Math.round(Math.abs(raw) / 20) * 5));
  const anchor = document.elementFromPoint(e.clientX, e.clientY);
  setLibraryThumbSize(settings.libraryThumbSize - step, anchor);
}, { passive: false });
