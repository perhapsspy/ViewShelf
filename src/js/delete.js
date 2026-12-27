/* Delete UI (v2.0.0): multi-selection, context menu, confirmation
   popup, recycle-bin / permanent delete via the backend contract
   (planDelete / deleteItems / revealInExplorer in bridge.js).
   Selection ids live in state.js so virtualized cells can reflect
   them whenever they are recreated; this module owns the logic. */
// <imports>
import { currentLocale, formatNumber, t } from './i18n.js';
import {
  currentLibraryMetrics, libraryTopOffset, displayedItemsList, libraryStateKey,
  markLibrarySelected, openLibrary, openLibraryItem,
  removeLibraryItems, renderLibrary, sortedItems,
} from './library.js';
import { rubberBandIndices } from './virtual.js';
import { loadResumeSlot } from './resume.js';
import {
  $, els, library, libraryNavStates, librarySelectedId, multiSelectedIds,
  hooks, reader, resumeSlot, selectionAnchorId, selectionMode,
  setSelectionAnchorId, setSelectionMode, settings, view,
} from './state.js';
import { hideLoading, logEvent, showLoading, toast } from './util.js';
import { cullMenuEntries, syncCullCompareBtn } from './culling.js';
import { refreshItemCover } from './covers.js';
// </imports>

/* ---------- multi-selection ---------- */
export function refreshSelectionClasses() {
  for (const el of els.grid.children || []) {
    if (el._item) {
      const on = multiSelectedIds.has(el._item.id);
      el.classList.toggle('multi-selected', on);
      const check = el.querySelector
        ? el.querySelector('.select-check') : null;
      if (check) check.checked = on;
    }
  }
}
export function updateSelectionBar() {
  const bar = $('selectionBar');
  if (!bar) return;
  const count = multiSelectedIds.size;
  bar.classList.toggle('hidden',
    (count === 0 && !selectionMode) || view !== 'library');
  const label = $('selectionCount');
  if (label) {
    const { bytes, unknown } = ComicCore.selectionSize(selectedItems());
    const size = ComicCore.formatBytes(bytes, currentLocale());
    label.textContent = size
      ? t('selection.countSize', {
        n: formatNumber(count), size: size + (unknown ? '+' : ''),
      })
      : t('count.selected', { n: formatNumber(count) });
  }
  const modeBtn = $('selectionModeBtn');
  if (modeBtn) {
    modeBtn.setAttribute('aria-pressed', selectionMode ? 'true' : 'false');
  }
}
/* Selection mode toggle (v2.1.0): checkboxes appear, plain click
   toggles instead of opening. Leaving the mode keeps the
   selection (the bar still shows it). */
export function setSelectionModeUi(on) {
  setSelectionMode(on);
  document.body.classList.toggle('selection-mode', !!on);
  selectionChanged();
}
export function toggleSelectItem(item) {
  markLibrarySelected(item.id);
  if (multiSelectedIds.has(item.id)) multiSelectedIds.delete(item.id);
  else multiSelectedIds.add(item.id);
  setSelectionAnchorId(item.id);
  selectionChanged();
}
/* Rubber-band result: replace the whole selection at once. */
export function setSelectionIds(ids) {
  multiSelectedIds.clear();
  for (const id of ids || []) multiSelectedIds.add(id);
  selectionChanged();
}
export function selectionChanged() {
  refreshSelectionClasses();
  updateSelectionBar();
  syncCullCompareBtn();
}
export function clearSelection() {
  if (!multiSelectedIds.size && !selectionAnchorId) {
    updateSelectionBar();
    return;
  }
  multiSelectedIds.clear();
  setSelectionAnchorId(null);
  selectionChanged();
}
export function selectedItems() {
  return sortedItems().filter((item) => multiSelectedIds.has(item.id));
}
/* Ctrl+click toggles one item; Shift+click adds the displayed range
   from the anchor. Plain clicks never reach here (they open). */
export function multiSelectClick(item, event) {
  markLibrarySelected(item.id);
  if (event && event.shiftKey && selectionAnchorId) {
    for (const id of ComicCore.selectionRangeIds(
      sortedItems(), selectionAnchorId, item.id)) {
      multiSelectedIds.add(id);
    }
  } else {
    if (multiSelectedIds.has(item.id)) multiSelectedIds.delete(item.id);
    else multiSelectedIds.add(item.id);
    setSelectionAnchorId(item.id);
  }
  selectionChanged();
}
export function selectAllDisplayed() {
  const items = sortedItems();
  for (const item of items) multiSelectedIds.add(item.id);
  if (items.length) setSelectionAnchorId(items[0].id);
  selectionChanged();
}

/* ---------- confirmation popup ---------- */
export let deletePromptOpen = false;
export let deleteInProgress = false;
let promptResolve = null;
let promptIsResult = false;

/* Generic confirmation popup (also used for turning off
   보던 것/최근 폴더 saving); delete flow is the original caller. */
export function showConfirmPrompt(opts) { return showDeletePrompt(opts); }
function showDeletePrompt({ title, lines, confirmLabel, danger, result }) {
  // Single popup slot: a second caller must not overwrite the
  // first caller's resolver (its promise would never settle).
  if (deletePromptOpen) return Promise.resolve(false);
  return new Promise((resolve) => {
    promptResolve = resolve;
    promptIsResult = !!result;
    deletePromptOpen = true;
    $('deleteTitle').textContent = title;
    const box = $('deleteMessage');
    box.replaceChildren();
    lines.forEach((line, i) => {
      const div = document.createElement('div');
      div.className = i === 0 ? 'delete-line delete-line-main' : 'delete-line';
      div.textContent = line;
      box.appendChild(div);
    });
    const confirmBtn = $('deleteConfirmBtn');
    confirmBtn.textContent = confirmLabel;
    confirmBtn.title = confirmLabel;
    confirmBtn.classList.toggle('danger-btn', !!danger);
    confirmBtn.classList.toggle('primary-btn', !danger);
    const cancelBtn = $('deleteCancelBtn');
    cancelBtn.textContent = t('common.cancel');
    cancelBtn.classList.toggle('hidden', !!result);
    $('deleteOverlay').classList.remove('hidden');
    // Danger confirmations default to Cancel: a stray Enter
    // must not delete/replace.
    (danger && !result ? cancelBtn : confirmBtn).focus();
  });
}
function hideDeletePrompt(value) {
  if (!deletePromptOpen) return;
  deletePromptOpen = false;
  $('deleteOverlay').classList.add('hidden');
  const resolve = promptResolve;
  promptResolve = null;
  if (resolve) resolve(promptIsResult ? true : value);
}
$('deleteConfirmBtn').addEventListener('click', () => hideDeletePrompt(true));
$('deleteCancelBtn').addEventListener('click', () => hideDeletePrompt(false));
$('deleteOverlay').addEventListener('click', (e) => {
  if (e.target === $('deleteOverlay')) hideDeletePrompt(false);
});
/* While the popup (or context menu) is open, shortcuts behind it must
   not fire: capture-phase handler swallows keys, Enter confirms,
   Esc cancels, Tab cycles between the popup buttons. */
document.addEventListener('keydown', (e) => {
  if (deletePromptOpen) {
    e.stopPropagation();
    if (e.key === 'Enter') {
      e.preventDefault();
      // Enter activates the focused button: cancel stays cancel.
      hideDeletePrompt(document.activeElement !== $('deleteCancelBtn'));
    }
    else if (e.key === 'Escape') { e.preventDefault(); hideDeletePrompt(false); }
    else if (e.key === 'Tab') {
      e.preventDefault();
      const btns = [$('deleteCancelBtn'), $('deleteConfirmBtn')]
        .filter((b) => !b.classList.contains('hidden'));
      const at = btns.indexOf(document.activeElement);
      btns[(at + (e.shiftKey ? -1 : 1) + btns.length) % btns.length].focus();
    }
    return;
  }
  if (contextMenuOpen && e.key === 'Escape') {
    e.stopPropagation();
    e.preventDefault();
    closeContextMenu();
  }
}, true);

/* ---------- context menu ---------- */
let contextMenuOpen = false;
function closeContextMenu() {
  contextMenuOpen = false;
  const menu = $('itemContextMenu');
  if (menu) menu.classList.add('hidden');
}
export { closeContextMenu };
export function isContextMenuOpen() { return contextMenuOpen; }
export function openItemContextMenu(item, event) {
  const menu = $('itemContextMenu');
  if (!menu) return;
  const targets = multiSelectedIds.has(item.id) && multiSelectedIds.size > 1
    ? selectedItems() : [item];
  const deletable = targets.some((i) => ComicCore.isDeletableKind(i.kind));
  const renamable = targets.some((i) => ComicCore.isRenamableKind(i.kind));
  const entries = [
    { label: t('menu.open'), action: () => openLibraryItem(item) },
    ...cullMenuEntries(targets),
    {
      label: t('menu.renameInline'), disabled: !renamable,
      action: () => hooks.startInlineRename
        && hooks.startInlineRename(item),
    },
    {
      label: t('menu.renamePattern'), disabled: !renamable,
      action: () => hooks.openRename && hooks.openRename(targets),
    },
    {
      label: t('menu.delete'), disabled: !deletable,
      action: () => requestDelete(targets, false, 'library'),
    },
    {
      label: t('menu.deletePermanent'), disabled: !deletable, danger: true,
      action: () => requestDelete(targets, true, 'library'),
    },
    {
      label: t('menu.refreshThumb'),
      action: () => { for (const target of targets) refreshItemCover(target); },
    },
    {
      label: t('menu.reveal'), disabled: !item.path,
      action: async () => {
        try {
          const ok = await window.viewer.revealInExplorer(item.path);
          if (ok === false) toast(t('menu.revealFailed'));
        } catch { toast(t('menu.revealFailed')); }
      },
    },
  ];
  menu.replaceChildren();
  for (const entry of entries) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = entry.danger ? 'context-menu-item danger' : 'context-menu-item';
    btn.textContent = entry.label;
    btn.title = entry.label;
    btn.disabled = !!entry.disabled;
    btn.addEventListener('click', () => {
      closeContextMenu();
      entry.action();
    });
    menu.appendChild(btn);
  }
  menu.classList.remove('hidden');
  contextMenuOpen = true;
  const x = event ? event.clientX : 0;
  const y = event ? event.clientY : 0;
  menu.style.left = `${Math.max(4, Math.min(x, window.innerWidth - 240))}px`;
  menu.style.top = `${Math.max(4, Math.min(y, window.innerHeight - 200))}px`;
}
document.addEventListener('pointerdown', (e) => {
  if (!contextMenuOpen) return;
  const menu = $('itemContextMenu');
  if (menu && !menu.contains(e.target)) closeContextMenu();
}, true);
els.libraryMain.addEventListener('scroll', () => {
  if (contextMenuOpen) closeContextMenu();
}, { passive: true });
window.addEventListener('resize', () => {
  if (contextMenuOpen) closeContextMenu();
});
const selectionModeBtn = $('selectionModeBtn');
if (selectionModeBtn) {
  selectionModeBtn.addEventListener('click', () => {
    setSelectionModeUi(!selectionMode);
  });
}
$('selectionDeleteBtn').addEventListener('click', (e) => {
  requestDeleteSelection(!!e.shiftKey);
});
$('selectionClearBtn').addEventListener('click', () => clearSelection());

/* ---------- delete flow ---------- */
function setLoadingCancelVisible(visible) {
  $('loadingCancelBtn').classList.toggle('hidden', !visible);
}
function localizeParams(params) {
  const out = {};
  for (const [key, value] of Object.entries(params || {})) {
    out[key] = typeof value === 'number' ? formatNumber(value) : value;
  }
  return out;
}
function errorReason(errorKind) {
  const known = ['not_found', 'permission', 'locked',
    'recycle_unavailable', 'unsupported_kind'];
  return t(`delete.error.${known.includes(errorKind) ? errorKind : 'other'}`);
}
function itemName(item) { return item.fileName || item.name || item.path || ''; }

async function executeDelete(targets, permanent) {
  deleteInProgress = true;
  showLoading(t('delete.deleting'));
  setLoadingCancelVisible(false);
  try {
    const response = await window.viewer.deleteItems(targets, permanent, settings.cullPairDelete !== false);
    const results = (response && response.results) || [];
    const byId = new Map(results.map((r) => [r.id, r]));
    const byPath = new Map(results.map((r) => [r.path, r]));
    const succeeded = [];
    const failed = [];
    for (const item of targets) {
      const r = byId.get(item.id) || byPath.get(item.path);
      if (r && r.ok) succeeded.push(item);
      else failed.push({ item, errorKind: (r && r.errorKind) || 'other' });
    }
    return { succeeded, failed };
  } catch (err) {
    logEvent('delete_failed', err);
    return {
      succeeded: [],
      failed: targets.map((item) => ({ item, errorKind: 'other' })),
    };
  } finally {
    deleteInProgress = false;
    hideLoading();
    setLoadingCancelVisible(true);
  }
}

function isVirtualArchiveItem(item) {
  return item && (item.kind === 'archive-chapter'
    || item.kind === 'nested-archive');
}
/* Chapter/nested delete removes the WHOLE outer file, so every
   sibling sharing its path is gone too: the next volume is the
   outer list's next item, never another chapter of the deleted
   file (v2.8.5). */
function outerAfterDelete(item) {
  const outer = reader ? reader.outerCtx : null;
  if (!outer || !outer.siblings) return null;
  const remaining = outer.siblings.filter((i) => i.path !== item.path);
  const next = outer.siblings.slice((outer.index || 0) + 1)
    .find((i) => i.path !== item.path) || null;
  const prev = outer.siblings.slice(0, outer.index || 0).reverse()
    .find((i) => i.path !== item.path) || null;
  return { outer, remaining, next, prev };
}
function returnToLibraryAfterDelete(item) {
  clearSelection();
  if (isVirtualArchiveItem(item)) {
    const ctx = outerAfterDelete(item);
    const parentPath = (ctx && ctx.outer.parentPath)
      || (reader ? reader.parentPath : null);
    const neighbor = ctx ? (ctx.next || ctx.prev) : null;
    if (parentPath) {
      openLibrary(parentPath, {
        restore: true, selectedId: neighbor ? neighbor.id : undefined,
      });
    } else {
      renderLibrary({ resetScroll: true });
    }
    return;
  }
  const parentPath = reader ? reader.parentPath : null;
  const siblings = (reader && reader.siblings) || [];
  const at = siblings.findIndex((i) => i.id === item.id);
  const neighbor = siblings[at + 1] || siblings[at - 1] || null;
  if (parentPath && !library.virtualArchive
      && library.path === parentPath && library.items.length) {
    const state = libraryNavStates.get(libraryStateKey())
      || { scrollTop: 0, search: els.search.value };
    state.selectedId = neighbor ? neighbor.id : null;
    state.focusId = state.selectedId;
    removeLibraryItems([item.id], { restoreState: state });
  } else if (parentPath) {
    openLibrary(parentPath, {
      restore: true, selectedId: neighbor ? neighbor.id : undefined,
    });
  } else {
    removeLibraryItems([item.id]);
    renderLibrary({ resetScroll: true });
  }
}

/* After deleting the volume being read, open the next volume in
   the same basis/sort order the siblings already follow; only
   when there is no next volume return to the library. */
async function openNextAfterDelete(item) {
  clearSelection();
  if (isVirtualArchiveItem(item)) {
    const ctx = outerAfterDelete(item);
    if (ctx && ctx.next && hooks.openReaderBook) {
      await hooks.openReaderBook(ctx.next, ctx.remaining,
        ctx.remaining.indexOf(ctx.next), ctx.outer.parentPath, 0);
      return;
    }
    returnToLibraryAfterDelete(item);
    return;
  }
  const parentPath = reader ? reader.parentPath : null;
  const siblings = (reader && reader.siblings) || [];
  const at = siblings.findIndex((i) => i.id === item.id);
  const remaining = siblings.filter((i) => i.id !== item.id);
  const next = at >= 0 ? remaining[at] : null;
  if (library.items.length) removeLibraryItems([item.id]);
  if (next && hooks.openReaderBook) {
    await hooks.openReaderBook(next, remaining, at, parentPath, 0);
    return;
  }
  returnToLibraryAfterDelete(item);
}

async function finalizeDelete({ succeeded, failed, recycled, permanentCount, context }) {
  // Backend dropped progress for the deleted books only.
  loadResumeSlot();
  const readerItem = context === 'reader' && reader ? reader.item : null;
  const readerDeleted = readerItem
    && succeeded.some((i) => i.id === readerItem.id);
  if (context === 'library') {
    for (const item of succeeded) multiSelectedIds.delete(item.id);
    for (const { item } of failed) multiSelectedIds.add(item.id);
    if (failed.length) setSelectionAnchorId(failed[0].item.id);
    if (succeeded.length) {
      // A deleted chapter/nested item took its whole outer file:
      // every virtual item sharing that path leaves the list.
      const gonePaths = new Set(succeeded
        .filter((i) => isVirtualArchiveItem(i)).map((i) => i.path));
      const ids = succeeded.map((i) => i.id);
      if (gonePaths.size) {
        for (const item of library.items) {
          if (gonePaths.has(item.path) && !ids.includes(item.id)) {
            ids.push(item.id);
            multiSelectedIds.delete(item.id);
          }
        }
      }
      removeLibraryItems(ids);
    }
    selectionChanged();
  } else if (readerDeleted) {
    await openNextAfterDelete(readerItem);
  }
  const doneLines = [];
  if (recycled > 0) {
    doneLines.push(recycled === 1 && succeeded.length === 1
      ? t('delete.doneRecycle')
      : t('delete.doneCountRecycle', { count: formatNumber(recycled) }));
  }
  if (permanentCount > 0) {
    doneLines.push(permanentCount === 1 && succeeded.length === 1
      ? t('delete.donePermanent')
      : t('delete.doneCountPermanent', { count: formatNumber(permanentCount) }));
  }
  if (!failed.length) {
    if (doneLines.length) toast(doneLines.join(' · '));
    return true;
  }
  if (context === 'reader' && !readerDeleted && failed.length === 1
      && !succeeded.length) {
    toast(t('delete.failedWithReason', {
      name: itemName(failed[0].item),
      reason: errorReason(failed[0].errorKind),
    }));
    return false;
  }
  await showDeletePrompt({
    title: t('delete.resultTitle'),
    lines: [
      ...doneLines,
      t('delete.partialFailed', { count: formatNumber(failed.length) }),
      ...failed.map(({ item, errorKind }) => t('delete.failedWithReason', {
        name: itemName(item), reason: errorReason(errorKind),
      })),
    ],
    confirmLabel: t('delete.resultOk'),
    danger: false,
    result: true,
  });
  return succeeded.length > 0;
}

let deletePlanning = false;
export async function requestDelete(items, permanent, context) {
  if (deletePromptOpen || deleteInProgress || deletePlanning
      || !items || !items.length) {
    return false;
  }
  deletePlanning = true;
  try {
    return await requestDeleteInner(items, permanent, context);
  } finally {
    deletePlanning = false;
  }
}
async function requestDeleteInner(items, permanent, context) {
  closeContextMenu();
  const targets = items.filter((i) => ComicCore.isDeletableKind(i.kind));
  if (!targets.length) {
    toast(t('delete.undeletable'));
    return false;
  }
  const skippedLocal = items.length - targets.length;
  showLoading(t('delete.planning'));
  setLoadingCancelVisible(false);
  let plan = null;
  try {
    plan = await window.viewer.planDelete(targets, settings.cullPairDelete !== false);
  } catch (err) {
    logEvent('plan_delete_failed', err);
    toast(t('delete.planFailed'));
    return false;
  } finally {
    hideLoading();
    setLoadingCancelVisible(true);
  }
  if (plan && plan.ok === false && !(plan.deletableCount > 0)) {
    toast(t('delete.undeletable'));
    return false;
  }
  if (plan && skippedLocal > 0) {
    plan = { ...plan, skippedCount: (plan.skippedCount || 0) + skippedLocal };
  }
  const model = ComicCore.deleteConfirmModel({
    items: targets, plan, permanent, locale: currentLocale(),
  });
  const confirmed = await showDeletePrompt({
    title: t(model.titleKey),
    lines: model.lines.map((line) => t(line.key, localizeParams(line.params))),
    confirmLabel: t(model.confirmKey),
    danger: model.danger,
  });
  if (!confirmed) return false;
  /* One approval covers everything the popup stated: items the
     plan predicted bin-less (NAS/UNC etc.) delete permanently,
     the rest recycle. If a prediction still misses and the shell
     reports recycle_unavailable, that surfaces as a failure
     notice in finalizeDelete — never a second approval prompt
     for items the user already approved. */
  const unavailableIds = new Set(
    (!permanent && plan && plan.recycleUnavailableIds) || []);
  const permanentTargets = permanent
    ? targets : targets.filter((i) => unavailableIds.has(i.id));
  const recycleTargets = permanent
    ? [] : targets.filter((i) => !unavailableIds.has(i.id));
  const succeeded = [];
  const failed = [];
  let recycled = 0;
  let permanentCount = 0;
  if (recycleTargets.length) {
    const r = await executeDelete(recycleTargets, false);
    succeeded.push(...r.succeeded);
    failed.push(...r.failed);
    recycled = r.succeeded.length;
  }
  if (permanentTargets.length) {
    const r = await executeDelete(permanentTargets, true);
    succeeded.push(...r.succeeded);
    failed.push(...r.failed);
    permanentCount = r.succeeded.length;
  }
  return finalizeDelete({
    succeeded, failed, recycled, permanentCount, context,
  });
}

export function requestDeleteSelection(permanent) {
  let items = selectedItems();
  if (!items.length && librarySelectedId) {
    const focused = sortedItems().find((i) => i.id === librarySelectedId);
    if (focused) items = [focused];
  }
  if (!items.length) return Promise.resolve(false);
  return requestDelete(items, permanent, 'library');
}
export async function requestDeleteReaderItem(permanent) {
  if (!reader || !reader.item) return false;
  if (reader.photoBook) {
    // Delete the photo on screen, not the one originally
    // clicked, and never fall back to the folder item when the
    // sibling lookup fails (v2.8.5): build the target from
    // page.source itself.
    const page = reader.pages[reader.page];
    if (page && page.source) {
      const target = (reader.siblings || [])
        .find((i) => i.path === page.source && i.kind === 'photo');
      if (target) {
        if (target.id !== reader.item.id) {
          reader.item = target;
          reader.index = reader.siblings.indexOf(target);
        }
        return requestDelete([target], permanent, 'reader');
      }
      const name = page.name
        || String(page.source).split(/[\\/]/).pop() || '';
      const built = {
        id: page.source, kind: 'photo', path: page.source,
        name, fileName: name,
        ext: name.includes('.') ? `.${name.split('.').pop().toLowerCase()}` : '',
      };
      const book = reader;
      const at = reader.page;
      const ok = await requestDelete([built], permanent, 'reader');
      if (ok && reader === book) {
        // Folder book: drop the deleted page and stay in place.
        book.pages.splice(at, 1);
        if (!book.pages.length) {
          returnToLibraryAfterDelete(book.item);
        } else {
          book.page = Math.min(at, book.pages.length - 1);
          if (hooks.rerenderReader) hooks.rerenderReader();
        }
      }
      return ok;
    }
  }
  return requestDelete([reader.item], permanent, 'reader');
}

/* ---------- rubber-band selection (v2.1.0) ---------- */
/* Drag on empty space sweeps a selection band. Selection is
   computed from geometry over the whole displayed order (not just
   rendered cells), and dragging near the top/bottom edge
   auto-scrolls, so the band keeps selecting while scrolling.
   Ctrl/Cmd adds to the existing selection; a plain drag replaces
   it; a plain click on empty space clears it. */
let bandDrag = null;
function bandContentPoint(e) {
  const main = els.libraryMain;
  const rect = main.getBoundingClientRect();
  return {
    x: e.clientX - rect.left + main.scrollLeft,
    y: e.clientY - rect.top + main.scrollTop,
    clientY: e.clientY,
  };
}
function bandApply() {
  const m = currentLibraryMetrics();
  if (!bandDrag || !m) return;
  const indices = rubberBandIndices({
    count: displayedItemsList().length, cols: m.cols, colW: m.colW,
    cellH: m.cellH, gap: m.gap,
    topOffset: libraryTopOffset(),
    rect: {
      x1: bandDrag.startX, y1: bandDrag.startY,
      x2: bandDrag.curX, y2: bandDrag.curY,
    },
  });
  const ids = new Set(bandDrag.baseIds);
  for (const index of indices) ids.add(displayedItemsList()[index].id);
  setSelectionIds(ids);
  const band = $('rubberBand');
  if (band) {
    band.classList.remove('hidden');
    band.style.left = `${Math.min(bandDrag.startX, bandDrag.curX)}px`;
    band.style.top = `${Math.min(bandDrag.startY, bandDrag.curY)}px`;
    band.style.width = `${Math.abs(bandDrag.curX - bandDrag.startX)}px`;
    band.style.height = `${Math.abs(bandDrag.curY - bandDrag.startY)}px`;
  }
}
function bandAutoScroll() {
  if (!bandDrag) return;
  const main = els.libraryMain;
  const rect = main.getBoundingClientRect();
  const edge = 48;
  // Top trigger sits below the floating library bar (v2.7.5):
  // dragging into the bar's band auto-scrolls up.
  const topEdge = rect.top + libraryTopOffset();
  let delta = 0;
  if (bandDrag.clientY < topEdge) {
    delta = -Math.min(40, Math.ceil((topEdge - bandDrag.clientY) / 3));
  } else if (bandDrag.clientY > rect.bottom - edge) {
    delta = Math.min(40, Math.ceil((bandDrag.clientY - (rect.bottom - edge)) / 3));
  }
  if (delta) {
    const before = main.scrollTop;
    main.scrollTop += delta;
    // Only extend the band by the scroll that actually happened;
    // at the scroll limit the box must stop growing.
    bandDrag.curY += main.scrollTop - before;
    bandApply();
  }
  bandDrag.raf = requestAnimationFrame(bandAutoScroll);
}
els.libraryMain.addEventListener('pointerdown', (e) => {
  if (view !== 'library' || e.button !== 0) return;
  const cell = e.target.closest ? e.target.closest('.lib-item') : null;
  if (cell) return; // drags starting on a cell are not band drags
  if (e.target.closest && e.target.closest(
    'button, input, select, a, #libraryEmpty')) return;
  const point = bandContentPoint(e);
  bandDrag = {
    startX: point.x, startY: point.y,
    curX: point.x, curY: point.y, clientY: point.clientY,
    moved: false,
    additive: !!(e.ctrlKey || e.metaKey),
    baseIds: (e.ctrlKey || e.metaKey) ? [...multiSelectedIds] : [],
    raf: null,
  };
  if (els.libraryMain.setPointerCapture) {
    try { els.libraryMain.setPointerCapture(e.pointerId); } catch { /* noop */ }
  }
});
els.libraryMain.addEventListener('pointermove', (e) => {
  if (!bandDrag) return;
  const point = bandContentPoint(e);
  bandDrag.curX = point.x;
  bandDrag.curY = point.y;
  bandDrag.clientY = point.clientY;
  if (!bandDrag.moved
      && Math.hypot(point.x - bandDrag.startX,
        point.y - bandDrag.startY) < 4) return;
  if (!bandDrag.moved) {
    bandDrag.moved = true;
    bandDrag.raf = requestAnimationFrame(bandAutoScroll);
  }
  e.preventDefault();
  bandApply();
});
for (const evt of ['pointerup', 'pointercancel']) {
  els.libraryMain.addEventListener(evt, () => {
    if (!bandDrag) return;
    const wasDrag = bandDrag.moved;
    const additive = bandDrag.additive;
    if (bandDrag.raf) cancelAnimationFrame(bandDrag.raf);
    bandDrag = null;
    const band = $('rubberBand');
    if (band) band.classList.add('hidden');
    if (!wasDrag && !additive) {
      setSelectionIds(new Set()); // plain empty click clears
    }
  });
}
