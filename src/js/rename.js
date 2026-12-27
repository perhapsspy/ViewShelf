/* Rename UI (v2.0.0): single rename (F2 / context menu) and batch
   pattern rename over an editable sheet (v2.3.0): the pattern
   fills the new-name cells, then each cell can be hand-edited,
   range-selected and paste-filled like a spreadsheet. Conflict /
   duplicate /
   invalid rows are excluded and marked; the backend re-validates
   authoritatively. One level of undo via the swapped rename call.
   Copy/move/new-folder/extract are deliberately absent — that is
   Explorer's job. */
// <imports>
import { selectedItems } from './delete.js';
import { formatNumber, t } from './i18n.js';
import {
  ensureLibraryItemVisible, findLibraryItemEl, invalidateBackendIndex,
  libraryColumnCount, libraryItemAtOffset, remapKnownPageCount,
  renderLibrary, sortedItems,
} from './library.js';
import { invalidateDuplicateCache } from './library-sort.js';
import { loadResumeSlot } from './resume.js';
import {
  $, els, hooks, library, librarySelectedId, multiSelectedIds, resumeSlot,
  setLibrarySelectedId, view,
} from './state.js';
import { toast } from './util.js';
// </imports>

export let renamePromptOpen = false;
let renameItems = [];
let renameRows = [];
/* Batch sheet state: full new name per item id. Cells the user
   hand-edited (manualSheetIds) survive later pattern tweaks —
   the pattern only refills cells nobody touched. */
let sheetNames = new Map();
let manualSheetIds = new Set();
let sheetSelectedIds = new Set();
let sheetAnchorId = null;
const sheetInputs = new Map(); // id -> input element
const sheetRowEls = new Map(); // id -> row element
let lastUndo = null; // [{item(new identity), newName(old name)}]
let undoTimer = null;

/* Apply successful renames in place: identity (id/path/name/tags)
   follows the new name, selection is remapped, list re-sorts and
   the index rail recomputes (backend section map dropped). */
function applyLibraryRenames(renames) {
  const byOldId = new Map(renames.map((r) => [r.oldId, r]));
  for (const item of library.items) {
    const r = byOldId.get(item.id);
    if (!r) continue;
    item.id = r.newPath;
    item.path = r.newPath;
    item.fileName = r.newName;
    const stem = ComicCore.splitFileName(r.newName, item.kind).stem;
    const parsed = ComicCore.parseNameTags(stem);
    item.name = stem;
    item.tags = parsed.tags;
    item.title = parsed.title;
    remapKnownPageCount(r.oldId, r.newPath);
  }
  for (const r of renames) {
    if (multiSelectedIds.delete(r.oldId)) multiSelectedIds.add(r.newPath);
    if (librarySelectedId === r.oldId) setLibrarySelectedId(r.newPath);
  }
  invalidateBackendIndex();
  existingCache = null; // names mutated in place (see sheetExisting)
  // Names mutated in place: duplicate groups key on the stem.
  invalidateDuplicateCache();
  renderLibrary({ preserveScroll: true });
  if (hooks.selectionChanged) hooks.selectionChanged();
}

function currentOptions() {
  return {
    find: $('renameFind').value,
    replace: $('renameReplace').value,
    prefix: $('renamePrefix').value,
    suffix: $('renameSuffix').value,
    tagFormat: $('renameTagFormat').value,
    numbering: $('renameNumbering').checked,
    numberStart: Number($('renameNumberStart').value) || 0,
    numberPad: Number($('renameNumberPad').value) || 0,
    numberPosition: $('renameNumberPosition').value,
    includeExt: $('renameIncludeExt').checked,
  };
}

/* Existing-names list for conflict checks, cached across
   keystrokes: rebuilding it (and renamePreview's taken-map over
   it) mapped the whole folder on every typed character. The
   cache key is the items array + length (scan chunks push,
   deletes reassign); in-place renames invalidate explicitly in
   applyLibraryRenames, the only name-mutation path. */
let existingCache = null; // {items, length, list}
function sheetExisting() {
  if (existingCache && existingCache.items === library.items
      && existingCache.length === library.items.length) {
    return existingCache.list;
  }
  const list = library.items.map((i) => ({
    id: i.id, name: i.fileName || i.name,
  }));
  existingCache = { items: library.items, length: library.items.length, list };
  return list;
}
function cellDisplay(item, fullName, includeExt) {
  if (includeExt) return { value: fullName, ext: '' };
  const origExt = ComicCore.splitFileName(
    item.fileName || item.name, item.kind).ext;
  const stem = origExt && fullName.toLowerCase()
    .endsWith(origExt.toLowerCase())
    ? fullName.slice(0, -origExt.length)
    : ComicCore.splitFileName(fullName, item.kind).stem;
  return { value: stem, ext: origExt };
}
function composeCellName(item, typed, includeExt) {
  if (includeExt) return typed;
  const ext = ComicCore.splitFileName(
    item.fileName || item.name, item.kind).ext;
  return typed + ext;
}

/* Recompute rows from sheetNames and paint statuses in place.
   Inputs are never rebuilt here, so typing keeps focus/caret. */
function refreshSheet(forceValues = false) {
  const single = renameItems.length === 1;
  const opts = currentOptions();
  if (single) {
    const item = renameItems[0];
    const typed = $('renameSingleInput').value;
    opts.singleName = opts.includeExt
      ? typed
      : typed + ComicCore.splitFileName(item.fileName || item.name, item.kind).ext;
    renameRows = ComicCore.renamePreview(renameItems, opts, sheetExisting());
  } else {
    // Pattern fills every cell the user has not hand-edited.
    const generated = ComicCore.renamePreview(
      renameItems, opts, sheetExisting());
    for (const row of generated) {
      if (!manualSheetIds.has(row.id)) sheetNames.set(row.id, row.newName);
    }
    renameRows = ComicCore.renamePreview(renameItems,
      { namesById: Object.fromEntries(sheetNames) }, sheetExisting());
    for (const row of renameRows) {
      const el = sheetRowEls.get(row.id);
      const input = sheetInputs.get(row.id);
      if (!el || !input) continue;
      const bad = row.status !== 'ok' && row.status !== 'unchanged';
      el.className = 'rename-row'
        + (row.status === 'ok' ? ' changed' : '')
        + (bad ? ' skipped invalid' : '')
        + (sheetSelectedIds.has(row.id) ? ' sheet-selected' : '')
        + (manualSheetIds.has(row.id) ? ' manual' : '');
      input.classList.toggle('invalid', bad);
      const { value, ext } = cellDisplay(row.item, row.newName, opts.includeExt);
      if ((forceValues || document.activeElement !== input)
          && input.value !== value) {
        input.value = value;
      }
      const extEl = el.querySelector('.rename-ext');
      if (extEl) extEl.textContent = ext;
      const status = el.querySelector('.status');
      if (status) {
        status.textContent = row.status === 'ok'
          ? '' : t(`rename.status.${row.status}`);
      }
    }
  }
  const ok = renameRows.filter((r) => r.status === 'ok').length;
  $('renameSummary').textContent = t('rename.summary', {
    ok: formatNumber(ok),
    skip: formatNumber(renameRows.length - ok),
  });
  $('renameApplyBtn').disabled = ok === 0;
}
/* Back-compat name for the pattern/single input listeners. */
function refreshPreview() { refreshSheet(); }

function focusSheetCell(index) {
  const item = renameItems[index];
  if (!item) return;
  const input = sheetInputs.get(item.id);
  if (input) {
    input.focus();
    if (input.select) input.select();
  }
}
function selectSheetRow(item, e) {
  const index = renameItems.findIndex((i) => i.id === item.id);
  if (e && e.shiftKey && sheetAnchorId) {
    const anchor = renameItems.findIndex((i) => i.id === sheetAnchorId);
    if (anchor >= 0) {
      const [lo, hi] = anchor <= index ? [anchor, index] : [index, anchor];
      sheetSelectedIds = new Set(
        renameItems.slice(lo, hi + 1).map((i) => i.id));
    }
  } else if (e && (e.ctrlKey || e.metaKey)) {
    if (sheetSelectedIds.has(item.id)) sheetSelectedIds.delete(item.id);
    else sheetSelectedIds.add(item.id);
    sheetAnchorId = item.id;
  } else {
    sheetSelectedIds = new Set([item.id]);
    sheetAnchorId = item.id;
  }
  refreshSheet();
}
/* Paste lines into the selected rows (or downward from the
   focused row when nothing multi-selected), Excel-style. */
function pasteIntoSheet(text, fromItem) {
  const lines = ComicCore.pasteNames(text);
  if (lines.length < 2) return false;
  const includeExt = $('renameIncludeExt').checked;
  let targets;
  if (sheetSelectedIds.size > 1) {
    targets = renameItems.filter((i) => sheetSelectedIds.has(i.id));
  } else {
    const start = Math.max(0,
      renameItems.findIndex((i) => fromItem && i.id === fromItem.id));
    targets = renameItems.slice(start);
  }
  let filled = 0;
  for (let i = 0; i < Math.min(lines.length, targets.length); i += 1) {
    const item = targets[i];
    let typed = lines[i];
    if (!includeExt) {
      const ext = ComicCore.splitFileName(
        item.fileName || item.name, item.kind).ext;
      if (ext && typed.toLowerCase().endsWith(ext.toLowerCase())) {
        typed = typed.slice(0, -ext.length);
      }
    }
    sheetNames.set(item.id, composeCellName(item, typed, includeExt));
    manualSheetIds.add(item.id);
    filled += 1;
  }
  if (filled) refreshSheet(true);
  return filled > 0;
}

/* Build the editable sheet once per dialog open. */
function buildSheet() {
  const box = $('renameSheet');
  box.replaceChildren();
  sheetInputs.clear();
  sheetRowEls.clear();
  renameItems.forEach((item, index) => {
    const el = document.createElement('div');
    el.className = 'rename-row';
    const oldEl = document.createElement('span');
    oldEl.className = 'old';
    oldEl.textContent = item.fileName || item.name;
    oldEl.title = oldEl.textContent;
    const arrow = document.createElement('span');
    arrow.className = 'arrow';
    arrow.textContent = '→';
    const cell = document.createElement('span');
    cell.className = 'rename-cell';
    const input = document.createElement('input');
    input.type = 'text';
    input.maxLength = 255; // Windows filename component limit
    input.className = 'rename-sheet-input';
    input.setAttribute('autocomplete', 'off');
    input.setAttribute('spellcheck', 'false');
    input.setAttribute('aria-label', t('rename.newName'));
    const extEl = document.createElement('span');
    extEl.className = 'rename-ext dim';
    cell.append(input, extEl);
    const status = document.createElement('span');
    status.className = 'status';
    el.append(oldEl, arrow, cell, status);
    box.appendChild(el);
    sheetInputs.set(item.id, input);
    sheetRowEls.set(item.id, el);

    input.addEventListener('input', () => {
      manualSheetIds.add(item.id);
      sheetNames.set(item.id, composeCellName(
        item, input.value, $('renameIncludeExt').checked));
      refreshSheet();
    });
    input.addEventListener('click', (e) => selectSheetRow(item, e));
    input.addEventListener('keydown', (e) => {
      e.stopPropagation();
      if (e.key === 'Tab') {
        e.preventDefault();
        const next = index + (e.shiftKey ? -1 : 1);
        if (next >= renameItems.length) $('renameApplyBtn').focus();
        else if (next < 0) $('renameCancelBtn').focus();
        else focusSheetCell(next);
      } else if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
        e.preventDefault();
        applyRename();
      } else if (e.key === 'Enter') {
        e.preventDefault();
        focusSheetCell(index + (e.shiftKey ? -1 : 1));
      } else if (e.key === 'ArrowDown') {
        e.preventDefault();
        focusSheetCell(index + 1);
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        focusSheetCell(index - 1);
      } else if (e.key === 'Escape') {
        e.preventDefault();
        closeRename();
      }
    });
    input.addEventListener('paste', (e) => {
      const text = e.clipboardData
        ? e.clipboardData.getData('text') : '';
      if (pasteIntoSheet(text, item)) e.preventDefault();
    });
  });
}

export function openRename(items) {
  const targets = (items || []).filter((i) => ComicCore.isRenamableKind(i.kind));
  if (!targets.length) {
    toast(t('rename.unrenamable'));
    return;
  }
  renameItems = targets;
  sheetNames = new Map();
  manualSheetIds = new Set();
  sheetSelectedIds = new Set();
  sheetAnchorId = null;
  const single = targets.length === 1;
  $('renameTitle').textContent = single
    ? t('rename.title.single')
    : t('rename.title.batch', { count: formatNumber(targets.length) });
  $('renameSingleRow').classList.toggle('hidden', !single);
  $('renamePattern').classList.toggle('hidden', single);
  $('renameSheetWrap').classList.toggle('hidden', single);
  $('renameIncludeExt').checked = false;
  if (single) {
    const item = targets[0];
    $('renameSingleInput').value =
      ComicCore.splitFileName(item.fileName || item.name, item.kind).stem;
  }
  renamePromptOpen = true;
  $('renameOverlay').classList.remove('hidden');
  if (!single) buildSheet();
  refreshPreview();
  const focusEl = single ? $('renameSingleInput') : $('renameFind');
  focusEl.focus();
  if (single) focusEl.select();
}

function closeRename() {
  renamePromptOpen = false;
  $('renameOverlay').classList.add('hidden');
  renameItems = [];
  renameRows = [];
  sheetNames = new Map();
  manualSheetIds = new Set();
  sheetSelectedIds = new Set();
  sheetAnchorId = null;
  sheetInputs.clear();
  sheetRowEls.clear();
}

/* F2 / selection-bar entry: multi-selection opens the pattern
   batch dialog; a single item edits inline in the list
   (Excel-style), same as clicking its name. */
export function requestRename() {
  if (view !== 'library') return;
  if (multiSelectedIds.size > 1) return openRename(selectedItems());
  const item = multiSelectedIds.size === 1
    ? selectedItems()[0]
    : sortedItems().find((i) => i.id === librarySelectedId);
  if (item) startInlineRename(item);
}

async function applyRename() {
  const rows = renameRows.filter((r) => r.status === 'ok');
  if (!rows.length) return;
  closeRename();
  await executeRenames(rows);
}

/* Shared by pattern popup and inline editing: run the backend
   rename, remap identities/selection, arm one-level undo.
   Returns the rows that actually renamed. */
async function executeRenames(rows) {
  const pairs = rows.map((r) => ({ item: r.item, newName: r.newName }));
  let results = [];
  try {
    const res = await window.viewer.renameItems(pairs);
    results = (res && res.results) || [];
  } catch {
    toast(t('rename.failed', { count: formatNumber(rows.length) }));
    return [];
  }
  const renames = [];
  const undoPairs = [];
  let failed = 0;
  const failureReasons = [];
  results.forEach((result, i) => {
    const row = rows[i];
    if (!row) return;
    if (result && result.ok) {
      renames.push({
        oldId: row.item.id, newPath: result.newPath, newName: row.newName,
      });
      undoPairs.push({
        item: { ...row.item, id: result.newPath, path: result.newPath, fileName: row.newName },
        newName: row.oldName,
        oldId: result.newPath,
        newPath: row.item.path,
        newNameAfterUndo: row.oldName,
      });
    } else {
      failed += 1;
      const kind = (result && result.errorKind) || 'other';
      failureReasons.push(`${row.oldName}: ${t(`rename.error.${kind}`)}`);
    }
  });
  if (renames.length) {
    applyLibraryRenames(renames);
    // Resume slot identity follows in the backend; drop the stale
    // in-memory copy if it pointed at a renamed item.
    // Backend carried progress over the rename; reload it.
    loadResumeSlot();
    lastUndo = undoPairs;
    showUndoToast(t('rename.done', { count: formatNumber(renames.length) }));
  }
  if (failed) {
    const shown = failureReasons.slice(0, 3).join(' · ');
    const more = failureReasons.length > 3
      ? ` · ${t('rename.failedMore', { count: formatNumber(failureReasons.length - 3) })}`
      : '';
    toast(`${t('rename.failed', { count: formatNumber(failed) })} — ${shown}${more}`);
  }
  return renames;
}

function showUndoToast(text) {
  $('undoToastText').textContent = text;
  $('undoToast').classList.remove('hidden');
  clearTimeout(undoTimer);
  undoTimer = setTimeout(() => {
    $('undoToast').classList.add('hidden');
    lastUndo = null;
  }, 10000);
}

document.addEventListener('keydown', (e) => {
  if (!lastUndo || renamePromptOpen) return;
  if (!(e.ctrlKey || e.metaKey) || e.shiftKey || e.altKey) return;
  if (e.key.toLowerCase() !== 'z') return;
  const ae = document.activeElement;
  if (ae && ['INPUT', 'TEXTAREA', 'SELECT'].includes(ae.tagName)) return;
  e.preventDefault();
  $('undoBtn').click();
});
$('undoBtn').addEventListener('click', async () => {
  if (!lastUndo) return;
  const undo = lastUndo;
  lastUndo = null;
  $('undoToast').classList.add('hidden');
  try {
    const res = await window.viewer.renameItems(
      undo.map((u) => ({ item: u.item, newName: u.newName })));
    const results = (res && res.results) || [];
    const renames = [];
    let failed = 0;
    results.forEach((result, i) => {
      if (result && result.ok) {
        renames.push({
          oldId: undo[i].oldId,
          newPath: result.newPath,
          newName: undo[i].newNameAfterUndo,
        });
      } else failed += 1;
    });
    if (renames.length) applyLibraryRenames(renames);
    toast(failed ? t('rename.undoFailed') : t('rename.undone'));
  } catch {
    toast(t('rename.undoFailed'));
  }
});

for (const id of ['renameSingleInput', 'renameFind', 'renameReplace',
  'renamePrefix', 'renameSuffix', 'renameNumberStart', 'renameNumberPad']) {
  $(id).addEventListener('input', refreshPreview);
}
for (const id of ['renameTagFormat', 'renameNumbering',
  'renameNumberPosition', 'renameIncludeExt']) {
  $(id).addEventListener('change', () => {
    if (id === 'renameIncludeExt' && renameItems.length === 1) {
      // Toggling extension editing swaps the input between stem
      // and full filename so what you see is what gets renamed.
      const item = renameItems[0];
      const { stem, ext } = ComicCore.splitFileName(
        item.fileName || item.name, item.kind);
      const input = $('renameSingleInput');
      input.value = $('renameIncludeExt').checked
        ? (input.value.endsWith(ext) ? input.value : input.value + ext)
        : (input.value.endsWith(ext)
          ? input.value.slice(0, -ext.length) : input.value || stem);
    }
    if (id === 'renameIncludeExt' && renameItems.length > 1
        && !$('renameIncludeExt').checked) {
      // Extension protection back on: force original extensions.
      for (const item of renameItems) {
        const current = sheetNames.get(item.id);
        if (!current) continue;
        const ext = ComicCore.splitFileName(
          item.fileName || item.name, item.kind).ext;
        sheetNames.set(item.id,
          ComicCore.splitFileName(current, item.kind).stem + ext);
      }
    }
    refreshPreview();
  });
}
$('renameCancelBtn').addEventListener('click', closeRename);
$('renameApplyBtn').addEventListener('click', applyRename);
$('renameOverlay').addEventListener('click', (e) => {
  if (e.target === $('renameOverlay')) closeRename();
});
/* Popup owns keys while open (same pattern as delete popup). */
document.addEventListener('keydown', (e) => {
  if (!renamePromptOpen) return;
  const inSheet = document.activeElement
    && document.activeElement.classList
    && document.activeElement.classList.contains('rename-sheet-input');
  if (inSheet && ['Tab', 'Enter', 'ArrowDown', 'ArrowUp']
    .includes(e.key)) return; // the cell handles movement itself
  e.stopPropagation();
  if (e.key === 'Escape') { e.preventDefault(); closeRename(); }
  else if (e.key === 'Enter'
      && document.activeElement
      && !['SELECT', 'BUTTON'].includes(document.activeElement.tagName)
      && document.activeElement.type !== 'checkbox') {
    e.preventDefault();
    applyRename();
  }
}, true);
const renameBarBtn = $('selectionRenameBtn');
if (renameBarBtn) renameBarBtn.addEventListener('click', requestRename);

/* ---------- Excel-style inline rename (v2.1.0) ---------- */
/* Click a name to edit it in place. Edits accumulate as pending
   rows (changed cells highlighted, conflict/duplicate/invalid
   marked immediately) and apply or discard all at once; applying
   arms the same one-level undo as the pattern popup. Extension
   is always protected here. Tab moves to the next item, Enter
   commits and moves down a row, Esc cancels the current cell.
   Pasting multi-line text with several rows selected fills the
   names in selection order. No fill handle. */
const inlineEdits = new Map(); // id -> {item, stem}
let inlineStatus = new Map(); // id -> row status
let editingId = null;

export function pendingInlineCount() { return inlineEdits.size; }

function inlineItems() {
  const byId = new Map(library.items.map((i) => [i.id, i]));
  const items = [];
  for (const [id, edit] of inlineEdits) {
    const item = byId.get(id);
    if (item) items.push(item);
    else inlineEdits.delete(id);
  }
  return items;
}
function inlineRows() {
  const items = inlineItems();
  const namesById = {};
  for (const item of items) {
    const ext = ComicCore.splitFileName(
      item.fileName || item.name, item.kind).ext;
    namesById[item.id] = inlineEdits.get(item.id).stem + ext;
  }
  return ComicCore.renamePreview(items, { namesById }, sheetExisting());
}
function refreshInlineBar() {
  const rows = inlineRows();
  inlineStatus = new Map(rows.map((r) => [r.id, r.status]));
  const bad = rows.filter((r) => r.status !== 'ok'
    && r.status !== 'unchanged').length;
  const ok = rows.filter((r) => r.status === 'ok').length;
  const bar = $('inlineRenameBar');
  if (bar) {
    bar.classList.toggle('hidden', rows.length === 0 || view !== 'library');
    const summary = $('inlineRenameSummary');
    if (summary) {
      summary.textContent = t('inline.summary', {
        n: formatNumber(rows.length), bad: formatNumber(bad),
      });
    }
    const applyBtn = $('inlineRenameApplyBtn');
    if (applyBtn) applyBtn.disabled = ok === 0;
  }
  return rows;
}
/* Hook for library cells: pending name + status, or null. */
export function inlineRenameState(id) {
  const edit = inlineEdits.get(id);
  if (!edit) return null;
  const ext = ComicCore.splitFileName(
    edit.item.fileName || edit.item.name, edit.item.kind).ext;
  return {
    displayName: edit.stem + ext,
    status: inlineStatus.get(id) || 'ok',
  };
}
function setInlineEdit(item, stem, opts = {}) {
  const original = ComicCore.splitFileName(
    item.fileName || item.name, item.kind).stem;
  if (stem === original) inlineEdits.delete(item.id);
  else inlineEdits.set(item.id, { item, stem });
  if (opts.refresh !== false) refreshInlineBar();
}
export function cancelInlineRenames() {
  inlineEdits.clear();
  editingId = null;
  refreshInlineBar();
  renderLibrary({ preserveScroll: true });
}
export async function applyInlineRenames() {
  const rows = refreshInlineBar().filter((r) => r.status === 'ok');
  if (!rows.length) return false;
  const renames = await executeRenames(rows);
  const doneOldIds = new Set(renames.map((r) => r.oldId));
  for (const id of doneOldIds) inlineEdits.delete(id);
  editingId = null;
  refreshInlineBar();
  renderLibrary({ preserveScroll: true });
  return renames.length > 0;
}
/* Fill pending names from clipboard lines, in target order.
   A pasted full filename loses its matching extension (protected);
   extra lines are ignored, missing lines leave rows untouched. */
export function fillInlineFromText(text, targets) {
  const lines = ComicCore.pasteNames(text);
  const items = (targets || []).filter(
    (i) => ComicCore.isRenamableKind(i.kind));
  let filled = 0;
  for (let i = 0; i < Math.min(lines.length, items.length); i += 1) {
    const item = items[i];
    const ext = ComicCore.splitFileName(
      item.fileName || item.name, item.kind).ext;
    let stem = lines[i];
    if (ext && stem.toLowerCase().endsWith(ext.toLowerCase())) {
      stem = stem.slice(0, -ext.length);
    }
    // Batch: one validation pass for the whole paste, not per line.
    setInlineEdit(item, stem, { refresh: false });
    filled += 1;
  }
  if (filled) refreshInlineBar();
  if (filled) {
    renderLibrary({ preserveScroll: true });
    toast(t('inline.pasted', { n: formatNumber(filled) }));
  }
  return filled;
}

export function startInlineRename(item, cellEl) {
  if (!item || view !== 'library') return false;
  if (!ComicCore.isRenamableKind(item.kind)) {
    toast(t('rename.unrenamable'));
    return false;
  }
  const el = cellEl || ensureLibraryItemVisible(item.id)
    || findLibraryItemEl(item.id);
  if (!el) return false;
  const nameEl = el.querySelector('.name');
  if (!nameEl) return false;
  editingId = item.id;
  const { stem: originalStem, ext } = ComicCore.splitFileName(
    item.fileName || item.name, item.kind);
  const pending = inlineEdits.get(item.id);
  const input = document.createElement('input');
  input.type = 'text';
  input.maxLength = 255;
  input.className = 'inline-rename-input';
  input.value = pending ? pending.stem : originalStem;
  input.setAttribute('aria-label', t('rename.title.single'));
  nameEl.replaceChildren(input);
  if (ext) {
    const extEl = document.createElement('span');
    extEl.className = 'dim';
    extEl.textContent = ext;
    nameEl.appendChild(extEl);
  }
  input.focus();
  if (input.select) input.select();
  let settled = false;
  const validateLive = () => {
    setInlineEdit(item, input.value);
    const status = inlineStatus.get(item.id);
    const bad = status && status !== 'ok' && status !== 'unchanged';
    input.classList.toggle('invalid', !!bad);
    el.classList.toggle('rename-invalid', !!bad);
    el.classList.toggle('rename-changed', inlineEdits.has(item.id));
  };
  const commit = (moveDelta) => {
    if (settled) return;
    settled = true;
    setInlineEdit(item, input.value);
    editingId = null;
    renderLibrary({ preserveScroll: true });
    if (moveDelta) {
      const next = libraryItemAtOffset(item.id, moveDelta);
      if (next) startInlineRename(next);
    }
  };
  input.addEventListener('input', validateLive);
  input.addEventListener('keydown', (e) => {
    e.stopPropagation();
    if (e.key === 'Enter') {
      e.preventDefault();
      commit(libraryColumnCount()); // down one row, Excel-style
    } else if (e.key === 'Tab') {
      e.preventDefault();
      commit(e.shiftKey ? -1 : 1);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      if (settled) return;
      settled = true;
      // Cancel this cell only: restore its pre-edit pending state.
      if (pending) inlineEdits.set(item.id, pending);
      else inlineEdits.delete(item.id);
      editingId = null;
      refreshInlineBar();
      renderLibrary({ preserveScroll: true });
    }
  });
  input.addEventListener('blur', () => commit(0));
  input.addEventListener('click', (e) => e.stopPropagation());
  validateLive();
  return true;
}

/* Paste fill: several rows selected + multi-line clipboard.
   While typing in search/settings inputs, paste stays normal;
   inside the inline editor, multi-line paste fills from the
   selection instead of dumping lines into one cell. */
document.addEventListener('paste', (e) => {
  if (view !== 'library' || renamePromptOpen) return;
  const text = e.clipboardData
    ? e.clipboardData.getData('text') : '';
  const lines = ComicCore.pasteNames(text);
  if (lines.length < 2) return;
  const target = e.target;
  const inInline = target && target.classList
    && target.classList.contains('inline-rename-input');
  const inField = target && (target.tagName === 'INPUT'
    || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT');
  if (inField && !inInline) return;
  const targets = selectedItems();
  if (targets.length < 2) return;
  e.preventDefault();
  editingId = null;
  fillInlineFromText(text, targets);
});

const inlineApplyBtn = $('inlineRenameApplyBtn');
if (inlineApplyBtn) {
  inlineApplyBtn.addEventListener('click', applyInlineRenames);
}
const inlineCancelBtn = $('inlineRenameCancelBtn');
if (inlineCancelBtn) {
  inlineCancelBtn.addEventListener('click', cancelInlineRenames);
}
