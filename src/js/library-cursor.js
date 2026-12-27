/* Library cursor (focus) coherence: see ensureLibraryCursor.
   Library-internal helpers arrive via registerCursorContext to
   avoid a circular import (same pattern as library-search.js). */
// <imports>
import { els, hooks, librarySelectedId, multiSelectedIds,
  selectionAnchorId, setSelectionAnchorId, view } from './state.js';
// </imports>
let ctx = null;
export function registerCursorContext(c) {
  ctx = c;
  if (els.grid && !els.grid._cursorKeys) {
    els.grid._cursorKeys = true;
    els.grid.addEventListener('keydown', onCursorKeydown);
  }
}
/* Library cursor: librarySelectedId IS the cursor, always
   marked (.selected) whenever items exist. DOM focus/scroll
   follow only on explicit acts (arrow keys, return from the
   reader, delete neighbour); passive renders never steal
   either. Arrow keys move it from anywhere in the library
   view, not only when a cell already has focus. */
function cursorFocusBlocked() {
  const ae = document.activeElement;
  if (!ae) return false;
  const tag = ae.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT'
      || ae.isContentEditable) return true;
  if (els.settingsPanel && !els.settingsPanel.classList.contains('hidden')) return true;
  for (const id of ['helpOverlay', 'deleteOverlay', 'passwordOverlay',
    'renameOverlay', 'tocOverlay', 'compareOverlay', 'infoOverlay', 'exifOverlay']) {
    const el = document.getElementById(id);
    if (el && !el.classList.contains('hidden')) return true;
  }
  return false;
}
export function ensureLibraryCursor(opts = {}) {
  if (view !== 'library' || !ctx.libView.items.length) return null;
  let index = ctx.indexOfItemId(librarySelectedId);
  if (index < 0) {
    index = Math.max(0, ctx.firstVisibleIndex());
    if (index >= ctx.libView.items.length) index = 0;
    ctx.markLibrarySelected(ctx.libView.items[index].id);
  } else if (!ctx.libView.nodes.get(index)
      || !ctx.libView.nodes.get(index).classList.contains('selected')) {
    ctx.markLibrarySelected(librarySelectedId);
  }
  /* Default: mark only. Scrolling/focus are explicit acts
     (v2.8.5) — renders, scan chunks and filter changes must not
     yank the scroll position or steal focus from search/buttons.
     opts.focus is for keyboard movement, returning from the
     reader, and the delete neighbour. */
  if (!opts.focus || cursorFocusBlocked()) {
    return ctx.libView.items[index];
  }
  const ae = document.activeElement;
  const focusedCell = ae && ae.closest ? ae.closest('.lib-item') : null;
  if (focusedCell && focusedCell._item
      && focusedCell._item.id === librarySelectedId && !opts.force) {
    return ctx.libView.items[index];
  }
  const el = ctx.ensureLibraryItemVisible(librarySelectedId);
  if (el) el.focus({ preventScroll: true });
  return ctx.libView.items[index];
}
function moveLibraryCursor(key, shiftKey) {
  const cols = (ctx.libView.metrics && ctx.libView.metrics.cols) || 1;
  const count = ctx.libView.items.length;
  if (!count) return;
  let next = ctx.indexOfItemId(librarySelectedId);
  if (next < 0) next = Math.max(0, ctx.firstVisibleIndex());
  else if (key === 'ArrowLeft') next -= 1;
  else if (key === 'ArrowRight') next += 1;
  else if (key === 'ArrowUp') next -= cols;
  else if (key === 'ArrowDown') next += cols;
  else if (key === 'Home') next = 0;
  else if (key === 'End') next = count - 1;
  next = Math.min(Math.max(next, 0), count - 1);
  const item = ctx.libView.items[next];
  if (shiftKey && key.startsWith('Arrow')) {
    const anchorId = selectionAnchorId || librarySelectedId || item.id;
    if (!selectionAnchorId) setSelectionAnchorId(anchorId);
    multiSelectedIds.clear();
    for (const id of ComicCore.selectionRangeIds(
      ctx.libView.items, anchorId, item.id)) {
      multiSelectedIds.add(id);
    }
    if (hooks.selectionChanged) hooks.selectionChanged();
  }
  ctx.markLibrarySelected(item.id);
  const el = ctx.ensureLibraryItemVisible(item.id);
  if (el) el.focus({ preventScroll: true });
}
function onCursorKeydown(e) {
  if (e._cursorHandled) return;
  if (view !== 'library') return;
  if (!['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'].includes(e.key)) return;
  if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return;
  const targetCell = e.target && e.target.closest
    ? e.target.closest('.lib-item') : null;
  if (!targetCell || e.target !== targetCell) {
    if (cursorFocusBlocked()) return;
  }
  const ae = document.activeElement;
  const cell = ae && ae.closest ? ae.closest('.lib-item') : null;
  if (cell && ae !== cell && e.target !== targetCell) return; // chips keep keys
  if (!ctx.libView.items.length) return;
  e.preventDefault();
  moveLibraryCursor(e.key, e.shiftKey);
  e._cursorHandled = true;
}
document.addEventListener('keydown', onCursorKeydown);
