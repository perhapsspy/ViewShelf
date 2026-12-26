/* Library search query: single source + typing debounce.
   els.search.value is the query and every recompute reads it.
   Programmatic changes (restore, clear, tag chip) apply at once;
   only user typing is debounced, so a keystroke no longer
   re-filters/re-sorts the whole folder and rebuilds the grid.
   A pending typed query is cancelled by any programmatic set and
   by any renderLibrary (which recomputes from the current value
   anyway), so a stale timer can never re-apply an old query over
   a newer state. Library-internal helpers arrive via
   registerSearchContext to avoid a circular import. */
import { els, setPendingLibraryRestore } from './state.js';

let ctx = null;
export function registerSearchContext(c) { ctx = c; }

export const SEARCH_DEBOUNCE_MS = 150;
export const SEARCH_MAX_LENGTH = 512;
let searchDebounceTimer = null;

export function cancelPendingLibrarySearch() {
  clearTimeout(searchDebounceTimer);
  searchDebounceTimer = null;
}
function applySearchRender() {
  setPendingLibraryRestore(null);
  ctx.clearMultiSelection();
  ctx.renderLibrary({ resetScroll: true });
}
export function flushPendingLibrarySearch() {
  if (!searchDebounceTimer) return false;
  cancelPendingLibrarySearch();
  applySearchRender();
  return true;
}
function capSearchValue(value) {
  const text = String(value || '');
  // Code points, not UTF-16 units: never split a surrogate pair.
  return text.length > SEARCH_MAX_LENGTH
    ? [...text].slice(0, SEARCH_MAX_LENGTH).join('') : text;
}
export function setLibrarySearch(value, opts = {}) {
  const next = capSearchValue(value);
  if (els.search.value !== next) els.search.value = next;
  if (opts.typing) {
    cancelPendingLibrarySearch();
    searchDebounceTimer = setTimeout(() => {
      searchDebounceTimer = null;
      // The value moved on without us (a programmatic set already
      // applied it); applying again would only reset scroll.
      if (els.search.value !== next) return;
      applySearchRender();
    }, SEARCH_DEBOUNCE_MS);
    return;
  }
  cancelPendingLibrarySearch();
  if (opts.render === false) return;
  applySearchRender();
}
