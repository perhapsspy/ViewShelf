/* Toolbar/library controls, keyboard + mouse shortcuts. */
// <imports>
import { clearAllBookOverrides, clearBookOverrideGroup, effectiveValue, setBookOverride } from './book-settings.js';
import { clearSelection, closeContextMenu, deleteInProgress, deletePromptOpen, isContextMenuOpen, requestDeleteReaderItem, requestDeleteSelection, selectAllDisplayed, setSelectionIds } from './delete.js';
import { duplicateMap, duplicatesOnlyOn, setDuplicatesOnly } from './library-sort.js';
import { t } from './i18n.js';
import { cancelPendingLibrarySearch, clearMultiSelection, flushPendingLibrarySearch, goStartScreen, libraryBasis, libraryOrder, libraryStateKey, openLibrary, parentOf, renderLibrary, setLibraryBasisOrder, setLibrarySearch, setLibraryThumbSize, toggleFolderMode } from './library.js';
import { isRootPath } from './breadcrumb.js';
import { hideUi, showUi, toggleUi } from './menu.js';
import { passwordPromptOpen } from './password.js';
import { renamePromptOpen, requestRename } from './rename.js';
import { clearPendingPdf, closeArchiveContents, closeInfo, closeReaderContextMenu, closeToc, decideMode, endOfVolume, goToPage, goVolume, isArchiveContentsOpen, isInfoOpen, isReaderContextMenuOpen, isTocOpen, nextPage, openArchiveContents, openReaderBook, prevPage, readerMenuRecentlyClosed, renderReader, resolveAndShow, revealReaderItem, syncPageUi } from './reader.js';
import { animateScrollBy, cancelScrollAnim } from './scroll.js';
import { closeSettings, openSettings } from './settings.js';
import { applyZoom, hideMagnifier, setZoomLevel, showShortcutHints } from './stage.js';
import { $, els, hooks, isFullscreen, library, libraryNavStates, multiSelectedIds, reader, rotation, setPan, setRotation, setZoom, settings, view, zoom } from './state.js';
import { buildThumbs, scrollThumbIntoView } from './thumbs.js';
import { applyImageAdjust, reapplyTrim } from './trim.js';
import { friendlyError, saveSettings, toast } from './util.js';
import { closeCompare, compareKey, isCompareOpen, openCompare, rateCurrentPhoto, rateSelectedPhotos, syncReaderPhotoUi } from './culling.js';
// </imports>

/* ---------- controls ---------- */
/* Click zones 2/5 · 1/5 · 2/5, unified on pointerup: the old
   click-zone divs sat above the stage, so a drag starting in a
   side zone never scrolled. Zones are pointer-events:none, drag
   works everywhere, and a short, still press acts by zone:
   left 2/5 / right 2/5 turn (spread follows reading direction),
   center 1/5 toggles the menu on click and drags the window
   when moved (inactive in fullscreen). Zoomed clicks never
   turn (they pan); drag vs click is the movement distance.
   No click/dblclick zoom anymore: Ctrl+wheel, +/-, magnifier. */
export let sidePress = null;
function clickTurnBlockedTarget(target) {
  return !target || !target.closest || !!target.closest(
    '.floating-bar, #thumbDrawer, #settingsPanel, #readerContextMenu,'
    + ' #archiveContentsOverlay, .edge-zone, .page-placeholder,'
    + ' #readerCullBar, #pluginNotice, #exifOverlay, #readerMark,'
    + ' button, input, select, a');
}
function clickTurnOverlayOpen() {
  const help = $('helpOverlay');
  return !els.settingsPanel.classList.contains('hidden')
    || (help && !help.classList.contains('hidden'))
    || isReaderContextMenuOpen() || isArchiveContentsOpen()
    // The click that just dismissed the context menu is not a turn.
    || readerMenuRecentlyClosed();
}
els.readerView.addEventListener('pointerdown', (e) => {
  sidePress = null;
  if (view !== 'reader' || !reader || reader.mode !== 'book' || zoom > 1) return;
  if (e.button !== 0 || e.ctrlKey || e.metaKey || e.altKey) return;
  if (clickTurnBlockedTarget(e.target) || clickTurnOverlayOpen()) return;
  const ratio = e.clientX / Math.max(window.innerWidth, 1);
  sidePress = {
    x: e.clientX, y: e.clientY, t: performance.now(),
    zone: ratio < 0.4 ? -1 : ratio > 0.6 ? 1 : 0,
    windowDragStarted: false,
  };
});
els.readerView.addEventListener('pointermove', (e) => {
  const press = sidePress;
  if (!press || press.zone !== 0 || press.windowDragStarted) return;
  if (isFullscreen) return;
  if (Math.hypot(e.clientX - press.x, e.clientY - press.y) <= 6) return;
  press.windowDragStarted = true;
  if (window.viewer.startWindowDrag) {
    window.viewer.startWindowDrag().catch(() => {});
  }
});
els.readerView.addEventListener('pointerup', (e) => {
  const press = sidePress;
  sidePress = null;
  if (!press || view !== 'reader' || !reader || reader.mode !== 'book' || zoom > 1) return;
  if (e.button !== 0 || e.ctrlKey || e.metaKey || e.altKey) return;
  if (clickTurnBlockedTarget(e.target) || clickTurnOverlayOpen()) return;
  if (press.windowDragStarted) return;
  if (Math.hypot(e.clientX - press.x, e.clientY - press.y) > 6) return; // was a drag
  if (performance.now() - press.t > 600) return; // long press, not a click
  if (press.zone === 0) { toggleUi(); return; }
  hideUi();
  const side = press.zone;
  const turn = ComicCore.turnDeltaForSide(side, {
    spread: settings.spread, direction: settings.direction,
  }) > 0 ? nextPage : prevPage;
  turn();
});
els.readerView.addEventListener('pointercancel', () => { sidePress = null; });

$('prevPageBtn').addEventListener('click', prevPage);
$('nextPageBtn').addEventListener('click', nextPage);
els.prevVolumeBtn.addEventListener('click', () => goVolume(-1));
els.nextVolumeBtn.addEventListener('click', () => goVolume(1));
export let sliderTimer = null;
els.pageSlider.addEventListener('input', () => {
  const target = Number(els.pageSlider.value);
  if (!reader) return;
  reader.page = target;
  syncPageUi();
  syncReaderPhotoUi();
  clearTimeout(sliderTimer);
  const mine = reader;
  sliderTimer = setTimeout(() => { if (reader === mine) goToPage(target); }, 140);
});
els.pageSlider.addEventListener('change', () => els.pageSlider.blur());
$('backBtn').addEventListener('click', () => {
  clearPendingPdf(); // back to the list drops the PDF wait
  if (library.virtualArchive && reader
      && reader.item.kind === 'archive-chapter') {
    // Back to the chapter list, restoring its scroll/selection; the
    // selection follows the chapter actually being read ([ ] moves).
    const state = libraryNavStates.get(libraryStateKey())
      || { scrollTop: 0, search: els.search.value };
    state.selectedId = reader.item.id;
    state.focusId = reader.item.id;
    renderLibrary({ restoreState: state, finalRestore: true });
  } else if (reader && reader.parentPath) {
    if (!library.virtualArchive && library.path === reader.parentPath
        && library.items.length) {
      // Parent list is still in memory: no rescan, just restore.
      const state = libraryNavStates.get(libraryStateKey())
        || { scrollTop: 0, search: els.search.value };
      state.selectedId = reader.item.id;
      state.focusId = reader.item.id;
      renderLibrary({ restoreState: state, finalRestore: true });
    } else {
      openLibrary(reader.parentPath,
        { restore: true, selectedId: reader.item.id });
    }
  } else renderLibrary({ resetScroll: true });
});
els.modeBtn.addEventListener('click', () => {
  reader.mode = reader.mode === 'webtoon' ? 'book' : 'webtoon';
  // Manual switch = per-book override (global default untouched).
  setBookOverride({ mode: reader.mode });
  renderReader();
});
els.spreadBtn.addEventListener('click', () => saveSettings({ spread: !settings.spread }).then(renderReader));
els.directionBtn.addEventListener('click', () => saveSettings({ direction: settings.direction === 'rtl' ? 'ltr' : 'rtl' }).then(renderReader));
els.fitBtn.addEventListener('click', cycleFit);
export function cycleFit() {
  const order = ['screen', 'width', 'height', 'original'];
  const next = order[(order.indexOf(settings.fit) + 1) % order.length];
  saveSettings({ fit: next }).then(renderReader);
}
$('thumbBtn').addEventListener('click', toggleThumbs);
export function toggleThumbs() {
  if (reader && !reader.thumbsBuilt) {
    buildThumbs(); // built on first open only; huge books stay light
    reader.thumbsBuilt = true;
  }
  els.thumbDrawer.classList.toggle('hidden');
  if (!els.thumbDrawer.classList.contains('hidden')) {
    syncPageUi();
    if (reader) scrollThumbIntoView(reader.page);
  }
  showUi();
}
$('fullscreenBtn').addEventListener('click', () => window.viewer.toggleFullscreen());
const libFullscreenBtn = $('libFullscreenBtn');
if (libFullscreenBtn) {
  libFullscreenBtn.addEventListener('click',
    () => window.viewer.toggleFullscreen());
}
$('magnifierBtn').addEventListener('click', () => {
  const turningOn = !settings.magnifier;
  if (!turningOn) hideMagnifier();
  saveSettings({ magnifier: turningOn });
  // Lens needs original resolution: upgrade visible pages now
  // (saveSettings applies locally before its first await).
  if (turningOn && hooks.upgradeVisiblePages) hooks.upgradeVisiblePages();
});

/* Overflow menus (v2.3.0): infrequent toggles fold into ⋯ menus
   so the top bars keep only core actions. One menu at a time;
   outside click or picking an item closes it. */
const barMenus = [];
function setupBarMenu(btnId, menuId) {
  const btn = $(btnId);
  const menu = $(menuId);
  if (!btn || !menu) return;
  const entry = { btn, menu, open: false };
  barMenus.push(entry);
  btn.addEventListener('click', (e) => {
    e.stopPropagation();
    const opening = !entry.open;
    for (const other of barMenus) {
      other.open = false;
      other.menu.classList.add('hidden');
      other.btn.setAttribute('aria-expanded', 'false');
    }
    if (opening) {
      entry.open = true;
      menu.classList.remove('hidden');
      btn.setAttribute('aria-expanded', 'true');
    }
  });
  menu.addEventListener('click', (e) => {
    if (e.target.closest && e.target.closest(
      'select, input, label, .book-setting-row, [data-reset-group], #bookSettingsResetAll')) return;
    entry.open = false;
    menu.classList.add('hidden');
    btn.setAttribute('aria-expanded', 'false');
  });
}
export function closeBarMenus() {
  let closed = false;
  for (const entry of barMenus) {
    if (entry.open) {
      entry.open = false;
      entry.menu.classList.add('hidden');
      entry.btn.setAttribute('aria-expanded', 'false');
      closed = true;
    }
  }
  return closed;
}
export function anyBarMenuOpen() {
  return barMenus.some((entry) => entry.open);
}
setupBarMenu('libOpenFolderBtn', 'libOpenMenu');
setupBarMenu('basisSortBtn', 'basisSortMenu');
setupBarMenu('libMoreBtn', 'libMoreMenu');
setupBarMenu('readerMoreBtn', 'readerMoreMenu');
const readerRevealBtn = $('readerRevealBtn');
if (readerRevealBtn) readerRevealBtn.addEventListener('click', revealReaderItem);
const readerDeleteBtn = $('readerDeleteBtn');
if (readerDeleteBtn) readerDeleteBtn.addEventListener('click', (e) => requestDeleteReaderItem(!!e.shiftKey));
const archiveContentsBtn = $('archiveContentsBtn');
if (archiveContentsBtn) {
  archiveContentsBtn.addEventListener('click', () => openArchiveContents());
}
document.addEventListener('click', (e) => {
  for (const entry of barMenus) {
    if (entry.open
        && !(entry.menu.contains && entry.menu.contains(e.target))
        && e.target !== entry.btn) {
      entry.open = false;
      entry.menu.classList.add('hidden');
      entry.btn.setAttribute('aria-expanded', 'false');
    }
  }
}, true);

const bookEncodingSelect = $('bookEncodingSelect');
if (bookEncodingSelect) {
  bookEncodingSelect.addEventListener('change', async (e) => {
    const enc = e.target.value;
    if (!reader || !reader.item || !reader.item.path) return;
    const previous = effectiveValue('encoding') || 'auto';
    try {
      // Backend first: a failed apply must not leave a stored
      // override that re-fails on every open.
      await window.viewer.setFilenameEncoding(enc);
      setBookOverride({ encoding: enc });
    } catch (err) {
      e.target.value = previous;
      toast(t('toast.encodingFailed'));
      return;
    }
    toast(t('toast.encodingApplied'));
    const { item, siblings, index, parentPath, page } = reader;
    openReaderBook(item, siblings, index, parentPath, page);
  });
}

/* Per-book override controls in the reader overflow menu (v2.4.0).
   Every control edits only this book's row; the settings panel
   keeps editing the global defaults. */
function bindBookCheckbox(id, key, after) {
  const el = $(id);
  if (!el) return;
  el.addEventListener('change', () => {
    setBookOverride({ [key]: el.checked });
    if (after) after();
  });
}
function bindBookRange(id, key, valId, after) {
  const el = $(id);
  if (!el) return;
  el.addEventListener('input', () => {
    $(valId).textContent = el.value;
    setBookOverride({ [key]: Number(el.value) });
    if (after) after();
  });
}
bindBookCheckbox('bookCoverAlone', 'coverAlone', renderReader);
bindBookCheckbox('bookSpreadOffset', 'spreadOffset', renderReader);
bindBookCheckbox('bookTrimMargins', 'trimMargins', reapplyTrim);
let bookTrimTimer = null;
bindBookRange('bookTrimStrength', 'trimStrength', 'bookTrimStrengthVal', () => {
  if (!effectiveValue('trimMargins')) return;
  clearTimeout(bookTrimTimer);
  bookTrimTimer = setTimeout(reapplyTrim, 300);
});
bindBookRange('bookBrightness', 'brightness', 'bookBrightnessVal', applyImageAdjust);
bindBookRange('bookContrast', 'contrast', 'bookContrastVal', applyImageAdjust);
bindBookRange('bookGamma', 'gamma', 'bookGammaVal', applyImageAdjust);
bindBookCheckbox('bookGrayscale', 'grayscale', applyImageAdjust);
bindBookRange('bookTextFontSize', 'textFontSize', 'bookTextFontSizeVal', renderReader);
bindBookRange('bookTextLineHeight', 'textLineHeight', 'bookTextLineHeightVal', renderReader);
bindBookRange('bookTextMargin', 'textMargin', 'bookTextMarginVal', renderReader);
const bookTextThemeEl = $('bookTextTheme');
if (bookTextThemeEl) {
  bookTextThemeEl.addEventListener('change', () => {
    setBookOverride({ textTheme: bookTextThemeEl.value });
    renderReader();
  });
}
bindBookCheckbox('bookInvert', 'invert', applyImageAdjust);

/* Reset one override group (or all) back to the global defaults,
   then re-apply whatever that group affects. Encoding changes
   need the book re-listed, mode re-decides from global/auto. */
async function applyOverrideReset(groups) {
  if (!reader) return;
  if (groups.encoding) {
    await window.viewer.setFilenameEncoding('auto').catch(() => {});
    const { item, siblings, index, parentPath, page } = reader;
    openReaderBook(item, siblings, index, parentPath, page);
    return;
  }
  if (groups.mode) reader.mode = await decideMode();
  applyImageAdjust();
  renderReader();
  reapplyTrim();
}
for (const btn of document.querySelectorAll('[data-reset-group]')) {
  btn.addEventListener('click', async () => {
    const group = btn.dataset.resetGroup;
    if (clearBookOverrideGroup(group)) {
      await applyOverrideReset({ [group]: true });
      toast(t('toast.bookSettingReset'));
    }
  });
}
const bookResetAllBtn = $('bookSettingsResetAll');
if (bookResetAllBtn) {
  bookResetAllBtn.addEventListener('click', async () => {
    const was = clearAllBookOverrides();
    if (Object.values(was).some(Boolean)) {
      await applyOverrideReset(was);
      toast(t('toast.bookSettingsResetAll'));
    }
  });
}
/* The bar keeps one 열기 button, but it opens a small menu:
   the folder picker hides files by design (native dialogs pick
   folders OR files, never both), which read as "images cannot
   be opened" when the button went straight to the folder
   dialog. The menu names both paths before any dialog opens. */
$('libOpenFolderItem').addEventListener('click', pickFolder);
$('libOpenFileItem').addEventListener('click', pickFile);
const libHomeBtn = $('libHomeBtn');
if (libHomeBtn) libHomeBtn.addEventListener('click', () => goStartScreen());
for (const id of ['libFolderModeBtn', 'readerFolderModeBtn']) {
  const btn = $(id);
  if (btn) btn.addEventListener('click', () => toggleFolderMode());
}
/* Dialog titles say what the picker can and cannot show: the
   folder picker lists folders only, so its title states that
   the images/files inside appear after the folder is opened. */
async function pickFile() {
  const file = await window.viewer.openDialog('file', t('dialog.openFileTitle'));
  if (file) resolveAndShow(file);
}
export async function pickFolder() {
  const dir = await window.viewer.openDialog('folder', t('dialog.openFolderTitle'));
  if (dir) openLibrary(dir);
}
$('libUpBtn').addEventListener('click', () => {
  const parent = parentOf(library.path);
  if (parent) openLibrary(parent, { restore: true });
  else if (isRootPath(library.path)) goStartScreen();
});
$('emptyClearSearchBtn').addEventListener('click', () => {
  setLibrarySearch('');
  els.search.focus();
});
/* Typing is debounced in setLibrarySearch; IME composition is
   not a query yet — intermediate jamo must not filter the list,
   and a pending pass from the previous syllable must not fire
   mid-composition. compositionend commits: schedule from the
   final value (the input event some browsers fire right after
   just reschedules the same value). */
let searchComposing = false;
els.search.addEventListener('compositionstart', () => {
  searchComposing = true;
  cancelPendingLibrarySearch();
});
els.search.addEventListener('compositionend', () => {
  searchComposing = false;
  setLibrarySearch(els.search.value, { typing: true });
});
els.search.addEventListener('input', (e) => {
  if (searchComposing || e.isComposing) return;
  setLibrarySearch(els.search.value, { typing: true });
});
els.search.addEventListener('keydown', (e) => {
  // Enter applies a pending typed query at once.
  if (e.key === 'Enter' && !e.isComposing) flushPendingLibrarySearch();
});
els.sort.addEventListener('change', () => {
  setLibraryBasisOrder(libraryBasis(), els.sort.value);
});
for (const seg of document.querySelectorAll('#basisSegment .segment')) {
  seg.addEventListener('click', () => {
    if (seg.dataset.basis !== libraryBasis()) {
      setLibraryBasisOrder(seg.dataset.basis, libraryOrder());
    }
  });
}
els.metaToggleBtn.addEventListener('click', () => {
  saveSettings({ libraryMetaInfo: !settings.libraryMetaInfo })
    .then(() => renderLibrary({ preserveScroll: true }));
});
/* Duplicates (v2.7.0): filter to grouped items, or select every
   copy except the first of each group so Delete can clean up. */
$('duplicatesOnlyBtn').addEventListener('click', () => {
  // setDuplicatesOnly syncs aria-pressed itself (single source).
  setDuplicatesOnly(!duplicatesOnlyOn());
  renderLibrary({ resetScroll: true });
});
$('duplicatesSelectBtn').addEventListener('click', () => {
  const ids = [...duplicateMap().entries()]
    .filter(([id, info]) => id !== info.keepId)
    .map(([id]) => id);
  if (!ids.length) { toast(t('dup.none')); return; }
  setSelectionIds(ids);
  toast(t('dup.selected', { n: ids.length }));
});
$('viewToggleBtn').addEventListener('click', () => {
  saveSettings({ libraryView: settings.libraryView === 'list' ? 'grid' : 'list' })
    .then(() => renderLibrary({ preserveScroll: true }));
});

$('setLibraryThumbSize').addEventListener('input', (e) => {
  setLibraryThumbSize(Number(e.target.value));
});

/* ---------- keyboard ---------- */
/* 반디뷰-style number-key view presets. 3/4 stay unassigned. */
export async function applyViewPreset(preset, label) {
  if (!reader) return;
  const partial = {};
  for (const key of ['spread', 'direction', 'fit']) {
    if (preset[key] !== undefined && settings[key] !== preset[key]) partial[key] = preset[key];
  }
  if (Object.keys(partial).length) await saveSettings(partial);
  if (preset.mode) reader.mode = preset.mode;
  if (preset.resetZoom) { setZoom(1); setPan({ x: 0, y: 0 }); setRotation(0); }
  renderReader();
  if (label) toast(label);
}
/* Staged Escape (priority table in core.escapeAction): popups and
   settings close first, search clears next, then reader -> list ->
   parent folder; chapter list -> parent book list -> folder parent.
   Top level: nothing (never exits). */
function handleEscape() {
  const action = ComicCore.escapeAction({
    deletePromptOpen: deletePromptOpen || renamePromptOpen,
    passwordPromptOpen,
    contextMenuOpen: isContextMenuOpen(),
    loadingOpen: !els.loading.classList.contains('hidden'),
    helpOpen: !$('helpOverlay').classList.contains('hidden'),
    settingsOpen: !els.settingsPanel.classList.contains('hidden'),
    thumbDrawerOpen: !els.thumbDrawer.classList.contains('hidden'),
    isFullscreen,
    view,
    searchValue: els.search.value,
    multiSelection: multiSelectedIds.size > 0,
    virtualArchive: !!library.virtualArchive,
    hasParent: !!parentOf(library.path),
    atRoot: isRootPath(library.path),
  });
  switch (action) {
    case 'close-delete': return; // delete.js capture handler owns it
    case 'close-password': $('passwordCancelBtn').click(); return;
    case 'close-context-menu': closeContextMenu(); return;
    case 'cancel-loading': $('loadingCancelBtn').click(); return;
    case 'close-help': $('helpOverlay').classList.add('hidden'); return;
    case 'close-settings': closeSettings(); return;
    case 'close-thumbs': els.thumbDrawer.classList.add('hidden'); return;
    case 'exit-fullscreen': window.viewer.toggleFullscreen(); return;
    case 'back-to-list': $('backBtn').click(); return;
    case 'clear-search':
      setLibrarySearch('');
      return;
    case 'clear-selection': clearSelection(); return;
    case 'up-chapter':
      if (library.virtualParentPath) {
        openLibrary(library.virtualParentPath, { restore: true });
      } else goStartScreen();
      return;
    case 'up-start':
      goStartScreen();
      return;
    case 'up-folder': {
      const parent = parentOf(library.path);
      if (parent) openLibrary(parent, { restore: true });
      return;
    }
    default: return; // top level: nothing
  }
}
document.addEventListener('keydown', (e) => {
  // IME composition owns its keys: Esc cancels the composition,
  // it must not also clear the search / navigate (229 = IME key).
  if (e.isComposing || e.keyCode === 229) return;
  if (deleteInProgress) return; // delete.js owns keys
  // Alt alone: shortcut hints while held, and preventDefault so it
  // cannot steal focus to a menu bar. AltGraph (right-Alt layouts)
  // keeps its character-entry role. Alt+Enter below still works.
  if (e.key === 'Alt'
      && !(e.getModifierState && e.getModifierState('AltGraph'))) {
    e.preventDefault();
    showShortcutHints();
    return;
  }
  if (isCompareOpen()) {
    e.preventDefault();
    if (e.key === 'Escape') closeCompare();
    else compareKey(e.key);
    return;
  }
  if (e.key === 'Escape' && isArchiveContentsOpen()) {
    e.preventDefault();
    closeArchiveContents();
    return;
  }
  if (e.key === 'Escape' && isInfoOpen()) {
    e.preventDefault();
    closeInfo();
    return;
  }
  if (e.key === 'Escape' && isTocOpen()) {
    e.preventDefault();
    closeToc();
    return;
  }
  if (e.key === 'Escape' && isReaderContextMenuOpen()) {
    e.preventDefault();
    closeReaderContextMenu();
    return;
  }
  if (e.key === 'Escape' && anyBarMenuOpen()) {
    e.preventDefault();
    closeBarMenus();
    return;
  }
  // Archive contents is modal: only Esc/Alt (above) act while open,
  // so page keys cannot turn the book behind it.
  if (isArchiveContentsOpen() || isInfoOpen()) return;
  if (e.key === 'Escape') {
    // Text inputs keep Esc-to-blur, except the library search
    // (staged: clear, then up) and popup/settings closing.
    const active = document.activeElement;
    const tag = active && active.tagName;
    const inField = tag === 'INPUT' || tag === 'SELECT' || tag === 'TEXTAREA';
    if (inField && active !== els.search && !isFullscreen
        && els.settingsPanel.classList.contains('hidden')
        && $('helpOverlay').classList.contains('hidden')
        && !passwordPromptOpen && !deletePromptOpen) {
      active.blur();
      return;
    }
    e.preventDefault();
    handleEscape();
    return;
  }
  if (deletePromptOpen || passwordPromptOpen || renamePromptOpen) return;
  // Fullscreen toggle works even with focus in a field (search box,
  // page slider): it is the way OUT of fullscreen, so nothing may
  // swallow it.
  if (e.key === 'F11' || (e.altKey && e.key === 'Enter')) {
    e.preventDefault();
    return window.viewer.toggleFullscreen();
  }
  // Ctrl+, toggles settings even from inside the settings search
  // field (the field check below would otherwise swallow the
  // close half of the toggle).
  if ((e.ctrlKey || e.metaKey) && e.key === ',') {
    e.preventDefault();
    if (els.settingsPanel.classList.contains('hidden')) openSettings();
    else closeSettings();
    return;
  }
  /* Settings/help open: behind-the-panel shortcuts are dead
     (v2.8.5). Esc, F11/Alt+Enter and Ctrl+, above still work;
     ?/h closes help. Everything else (F, Delete, page/volume
     keys, library keys, Ctrl+O/F/A) must not fire behind. */
  const settingsOpen = !els.settingsPanel.classList.contains('hidden');
  const helpOpen = !$('helpOverlay').classList.contains('hidden');
  if (settingsOpen || helpOpen) {
    if (helpOpen && !settingsOpen
        && (e.key === '?' || e.key.toLowerCase() === 'h')
        && !(e.ctrlKey || e.metaKey || e.altKey)) {
      $('helpOverlay').classList.add('hidden');
    }
    return;
  }
  const tag = document.activeElement && document.activeElement.tagName;
  if (tag === 'INPUT' || tag === 'SELECT' || tag === 'TEXTAREA') return;
  // Conventional shortcuts (Honeyview/Bandiview habits): Ctrl+F finds
  // in the library, F11 / Alt+Enter fullscreen, Ctrl+PgDn/PgUp jump
  // ten pages. These run before the modifier guard below.
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f' && view === 'library') {
    e.preventDefault();
    els.search.focus();
    els.search.select();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'o') {
    e.preventDefault();
    if (e.shiftKey) pickFolder();
    else pickFile();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a' && view === 'library'
      && els.settingsPanel.classList.contains('hidden')) {
    e.preventDefault();
    selectAllDisplayed();
    return;
  }
  if (e.ctrlKey && view === 'reader' && reader
      && (e.key === 'PageDown' || e.key === 'PageUp')) {
    e.preventDefault();
    hideUi();
    goToPage(reader.page + (e.key === 'PageDown' ? 10 : -10));
    return;
  }
  // Character shortcuts must never fire with Ctrl/Meta/Alt held
  // (Ctrl+F is find, not fullscreen). Shift stays allowed (Shift+R, ?).
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.key === 'Tab' && view === 'reader') {
    // Tab from the stage shows the bars and focuses the first
    // control (v2.8.5); once focus is on a control, Tab is
    // standard focus navigation. Hidden bars are inert, so
    // focus can never land in an invisible bar.
    const ae = document.activeElement;
    const inControl = ae && ae !== document.body && ae.closest
      && ae.closest('#readerTopBar, #readerBottomBar, #thumbDrawer, .bar-menu, #readerCullBar, #pluginNotice');
    if (!inControl) {
      e.preventDefault();
      showUi();
      const first = document.querySelector(
        '#readerTopBar button:not([disabled]):not(.hidden)');
      if (first) first.focus();
      return;
    }
    showUi();
    return;
  }
  if (e.key === '?' || e.key.toLowerCase() === 'h') {
    return $('helpOverlay').classList.toggle('hidden');
  }
  if (e.key === 'Backspace' && view === 'reader') { e.preventDefault(); hideUi(); return prevPage(); }
  if (e.key === 'F2' && view === 'library'
      && els.settingsPanel.classList.contains('hidden')
      && $('helpOverlay').classList.contains('hidden')) {
    e.preventDefault();
    return requestRename();
  }
  if (e.key === 'Delete'
      && els.settingsPanel.classList.contains('hidden')
      && $('helpOverlay').classList.contains('hidden')) {
    e.preventDefault();
    if (view === 'reader') return requestDeleteReaderItem(!!e.shiftKey);
    if (view === 'library') return requestDeleteSelection(!!e.shiftKey);
    return undefined;
  }
  if (e.key.toLowerCase() === 'f') return window.viewer.toggleFullscreen();
  if (view === 'library') {
    const k = e.key.toLowerCase();
    if (k === 'b') { $('basisSortBtn').click(); return; }
    if (k === '.') { $('libMoreBtn').click(); return; }
    if (k === 's') { $('selectionModeBtn').click(); return; }
    if (k === 'i') { els.metaToggleBtn.click(); return; }
    if (k === 'v') { $('viewToggleBtn').click(); return; }
    if (k === 'u') { $('duplicatesOnlyBtn').click(); return; }
    if (/^[0-5]$/.test(k)) { rateSelectedPhotos({ rating: Number(k) }); return; }
    if (k === 'p') { rateSelectedPhotos({ flag: 'pick' }); return; }
    if (k === 'x') { rateSelectedPhotos({ flag: 'reject' }); return; }
    if (k === 'c') {
      const photos = library.items.filter(
        (i) => multiSelectedIds.has(i.id) && i.kind === 'photo');
      openCompare(photos);
      return;
    }
    return;
  }
  if (view !== 'reader') return;
  if (e.key === '.') { $('readerMoreBtn').click(); return; }
  if (e.key.toLowerCase() === 'c' && reader && reader.textBook) {
    $('tocBtn').click(); return;
  }
  if (e.key.toLowerCase() === 'c' && reader && reader.photoBook) {
    const items = reader.pages.slice(reader.page, reader.page + 4)
      .filter((pg) => pg.source)
      .map((pg) => ({
        kind: 'photo', path: pg.source,
        name: pg.name, fileName: pg.name,
      }));
    if (items.length >= 2) openCompare(items);
    else toast(t('cull.compareNeed'));
    return;
  }
  if (reader && reader.photoBook && /^[0-5]$/.test(e.key)) {
    rateCurrentPhoto({ rating: Number(e.key) });
    return;
  }
  if (reader && reader.photoBook && e.key.toLowerCase() === 'p') {
    rateCurrentPhoto({ flag: 'pick' });
    return;
  }
  if (reader && reader.photoBook && e.key.toLowerCase() === 'x') {
    rateCurrentPhoto({ flag: 'reject' });
    return;
  }
  if (e.key.toLowerCase() === 'e') {
    if (e.shiftKey) $('readerRevealBtn').click();
    else $('archiveContentsBtn').click();
    return;
  }
  // Tall pages (webtoon, or book fit-width/original): vertical keys scroll
  // the viewport instead of skipping a whole image; Space at the very
  // bottom/top moves to the next/previous volume.
  const scroller = reader.mode === 'webtoon' ? els.webtoonStage
    : reader.mode === 'text' ? els.textStage
    : (settings.fit === 'width' || settings.fit === 'original') ? els.bookStage : null;
  if (scroller && ['ArrowDown', 'ArrowUp', 'PageDown', 'PageUp', ' '].includes(e.key)) {
    e.preventDefault();
    hideUi();
    const down = e.key === 'ArrowDown' || e.key === 'PageDown' || (e.key === ' ' && !e.shiftKey);
    const fraction = e.key.startsWith('Arrow')
      ? (settings.keyboardScrollPct ?? 45) / 100 : 0.92;
    const atBottom = scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 2;
    const atTop = scroller.scrollTop <= 2;
    if (!e.key.startsWith('Arrow') && down && atBottom) {
      return reader.mode === 'text' ? nextPage() : endOfVolume(1);
    }
    if (!e.key.startsWith('Arrow') && !down && atTop) {
      return reader.mode === 'text' ? prevPage() : endOfVolume(-1);
    }
    animateScrollBy(scroller, (down ? 1 : -1) * scroller.clientHeight * fraction);
    return;
  }
  // Hidden mode controls stay dead in PDF/photo/text books:
  // 5 (webtoon preset; photo rating 5 already handled above),
  // M (mode), D (spread), R (direction; Shift+R rotate stays).
  const modeKeysHidden = reader
    && (reader.pdfBook || reader.photoBook || reader.textBook);
  if (modeKeysHidden && e.key === '5') return;
  if (/^[0-9]$/.test(e.key) && !e.ctrlKey && !e.metaKey && !e.altKey) {
    const presets = {
      5: [{ mode: 'webtoon' }, t('preset.webtoon')],
      6: [{ mode: 'book', spread: true, direction: 'rtl' }, t('preset.spreadRtl')],
      7: [{ mode: 'book', spread: true, direction: 'ltr' }, t('preset.spreadLtr')],
      8: [{ mode: 'book', fit: 'width' }, t('fit.width')],
      9: [{ mode: 'book', fit: 'screen' }, t('fit.screen')],
      1: [{ mode: 'book', fit: 'screen' }, t('fit.screen')],
      0: [{ mode: 'book', fit: 'original', resetZoom: true }, t('fit.original')],
      2: [{ mode: 'book', spread: !settings.spread },
        t(settings.spread ? 'preset.single' : 'preset.spread')],
    };
    const preset = presets[e.key];
    if (preset) { applyViewPreset(preset[0], preset[1]); return; }
  }
  switch (e.key) {
    case 'ArrowRight': case 'ArrowLeft': {
      hideUi();
      // Single page (and scroll mode): arrow direction as-is.
      // Two-page spread: reading direction applies (rtl flips).
      const side = e.key === 'ArrowRight' ? 1 : -1;
      const delta = ComicCore.turnDeltaForSide(side, {
        spread: reader.mode === 'book' && settings.spread,
        direction: settings.direction,
      });
      if (delta > 0) nextPage(); else prevPage();
      break;
    }
    case 'ArrowDown': case 'PageDown': case ' ': e.preventDefault(); hideUi(); nextPage(); break;
    case 'ArrowUp': case 'PageUp': e.preventDefault(); hideUi(); prevPage(); break;
    case 'Home': hideUi(); cancelScrollAnim(); goToPage(0, { instant: true }); break;
    case 'End': hideUi(); cancelScrollAnim(); goToPage(reader.pages.length - 1, { instant: true }); break;
    case '[': hideUi(); goVolume(-1); break;
    case ']': hideUi(); goVolume(1); break;
    case '+': case '=':
      setZoomLevel(zoom + 0.25); break;
    case '-': case '_':
      setZoomLevel(zoom - 0.25); break;
    default:
      switch (e.key.toLowerCase()) {
        case 'm': if (!modeKeysHidden) els.modeBtn.click(); break;
        case 'd': if (!modeKeysHidden) els.spreadBtn.click(); break;
        case 'r':
          if (e.shiftKey) { setRotation((rotation + 90) % 360); applyZoom(); }
          else if (!modeKeysHidden) els.directionBtn.click();
          break;
        case 'a': cycleFit(); break;
        case 't': toggleThumbs(); break;
        case 'g':
          if (!e.ctrlKey && !e.metaKey) $('magnifierBtn').click();
          break;
        case 'o':
          if (!e.ctrlKey && !e.metaKey) {
            // Cover offset is book structure: per-book override.
            setBookOverride({ spreadOffset: !effectiveValue('spreadOffset') });
            renderReader();
            toast(t(effectiveValue('spreadOffset')
              ? 'reader.coverOffsetOn' : 'reader.coverOffsetOff'));
          }
          break;
        default: break;
      }
  }
});

/* ---------- mouse side buttons / help / page input ---------- */
document.addEventListener('mouseup', (e) => {
  if (view !== 'reader') return;
  if (e.button === 3) { e.preventDefault(); hideUi(); e.shiftKey ? goVolume(-1) : prevPage(); }
  else if (e.button === 4) { e.preventDefault(); hideUi(); e.shiftKey ? goVolume(1) : nextPage(); }
});
document.addEventListener('auxclick', (e) => {
  if (e.button === 3 || e.button === 4) e.preventDefault();
});
$('helpCloseBtn').addEventListener('click', () => $('helpOverlay').classList.add('hidden'));
$('helpOverlay').addEventListener('click', (e) => {
  if (e.target === $('helpOverlay')) $('helpOverlay').classList.add('hidden');
});
$('pageInput').addEventListener('keydown', (e) => {
  if (e.key === 'Enter') {
    const n = Number(e.target.value);
    if (reader && Number.isFinite(n) && n >= 1) goToPage(Math.min(n, reader.pages.length) - 1);
    e.target.value = '';
    e.target.blur();
  }
  e.stopPropagation();
});

 /* ---------- drag & drop ---------- */
let dragDepth = 0;
document.addEventListener('dragenter', (e) => {
  e.preventDefault();
  dragDepth += 1;
  $('dropOverlay').classList.remove('hidden');
});
document.addEventListener('dragleave', () => {
  dragDepth = Math.max(0, dragDepth - 1);
  if (!dragDepth) $('dropOverlay').classList.add('hidden');
});
document.addEventListener('dragover', (e) => e.preventDefault());
document.addEventListener('drop', (e) => {
  e.preventDefault();
  dragDepth = 0;
  $('dropOverlay').classList.add('hidden');
  const file = e.dataTransfer.files && e.dataTransfer.files[0];
  if (!file) return;
  const target = window.viewer.getPathForFile(file);
  if (target) resolveAndShow(target);
});
/* Native drag & drop (v2.7.0): real paths from Explorer. The
   overlay follows enter/over/leave; one item opens directly,
   several from one folder open that folder's list, several
   from different folders open the first. */
if (window.viewer.onDragDrop) {
  window.viewer.onDragDrop((type, paths) => {
    const overlay = $('dropOverlay');
    if (type === 'enter' || type === 'over') {
      overlay.classList.remove('hidden');
      return;
    }
    overlay.classList.add('hidden');
    if (type !== 'drop' || !paths.length) return;
    dragDepth = 0;
    if (paths.length === 1) {
      resolveAndShow(paths[0]);
      return;
    }
    const parents = paths.map((p) => parentOf(p));
    if (parents[0] && parents.every((p) => p === parents[0])) {
      toast(t('drop.multiple', { n: paths.length }));
      openLibrary(parents[0], { restore: true });
    } else {
      toast(t('drop.firstOnly', { n: paths.length }));
      resolveAndShow(paths[0]);
    }
  });
}
