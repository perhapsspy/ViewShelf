/* Library view: navigation state, virtualized grid/list, scan. */
// <imports>
import { cancelAllCovers, coverObserver, coverQueue, observeCover, pumpCoverQueue, unobserveCover } from './covers.js';
import { currentLocale, formatNumber, t } from './i18n.js'; import { cancelPageWork } from './pages.js'; import { isRootPath, kindLabel, parentOf, renderBreadcrumb } from './breadcrumb.js';
export { kindLabel, parentOf, renderBreadcrumb } from './breadcrumb.js';
import { renderResumeBar, resumeSlotForItem } from './resume.js'; import { recordRecentFolder, renderRecentFolders } from './recent.js';
export { clearResumeSlot, loadResumeSlot, renderResumeBar, saveResumeNow, scheduleResumeSave } from './resume.js';
import { $, bumpOpenGen, bumpScanGen, els, hooks, library, libraryNavStates, librarySelectedId, multiSelectedIds, pendingLibraryRestore, scanGen, selectionAnchorId, selectionMode, setLibrary, setLibrarySelectedId, setPendingLibraryRestore, setSelectionAnchorId, setView, settings, view } from './state.js';
import { friendlyError, parseTagsEnabled, saveSettings, toast } from './util.js'; import { LIB_MAIN_PADDING, itemRowTop, libraryMetrics, virtualWindow } from './virtual.js';
import { createLibItemEl } from './library-cell.js'; import { applyLibraryThumbSize, registerThumbSizeContext, setLibraryThumbSize } from './library-thumb-size.js';
import { jumpToIndexGroup, registerIndexRailContext, updateIndexRail, updateRailActive } from './index-rail.js';
import { duplicateMap, setDuplicatesOnly, libraryBasis, libraryOrder, searchMatcher, sortedItems } from './library-sort.js';
import { cancelPendingLibrarySearch, registerSearchContext, setLibrarySearch } from './library-search.js';
import { ensureLibraryCursor, registerCursorContext } from './library-cursor.js'; import { resetCullFilter } from './culling.js'; import { folderOpenMode, isSelfImagesItem, syncFolderModeBtns } from './folder-mode.js'; export { toggleFolderMode } from './folder-mode.js';
export { ensureLibraryCursor } from './library-cursor.js'; export { cancelPendingLibrarySearch, flushPendingLibrarySearch, setLibrarySearch, SEARCH_DEBOUNCE_MS, SEARCH_MAX_LENGTH } from './library-search.js';
export { libraryBasis, libraryOrder, matchesSearch, sortedItems } from './library-sort.js'; export { jumpToIndexGroup, updateIndexRail } from './index-rail.js';
export { applyLibraryThumbSize, setLibraryThumbSize } from './library-thumb-size.js'; // </imports>
export function libraryStateKey(lib = library) {
  if (lib.virtualArchive) {
    return `archive:${lib.virtualArchive.path}\0${lib.virtualArchive.nestedEntry || ''}`;
  }
  return lib.path ? `path:${lib.path}` : null;
}

/* Virtualized list: only window [start,end) is DOM; spacer padding stands in for unrendered rows. */
const libView = { items: [], metrics: null, start: 0, end: 0, nodes: new Map() };
registerThumbSizeContext({ libView, indexOfItemId, firstVisibleIndex, currentMetrics, renderLibraryWindow, libTopOffset });
registerIndexRailContext({ libView, backendIndexUsable, getBackendIndex: () => backendIndex, hasLibraryPath: () => !!library.path,
  displayedTotal, libraryBasis, libraryOrder, firstVisibleIndex, libTopOffset,
  renderLibraryWindow, markLibrarySelected, onRailVisibilityChanged: () => { libView.metrics = currentMetrics(); renderLibraryWindow(); },
  setPendingIndexJump: (v) => { pendingIndexJump = v; } });
/* Seed scanGen away from small integers (v2.5.0): after Ctrl+R a
   restarted counter could collide with the previous scan's. */
for (let i = 0, seed = 1000 + (Date.now() % 90000); i < seed; i += 1) {
  bumpScanGen();
}
/* Backend whole-folder section map; complete=false = collecting. */
let backendIndex = null;
let pendingIndexJump = null;
function backendIndexUsable() {
  return backendIndex && library.path && !library.virtualArchive
    && backendIndex.basis === libraryBasis() && backendIndex.order === libraryOrder()
    && backendIndex.parseTags === parseTagsEnabled() && !els.search.value.trim();
}
function displayedTotal() {
  const loaded = libView.items.length;
  if (!backendIndexUsable()) return loaded;
  return Math.max(loaded, backendIndex.total || 0);
}
/* Session page counts (opened books only; never open to count). */
const knownPageCounts = new Map();
export function knownPageCount(id) { return knownPageCounts.get(id) || null; }
export function noteKnownPageCount(item, count) { // bounded FIFO
  if (!item || !item.id || !(count > 0)) return;
  if (knownPageCounts.size >= 2000 && !knownPageCounts.has(item.id)) knownPageCounts.delete(knownPageCounts.keys().next().value); knownPageCounts.set(item.id, count);
}
export function libraryDisplayedCount() { return libView.items.length; }
/* Bar floats OVER the list (v2.7.5): in-flow over the near-black
   body its glass alpha read as opaque. Top padding reserves bar
   height + 26px; virtualization offsets use the same value, and
   the measured bar height (it can wrap) drives --library-bar-h. */
let libBarHeight = 56;
function libTopOffset() { const c = document.getElementById('cullBar');
  return libBarHeight + 26 + (c && !c.classList.contains('hidden') ? c.offsetHeight + 8 : 0); }
export { libTopOffset as libraryTopOffset };
function syncLibraryBarHeight() {
  const h = els.libraryBar ? els.libraryBar.offsetHeight : 0;
  if (!h || h === libBarHeight) return;
  libBarHeight = h;
  document.documentElement.style.setProperty('--library-bar-h', `${h}px`);
  if (view === 'library') renderLibraryWindow();
}
if (window.ResizeObserver && els.libraryBar) new ResizeObserver(syncLibraryBarHeight).observe(els.libraryBar);
function currentMetrics() {
  const padRight = (typeof getComputedStyle === 'function' && parseFloat(getComputedStyle(els.libraryMain).paddingRight)) || LIB_MAIN_PADDING;
  return libraryMetrics({
    containerWidth: els.libraryMain.clientWidth - LIB_MAIN_PADDING - padRight,
    thumbSize: settings.libraryThumbSize,
    mode: settings.libraryView === 'list' ? 'list' : 'grid',
  });
}
function indexOfItemId(id) { return id ? libView.items.findIndex((i) => i.id === id) : -1; }
/* Displayed-order neighbour (Tab = +1, Enter-down = +cols). */
export function libraryItemAtOffset(id, delta) {
  const index = indexOfItemId(id);
  if (index < 0) return null;
  return libView.items[index + delta] || null;
}
export function displayedItemsList() { return libView.items; }
export function currentLibraryMetrics() { return libView.metrics; }
export function libraryColumnCount() {
  return (libView.metrics && libView.metrics.cols) || 1;
}
/* Scroll so the item's cell exists, render the window, return el. */
export function ensureLibraryItemVisible(id) {
  const index = indexOfItemId(id);
  if (index < 0 || !libView.metrics) return null;
  const m = libView.metrics;
  const top = itemRowTop(index, m.cols, m.rowPitch, libTopOffset());
  const main = els.libraryMain;
  if (top < main.scrollTop + libTopOffset()) main.scrollTop = Math.max(0, top - libTopOffset());
  else if (top + m.cellH > main.scrollTop + main.clientHeight) {
    main.scrollTop = top + m.cellH - main.clientHeight;
  }
  renderLibraryWindow();
  return libView.nodes.get(index) || null;
}
export function findLibraryItemEl(id) {
  const index = indexOfItemId(id);
  return index >= 0 ? (libView.nodes.get(index) || null) : null;
}
export function markLibrarySelected(id) {
  setLibrarySelectedId(id || null);
  for (const el of libView.nodes.values()) {
    el.classList.toggle('selected', !!id && el._item && el._item.id === id);
  }
}
/* Folder navigation / search change drop the multi-selection. */
export function clearMultiSelection() {
  multiSelectedIds.clear(); setSelectionAnchorId(null);
  if (hooks.selectionChanged) hooks.selectionChanged();
}
registerSearchContext({ clearMultiSelection, renderLibrary: (o) => renderLibrary(o) });
registerCursorContext({ libView, indexOfItemId, firstVisibleIndex, markLibrarySelected, ensureLibraryItemVisible });
/* Drop deleted items, re-render in place (scroll/rail preserved). */
export function removeLibraryItems(ids, opts = {}) {
  const gone = new Set(ids);
  // Cursor lands on the neighbour that slides into the deleted
  // item's place (or the previous one at the end), never vanishes.
  let neighborId = null;
  if (librarySelectedId && gone.has(librarySelectedId)) {
    const at = libView.items.findIndex((i) => i.id === librarySelectedId);
    const rest = libView.items.filter((i) => !gone.has(i.id));
    neighborId = (rest[Math.min(Math.max(at, 0), rest.length - 1)] || {}).id || null;
  }
  library.items = library.items.filter((item) => !gone.has(item.id));
  for (const id of gone) knownPageCounts.delete(id);
  if (librarySelectedId && gone.has(librarySelectedId)) {
    setLibrarySelectedId(neighborId);
    if (opts.restoreState && !opts.restoreState.selectedId) {
      opts.restoreState.selectedId = neighborId;
      opts.restoreState.focusId = neighborId;
    }
  }
  invalidateBackendIndex();
  if (opts.restoreState) renderLibrary({ restoreState: opts.restoreState, finalRestore: true });
  else renderLibrary({ preserveScroll: true });
  // Deleted cursor item: the neighbour takes scroll+focus.
  if (neighborId && view === 'library') {
    ensureLibraryCursor({ focus: true });
  }
}
/* Rename linkage: section map stales; page counts keyed by id. */
export function invalidateBackendIndex() { backendIndex = null; pendingIndexJump = null; }
export function remapKnownPageCount(oldId, newId) {
  if (!knownPageCounts.has(oldId)) return;
  knownPageCounts.set(newId, knownPageCounts.get(oldId));
  knownPageCounts.delete(oldId);
}
function firstVisibleIndex() {
  const m = libView.metrics;
  if (!m || !libView.items.length) return -1;
  const rel = els.libraryMain.scrollTop - LIB_MAIN_PADDING + 8;
  const rows = Math.ceil(libView.items.length / m.cols);
  const row = Math.min(rows - 1, Math.max(0, Math.floor(rel / m.rowPitch)));
  return Math.min(row * m.cols, libView.items.length - 1);
}
export function firstVisibleLibraryItemEl() {
  const index = firstVisibleIndex();
  return index >= 0 ? (libView.nodes.get(index) || null) : null;
}
function renderLibraryWindow() {
  if (!libView.metrics) libView.metrics = currentMetrics();
  const m = libView.metrics;
  const main = els.libraryMain;
  const win = virtualWindow({
    count: displayedTotal(), cols: m.cols, cellH: m.cellH, gap: m.gap,
    scrollTop: main.scrollTop, viewportH: main.clientHeight,
    overscanPx: 700, topOffset: libTopOffset(),
  });
  els.grid.style.paddingTop = `${win.topPad}px`;
  els.grid.style.paddingBottom = `${win.bottomPad}px`;
  els.grid.style.setProperty('--lib-cell-h', `${m.cellH}px`);
  const loadedEnd = Math.min(win.end, libView.items.length);
  if (win.start === libView.start && win.end === libView.end
      && libView.nodes.size === Math.max(0, loadedEnd - win.start)) return;
  const active = document.activeElement;
  let focusIndex = null;
  for (const [index, el] of [...libView.nodes]) {
    if (index < win.start || index >= win.end) {
      if (active && el.contains && el.contains(active)) focusIndex = index;
      unobserveCover(el);
      el.remove();
      libView.nodes.delete(index);
    }
  }
  const existing = [...libView.nodes.keys()].sort((a, b) => a - b);
  let epos = 0;
  for (let i = win.start; i < loadedEnd; i += 1) {
    while (epos < existing.length && existing[epos] < i) epos += 1;
    if (libView.nodes.has(i)) continue;
    const el = createLibItemEl(libView.items[i]);
    el._index = i;
    const nextEl = epos < existing.length
      ? libView.nodes.get(existing[epos]) : null;
    els.grid.insertBefore(el, nextEl);
    libView.nodes.set(i, el);
    observeCover(el);
  }
  /* Retained cells may be out of DOM order after a streaming
     merge re-keyed them (flushPendingChunks node retention);
     grid order is DOM order, so restore it when scrambled. */
  const ordered = [];
  let scrambled = els.grid.children.length !== Math.max(0, loadedEnd - win.start);
  for (let i = win.start; i < loadedEnd; i += 1) {
    const el = libView.nodes.get(i);
    if (!el) { scrambled = true; continue; }
    ordered.push(el);
    if (els.grid.children[ordered.length - 1] !== el) scrambled = true;
  }
  if (scrambled && ordered.length) {
    const activeEl = document.activeElement;
    const activeCell = activeEl && activeEl.closest
      ? activeEl.closest('.lib-item') : null;
    els.grid.replaceChildren(...ordered);
    if (activeCell && ordered.includes(activeCell)
        && document.activeElement !== activeEl) {
      suppressFocusShift = true;
      (activeEl.focus ? activeEl : activeCell).focus({ preventScroll: true });
      suppressFocusShift = false;
    }
  }
  libView.start = win.start;
  libView.end = win.end;
  if (focusIndex !== null && win.end > win.start) {
    const clamped = Math.min(Math.max(focusIndex, win.start), win.end - 1);
    const el = libView.nodes.get(clamped);
    if (el) {
      suppressFocusShift = true;
      el.focus({ preventScroll: true });
      suppressFocusShift = false;
    }
  }
}
let libraryScrollRaf = null;
let suppressFocusShift = false;
els.libraryMain.addEventListener('scroll', () => {
  if (view !== 'library' || libraryScrollRaf) return;
  libraryScrollRaf = requestAnimationFrame(() => {
    libraryScrollRaf = null;
    if (view === 'library') {
      renderLibraryWindow();
      updateRailActive();
    }
  });
}, { passive: true });
/* Tab edge: shift window one row so next Tab has a target. */
els.grid.addEventListener('focusin', (e) => {
  if (suppressFocusShift) return;
  const el = e.target.closest ? e.target.closest('.lib-item') : null;
  if (!el || el._index === undefined || !libView.metrics) return;
  if (el.matches && !el.matches(':focus-visible')) return;
  const m = libView.metrics;
  if (el._index >= libView.end - m.cols && libView.end < libView.items.length) {
    els.libraryMain.scrollTop += m.rowPitch;
  } else if (el._index < libView.start + m.cols && libView.start > 0) {
    els.libraryMain.scrollTop -= m.rowPitch;
  }
});
/* Resize: keep first visible item anchored across column changes. */
let libraryMainWidth = 0;
if (window.ResizeObserver) {
  new ResizeObserver(() => {
    const width = els.libraryMain.clientWidth;
    if (view !== 'library' || !width || width === libraryMainWidth) return;
    const first = libraryMainWidth === 0;
    libraryMainWidth = width;
    if (first || !libView.metrics) return;
    const anchorIndex = firstVisibleIndex();
    const offset = anchorIndex >= 0
      ? itemRowTop(anchorIndex, libView.metrics.cols, libView.metrics.rowPitch, libTopOffset())
        - els.libraryMain.scrollTop
      : null;
    libView.metrics = currentMetrics();
    if (anchorIndex >= 0 && offset !== null) {
      els.libraryMain.scrollTop = itemRowTop(
        anchorIndex, libView.metrics.cols, libView.metrics.rowPitch, libTopOffset()) - offset;
    }
    renderLibraryWindow();
  }).observe(els.libraryMain);
}

export function captureLibraryState(selectedId = librarySelectedId) {
  const key = libraryStateKey();
  if (!key || view !== 'library') return null;
  if (!libView.metrics) libView.metrics = currentMetrics();
  const m = libView.metrics;
  const main = els.libraryMain;
  const selectedIndex = indexOfItemId(selectedId);
  const selectedTop = selectedIndex >= 0
    ? itemRowTop(selectedIndex, m.cols, m.rowPitch, libTopOffset()) : null;
  const selectedVisible = selectedTop !== null
    && selectedTop + m.cellH > main.scrollTop
    && selectedTop < main.scrollTop + main.clientHeight;
  const anchorIndex = selectedVisible ? selectedIndex : firstVisibleIndex();
  const state = {
    scrollTop: main.scrollTop,
    selectedId: selectedId || null,
    anchorId: anchorIndex >= 0 ? libView.items[anchorIndex].id : null,
    anchorOffset: anchorIndex >= 0
      ? itemRowTop(anchorIndex, m.cols, m.rowPitch, libTopOffset()) - main.scrollTop : null,
    focusId: document.activeElement && document.activeElement._item
      ? document.activeElement._item.id : null,
    search: els.search.value,
  };
  if (libraryNavStates.size >= 100 && !libraryNavStates.has(key)) libraryNavStates.delete(libraryNavStates.keys().next().value); libraryNavStates.set(key, state);
  return state;
}
export function applyLibraryRestore(final = false) {
  const pending = pendingLibraryRestore;
  if (!pending || view !== 'library') return;
  if (pending.key !== libraryStateKey()) {
    setPendingLibraryRestore(null);
    return;
  }
  const { state } = pending;
  if (!libView.metrics) libView.metrics = currentMetrics();
  const m = libView.metrics;
  const main = els.libraryMain;
  let anchorIndex = indexOfItemId(state.anchorId);
  if (anchorIndex < 0) anchorIndex = indexOfItemId(state.selectedId);
  const rows = Math.ceil(libView.items.length / m.cols);
  const totalHeight = rows > 0 ? rows * m.cellH + (rows - 1) * m.gap : 0;
  const maxScroll = Math.max(0,
    libTopOffset() + LIB_MAIN_PADDING + totalHeight - main.clientHeight);
  let target = state.scrollTop || 0;
  if (anchorIndex >= 0 && state.anchorOffset !== null
      && state.anchorOffset !== undefined) {
    target = itemRowTop(anchorIndex, m.cols, m.rowPitch, libTopOffset()) - state.anchorOffset;
  }
  if (!final && library.scanning && anchorIndex < 0 && target > maxScroll + 1) return;
  main.scrollTop = Math.min(Math.max(target, 0), maxScroll);
  renderLibraryWindow();
  if (state.selectedId) markLibrarySelected(state.selectedId);
  const focusEl = findLibraryItemEl(state.focusId || state.selectedId);
  if (focusEl && (final || !library.scanning)) {
    focusEl.focus({ preventScroll: true });
  } else if (final || !library.scanning) {
    // Mark only: scrolling to the selected item here would
    // defeat the anchor scroll restore above. Focus lands via
    // focusEl when the restored window already contains it.
    ensureLibraryCursor();
  }
  if (final || !library.scanning) setPendingLibraryRestore(null);
}
export function scheduleLibraryRestore(state, final = false) {
  const key = libraryStateKey();
  if (!key || !state) return;
  setPendingLibraryRestore({ key, state });
  requestAnimationFrame(() => applyLibraryRestore(final));
}
/* A deliberate user scroll during a streaming restore wins over the
   pending restore (programmatic scrollTop sets fire no wheel event). */
for (const evt of ['wheel', 'touchmove', 'pointerdown']) {
  els.libraryMain.addEventListener(evt, (e) => {
    if (!e.ctrlKey) setPendingLibraryRestore(null);
  }, { passive: true });
}
let libraryLoadingEl = null;
function ensureLibraryLoadingEl() {
  if (libraryLoadingEl) return libraryLoadingEl;
  const existing = document.getElementById('libraryLoading');
  if (existing) { libraryLoadingEl = existing; return existing; }
  const el = document.createElement('div');
  el.id = 'libraryLoading';
  el.className = 'library-loading hidden';
  el.setAttribute('role', 'status');
  els.libraryMain.appendChild(el);
  libraryLoadingEl = el;
  return el;
}
export function updateLibraryLoading() {
  const el = ensureLibraryLoadingEl();
  const show = view === 'library' && library.scanning
    && libView.items.length === 0;
  el.classList.toggle('hidden', !show);
  if (show) {
    const text = t('scan.readingStart'); // no "0개": reads as stuck
    if (el.textContent !== text) el.textContent = text;
  }
}
export function updateLibraryEmpty() {
  const visible = libView.items.length;
  const countEl = document.getElementById('searchCount');
  if (countEl) {
    const shown = els.search.value.trim() ? visible : library.items.length;
    const text = shown ? t('count.items', { n: formatNumber(shown) }) : '';
    if (countEl.textContent !== text) countEl.textContent = text;
  }
  els.libraryEmpty.classList.toggle('hidden', visible > 0 || library.scanning);
  $('libUpBtn').disabled = !parentOf(library.path) && !isRootPath(library.path);
  const query = els.search.value.trim();
  const searchMiss = !!query && library.items.length > 0 && visible === 0 && !library.scanning;
  $('emptyClearSearchBtn').classList.toggle('hidden', !searchMiss);
  const startMode = !library.path && !searchMiss;
  els.libraryEmpty.classList.toggle('start-mode', startMode);
  for (const id of ['startHero', 'startShortcuts']) $(id).classList.toggle('hidden', !startMode);
  $('libraryEmptyTitle').classList.toggle('hidden', startMode);
  if (searchMiss) {
    $('libraryEmptyTitle').textContent = t('empty.searchMissTitle', { query });
    $('libraryEmptyHint').textContent = t('empty.searchMissHint');
  } else if (!library.path) {
    $('libraryEmptyTitle').textContent = t('empty.title');
    $('libraryEmptyHint').textContent = t('empty.hint');
  } else {
    $('libraryEmptyTitle').textContent = t('empty.noBooksTitle');
    $('libraryEmptyHint').textContent = t('empty.noBooksHint');
  }
  updateLibraryLoading(); renderRecentFolders();
}
export function updateScanStatus() {
  els.scanStatus.classList.toggle('hidden', !library.scanning);
  if (library.scanning) {
    const collecting = backendIndex && !backendIndex.complete;
    const n = formatNumber(library.items.length);
    const text = library.items.length === 0 ? t('scan.readingStart')
      : t(collecting ? 'scan.readingCollecting' : 'scan.reading', { n });
    if (els.scanStatusText.textContent !== text) {
      els.scanStatusText.textContent = text;
    }
  }
  updateLibraryLoading();
}

export function renderLibrary(opts = {}) {
  // This render recomputes from the current query (or the restore
  // state's), so a debounced typing pass is already covered.
  cancelPendingLibrarySearch();
  const key = libraryStateKey();
  let restoreState = null;
  if (opts.restoreState) {
    restoreState = opts.restoreState === true
      ? libraryNavStates.get(key) : opts.restoreState;
  } else if (pendingLibraryRestore && pendingLibraryRestore.key === key) {
    restoreState = pendingLibraryRestore.state;
  } else if (opts.preserveScroll && view === 'library') {
    restoreState = captureLibraryState();
  }
  if (!opts.resetScroll && restoreState
      && restoreState.search !== undefined
      && els.search.value !== restoreState.search) {
    els.search.value = restoreState.search;
  }
  setView('library');
  document.title = 'ViewShelf';
  els.libraryView.classList.remove('hidden');
  els.readerView.classList.add('hidden');
  document.body.classList.remove('ui-hidden');
  renderBreadcrumb();
  syncLibraryViewControls();
  syncFolderModeBtns();
  els.grid.className = settings.libraryView === 'list' ? 'list' : '';
  els.grid.id = 'libraryGrid';
  coverObserver.disconnect();
  coverQueue.length = 0;
  for (const el of libView.nodes.values()) unobserveCover(el);
  libView.nodes.clear();
  els.grid.replaceChildren();
  if (library.items.length
      && !library.items.some((i) => i.kind === 'photo')) {
    resetCullFilter();
  }
  libView.items = sortedItems();
  libView.metrics = currentMetrics();
  libView.start = 0;
  libView.end = 0;
  if (opts.resetScroll) {
    setPendingLibraryRestore(null);
    setLibrarySelectedId(null);
    els.libraryMain.scrollTop = 0;
  }
  renderLibraryWindow(); updateLibraryEmpty(); updateScanStatus(); updateIndexRail(); renderResumeBar();
  if (hooks.onLibraryRendered) hooks.onLibraryRendered();
  if (!opts.resetScroll && restoreState) {
    scheduleLibraryRestore(restoreState, !!opts.finalRestore);
    applyLibraryRestore(!!opts.finalRestore);
  }
  ensureLibraryCursor();
}
/* Streamed chunks merge in displayed order; coalesced 80ms/1000 items, first flush immediate. */
let pendingChunkItems = [];
let pendingChunkTimer = null;
let railUpdateTimer = null;
function scheduleIndexRailUpdate() {
  if (railUpdateTimer) return;
  railUpdateTimer = setTimeout(() => {
    railUpdateTimer = null;
    if (view === 'library') updateIndexRail();
  }, 300);
}
export function appendLibraryItems(items) {
  pendingChunkItems.push(...items);
  if (!libView.items.length || pendingChunkItems.length >= 1000) {
    flushPendingChunks();
    return;
  }
  if (!pendingChunkTimer) {
    pendingChunkTimer = setTimeout(flushPendingChunks, 80);
  }
}
function flushPendingChunks() {
  clearTimeout(pendingChunkTimer);
  pendingChunkTimer = null;
  if (!pendingChunkItems.length) return;
  const items = pendingChunkItems;
  pendingChunkItems = [];
  if (view !== 'library') return;
  const fresh = items.filter(searchMatcher());
  if (fresh.length) {
    const cmp = (a, b) => ComicCore.libraryCompare(
      a, b, libraryBasis(), libraryOrder(), parseTagsEnabled());
    fresh.sort(cmp);
    const old = libView.items;
    const merged = new Array(old.length + fresh.length);
    // merge so their cells survive index shifts.
    const nodeIds = new Set();
    for (const el of libView.nodes.values()) {
      if (el._item) nodeIds.add(el._item.id);
    }
    const newIndexById = new Map();
    let i = 0; let j = 0; let k = 0;
    const take = (item) => {
      if (nodeIds.has(item.id)) newIndexById.set(item.id, k);
      merged[k] = item;
      k += 1;
    };
    while (i < old.length && j < fresh.length) {
      if (cmp(old[i], fresh[j]) <= 0) take(old[i++]);
      else take(fresh[j++]);
    }
    while (i < old.length) take(old[i++]);
    while (j < fresh.length) take(fresh[j++]);
    libView.items = merged;
    if (libView.nodes.size) {
      const rekeyed = new Map();
      for (const el of libView.nodes.values()) {
        const at = el._item ? newIndexById.get(el._item.id) : undefined;
        if (at === undefined) {
          unobserveCover(el);
          el.remove();
        } else {
          el._index = at;
          rekeyed.set(at, el);
        }
      }
      libView.nodes = rekeyed;
      libView.end = -1; // force window pass: identities moved
    }
  }
  renderLibraryWindow(); updateLibraryEmpty(); updateScanStatus(); scheduleIndexRailUpdate();
  if (pendingIndexJump) {
    const item = libView.items[pendingIndexJump.index];
    if (item) {
      markLibrarySelected(item.id);
      pendingIndexJump = null;
    }
  }
  if (pendingLibraryRestore) {
    requestAnimationFrame(() => applyLibraryRestore(false));
  } else {
    ensureLibraryCursor();
  }
}
/* Re-entrant open guard (v2.5.0): same-target opens join the first. */
let openingLibrary = null; // {dir, promise}
let lastLibraryOpenAt = 0;
let scanRenderKey = '';
/* Start screen (no folder); Esc at a drive/UNC root lands here. */
export function goStartScreen() {
  if (hooks.clearPendingPdf) hooks.clearPendingPdf();
  resetCullFilter();
  bumpScanGen();
  backendIndex = null; pendingIndexJump = null;
  window.viewer.cancelScan().catch(() => {});
  clearMultiSelection();
  setDuplicatesOnly(false);
  setLibrary({ path: null, items: [], scanning: false });
  setView('library');
  els.readerView.classList.add('hidden');
  els.libraryView.classList.remove('hidden');
  renderLibrary({ resetScroll: true });
}
export function openLibrary(dir, opts = {}) {
  if (!opts.force && !opts.selectedId) {
    if (openingLibrary && openingLibrary.dir === dir) {
      return openingLibrary.promise;
    }
    if (dir === library.path && library.scanning
        && Date.now() - lastLibraryOpenAt < 1500) {
      return Promise.resolve();
    }
  }
  const promise = openLibraryNow(dir, opts);
  openingLibrary = { dir, promise };
  const clear = () => {
    if (openingLibrary && openingLibrary.promise === promise) {
      openingLibrary = null;
    }
  };
  promise.then(clear, clear);
  return promise;
}
async function openLibraryNow(dir, opts = {}) {
  if (hooks.clearPendingPdf) hooks.clearPendingPdf();
  resetCullFilter();
  pendingChunkItems = [];
  clearTimeout(pendingChunkTimer);
  pendingChunkTimer = null;
  clearMultiSelection();
  const targetKey = `path:${dir}`;
  if (view === 'library' && libraryStateKey()
      && libraryStateKey() !== targetKey) {
    captureLibraryState();
  }
  cancelPageWork();
  cancelAllCovers(); // previous folder's thumbnails are obsolete
  const gen = bumpScanGen();
  bumpOpenGen();
  window.viewer.cancelExtract().catch(() => {});
  backendIndex = null;
  pendingIndexJump = null;
  setLibrary({ path: dir, items: [], scanning: true });
  recordRecentFolder(dir);
  setDuplicatesOnly(false);
  lastLibraryOpenAt = Date.now();
  const state = opts.restore ? libraryNavStates.get(targetKey) : null;
  if (state && opts.selectedId) state.selectedId = opts.selectedId;
  if (state) {
    if (state.search !== undefined) setLibrarySearch(state.search, { render: false });
  } else {
    setLibrarySearch('', { render: false });
  }
  /* Render BEFORE the folder-view lookup (v2.5.0): awaiting it
     first left a blank screen with no loading indication while
     the backend was busy, so the open button looked dead. */
  const basisBefore = libraryBasis();
  const orderBefore = libraryOrder();
  if (state) renderLibrary({ restoreState: state });
  else renderLibrary({ resetScroll: true });
  await applyFolderView(targetKey);
  if (gen !== scanGen) return; // superseded while looking up
  if (libraryBasis() !== basisBefore || libraryOrder() !== orderBefore) {
    if (state) renderLibrary({ restoreState: state });
    else renderLibrary({ resetScroll: true });
  }
  scanRenderKey = `${libraryBasis()}|${libraryOrder()}|${parseTagsEnabled()}`;
  window.viewer.startScan(dir, gen, libraryBasis(), libraryOrder(), parseTagsEnabled()).catch((err) => {
    if (gen !== scanGen) return;
    library.scanning = false;
    updateScanStatus();
    updateLibraryEmpty();
    updateIndexRail();
    pumpCoverQueue(); // upgrades held during the scan may proceed
    if (pendingLibraryRestore) applyLibraryRestore(true);
    toast(friendlyError(err, t('library.openFolderFailed')));
  });
}
window.viewer.onScanChunk(({ generation, items }) => {
  if (generation !== scanGen || view !== 'library') return;
  library.items.push(...items);
  appendLibraryItems(items);
});
export function applyBackendIndex(payload) {
  const { generation, total, sections, complete, basis, order, parseTags } = payload;
  if (generation !== scanGen || view !== 'library') return;
  // A late collecting map never shakes a confirmed map.
  if (backendIndex && backendIndex.complete && !complete) return;
  backendIndex = {
    total: total || 0,
    sections: new Map(sections || []),
    complete: !!complete,
    basis, order, parseTags: !!parseTags,
  };
  renderLibraryWindow();
  // Backend map usable: rail update is O(groups), do it now so the
  // collecting state shows immediately; only the O(n) local
  // section build (search active) is throttled.
  if (complete || backendIndexUsable()) updateIndexRail();
  else scheduleIndexRailUpdate();
  updateScanStatus();
}
window.viewer.onScanIndex(applyBackendIndex);
window.viewer.onScanDone(({ generation }) => {
  if (generation !== scanGen) return;
  flushPendingChunks();
  syncFolderModeBtns();
  library.scanning = false;
  if (view === 'library') {
    /* Lightweight finish (v2.5.0): items merged in display order
       all along; the old full renderLibrary only destroyed and
       rebuilt every visible cell + cover. Full render only when
       the list cannot already be final. */
    const expected = library.items.filter(searchMatcher()).length;
    const keyNow = `${libraryBasis()}|${libraryOrder()}|${parseTagsEnabled()}`;
    if (libView.items.length !== expected || keyNow !== scanRenderKey || duplicateMap().size) {
      renderLibrary({ preserveScroll: true, finalRestore: true });
    } else {
      renderLibraryWindow(); // spacer total settles to loaded count
      updateLibraryEmpty();
      updateScanStatus();
      updateIndexRail();
      renderResumeBar();
      if (hooks.onLibraryRendered) hooks.onLibraryRendered();
      if (pendingLibraryRestore) applyLibraryRestore(true);
      else ensureLibraryCursor();
    }
  }
  pumpCoverQueue(); // release full upgrades held during the scan
});
window.viewer.onScanError(({ generation, message }) => {
  if (generation !== scanGen) return;
  library.scanning = false;
  updateScanStatus();
  updateLibraryEmpty();
  updateIndexRail();
  pumpCoverQueue();
  if (pendingLibraryRestore) applyLibraryRestore(true);
  toast(message ? friendlyError(message, t('library.readFolderFailed')) : t('library.readFolderError'));
});
$('scanCancelBtn').addEventListener('click', () => {
  bumpScanGen(); // invalidate in-flight chunks
  library.scanning = false;
  window.viewer.cancelScan().catch(() => {});
  renderLibrary({ preserveScroll: true, finalRestore: true });
  pumpCoverQueue();
});
/* Double-open guard: a second click on the same book while the
   first open is still extracting used to cancel + restart it. */
let openingItem = null; // {id, promise}
export function openLibraryItem(item, opts = {}) {
  if (item.kind === 'video') { // OS default player
    window.viewer.openVideo(item.path).catch(() => toast(t('video.playFailed')));
    return Promise.resolve();
  }
  if (item.kind === 'unsupported') { // listed with reason, not a gate
    toast(t('unsupported.format', { ext: (item.ext || '').replace('.', '').toUpperCase() }));
    return Promise.resolve(); }
  if (item.kind === 'container' || item.kind === 'folder') {
    const mode = folderOpenMode(item.path);
    if (!isSelfImagesItem(item, library.path) && (mode === 'list' || (mode !== 'collection' && item.kind === 'container'))) {
      return openLibrary(item.path, { restore: true });
    }
  }
  if (openingItem && openingItem.id === item.id && !opts.fromStart) {
    return openingItem.promise;
  }
  captureLibraryState(item.id);
  /* Siblings from the displayed list (already display order);
     full sortedItems only under an active search filter, where
     volume navigation stays inside the results. */
  let siblings = els.search.value.trim()
    ? sortedItems().filter((i) => i.kind !== 'container' && i.kind !== 'unsupported' && i.kind !== 'video')
    : libView.items.filter((i) => i.kind !== 'container' && i.kind !== 'unsupported' && i.kind !== 'video');
  let index = siblings.findIndex((i) => i.id === item.id);
  if (index < 0) {
    siblings = sortedItems().filter((i) => i.kind !== 'container' && i.kind !== 'unsupported' && i.kind !== 'video');
    index = siblings.findIndex((i) => i.id === item.id);
  }
  /* Resume (v2.5.0): opening the saved book continues at the
     saved page; every other book starts at 0. The context menu's
     "open from start" passes opts.fromStart. */
  const slot = opts.fromStart ? null : resumeSlotForItem(item);
  const startPage = slot ? (slot.page || 0) : 0;
  const promise = Promise.resolve(hooks.openReaderBook(
    item, siblings, Math.max(index, 0), library.path, startPage,
    library.virtualOuter || null));
  openingItem = { id: item.id, promise };
  const clear = () => {
    if (openingItem && openingItem.promise === promise) openingItem = null;
  };
  promise.then(clear, clear);
  return promise;
}

/* Chapter-subfolder archive: virtual chapter list. */
export async function openArchiveLibrary(archiveItem, chapters, parentPath, opts = {}) {
  if (hooks.clearPendingPdf) hooks.clearPendingPdf();
  resetCullFilter();
  if (opts.unsupportedReason) toast(t(opts.unsupportedReason === 'nested_too_deep' ? 'unsupported.tooDeep' : 'unsupported.noReadable'));
  clearMultiSelection();
  setDuplicatesOnly(false);
  if (view === 'library') captureLibraryState();
  cancelPageWork();
  cancelAllCovers();
  const gen = bumpScanGen();
  backendIndex = null;
  pendingIndexJump = null;
  setLibrary({
    path: parentPath,
    items: chapters,
    scanning: false,
    virtualArchive: archiveItem,
    virtualParentPath: parentPath,
    virtualOuter: opts.outerCtx || null,
  });
  const state = opts.restore === false
    ? null : libraryNavStates.get(libraryStateKey());
  if (state) {
    if (state.search !== undefined) setLibrarySearch(state.search, { render: false });
  } else {
    setLibrarySearch('', { render: false });
  }
  // Render first, folder-view lookup second (same reason as
  // openLibraryNow); re-render only if basis/order changed.
  const basisBefore = libraryBasis();
  const orderBefore = libraryOrder();
  if (state) renderLibrary({ restoreState: state, finalRestore: true });
  else renderLibrary({ resetScroll: true });
  await applyFolderView(libraryStateKey());
  if (gen !== scanGen) return;
  if (libraryBasis() !== basisBefore || libraryOrder() !== orderBefore) {
    if (state) renderLibrary({ restoreState: state, finalRestore: true });
    else renderLibrary({ resetScroll: true });
  }
}

/* ---------- view basis / order controls ---------- */
/* Basis/order axes, remembered per folder; tags independent. */
export function syncLibraryViewControls() {
  const basis = libraryBasis();
  for (const seg of document.querySelectorAll('#basisSegment .segment')) {
    seg.classList.toggle('active', seg.dataset.basis === basis);
    seg.setAttribute('aria-checked', seg.dataset.basis === basis ? 'true' : 'false');
  }
  els.sort.value = libraryOrder();
  const basisSortBtn = $('basisSortBtn');
  if (basisSortBtn) {
    const basisKey = basis === 'filename' ? 'basis.filename'
      : basis === 'author' ? 'basis.author' : 'basis.titleBasis';
    const orderKey = { asc: 'sort.asc', desc: 'sort.desc',
      mtimeDesc: 'sort.mtimeDesc', mtimeAsc: 'sort.mtimeAsc' }[libraryOrder()];
    basisSortBtn.textContent = `${t(basisKey)} · ${t(orderKey)} ▾`;
  }
  els.search.placeholder = ComicCore.searchPlaceholder(basis, parseTagsEnabled(), currentLocale());
  els.metaToggleBtn.setAttribute('aria-pressed', settings.libraryMetaInfo ? 'true' : 'false');
}
export function setLibraryBasisOrder(basis, order, opts = {}) {
  const nextBasis = ComicCore.normalizeBasis(basis);
  const nextOrder = ComicCore.normalizeOrder(order);
  settings.libraryBasis = nextBasis;
  settings.libraryOrder = nextOrder;
  saveSettings({ libraryBasis: nextBasis, libraryOrder: nextOrder });
  const key = libraryStateKey();
  const saved = key
    ? window.viewer.saveFolderView(key, nextBasis, nextOrder).catch(() => {})
    : Promise.resolve();
  // Section map follows basis/order: mid-scan restart the scan so
  // the backend map matches; afterwards recompute + cache here.
  if (library.scanning && library.path && !library.virtualArchive) {
    saved.then(() => openLibrary(library.path, { restore: true, force: true }));
    return;
  }
  backendIndex = null;
  pendingIndexJump = null;
  renderLibrary(opts.resetScroll === false
    ? { preserveScroll: true } : { resetScroll: true });
  if (library.path && !library.virtualArchive
      && (nextOrder === 'asc' || nextOrder === 'desc')) {
    const all = [...library.items].sort((a, b) => ComicCore.libraryCompare(
      a, b, nextBasis, nextOrder, parseTagsEnabled()));
    const sections = [...ComicCore.buildIndexSections(
      all, nextBasis, parseTagsEnabled())];
    window.viewer.cacheFolderIndex(
      library.path, nextBasis, nextOrder, parseTagsEnabled(),
      all.length, sections).catch(() => {});
  }
}
/* Apply a folder's remembered basis/order before its list renders. */
export async function applyFolderView(key) {
  if (!key) return;
  try {
    const saved = await window.viewer.getFolderView(key);
    if (saved) {
      settings.libraryBasis = ComicCore.normalizeBasis(saved.basis);
      settings.libraryOrder = ComicCore.normalizeOrder(saved.order);
    }
  } catch { /* DB unavailable: default pair stands */ }
}

/* First paint (v2.5.0): #libraryView starts hidden, so until
   main's first render the window is blank black. Show the shell
   + loading placeholder on module load; the pre-module gap
   needs an inline placeholder in index.html (integration). */
if (view === 'library') {
  els.libraryView.classList.remove('hidden');
  const loading = ensureLibraryLoadingEl();
  loading.classList.remove('hidden');
  loading.textContent = t('scan.readingStart');
}
