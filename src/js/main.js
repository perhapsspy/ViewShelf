/* Entry point: wire cross-module hooks, register side-effect modules
   (controls/settings/stage listeners), and run init. Loaded as
   type=module after the classic core.js + bridge.js scripts, so
   window.ComicCore and window.viewer already exist. */
// <imports>
import { multiSelectClick, openItemContextMenu, requestDelete, selectionChanged, setSelectionIds, showConfirmPrompt, toggleSelectItem, updateSelectionBar } from './delete.js';
import { applyI18n, setLanguage } from './i18n.js';
import { loadResumeSlot, openLibrary, renderLibrary } from './library.js';
import { clearPendingPdf, nextPage, openReaderBook, renderBook, renderReader, resolveAndShow, retryPendingPdf, upgradeVisiblePages } from './reader.js';
import { initCullSelectionButtons, initPluginProgress, initConvertProgress, initUpdateUi, refreshMarkBadges, seedMarksFromItems, syncFilterChips, syncNoticeLifecycle } from './culling.js';
import { applySettingsToUi, scheduleSettingsInit } from './settings.js';
import { renderShortcutTables } from './shortcuts.js';
import { $, hooks, library, normalizeSettings, reader, setIsFullscreen, setSettings, settings, view } from './state.js';
import { logEvent } from './util.js';
import { syncWebtoonImgHeight } from './webtoon.js';
// </imports>
import './menu.js';
import './scroll.js';
import './covers.js';
import './stage.js';
import './thumbs.js';
import './webtoon.js';
import './controls.js';
import './settings.js';
import './lut.js';
import { inlineRenameState, openRename, startInlineRename } from './rename.js';

hooks.openReaderBook = openReaderBook;
hooks.confirmPrompt = showConfirmPrompt;
hooks.openLibrary = openLibrary;
hooks.coverResync = () => renderLibrary({ preserveScroll: true });
hooks.pageFailure = () => {
  if (view === 'reader' && reader && reader.mode === 'book') renderBook();
};
hooks.upgradeVisiblePages = upgradeVisiblePages;
hooks.trimApplied = syncWebtoonImgHeight;
hooks.applySettingsToUi = applySettingsToUi;
hooks.multiSelectClick = multiSelectClick;
hooks.itemContextMenu = openItemContextMenu;
hooks.selectionChanged = selectionChanged;
hooks.openRename = openRename;
hooks.onLibraryRendered = () => {
  syncNoticeLifecycle();
  seedMarksFromItems(library.items);
  updateSelectionBar();
  syncFilterChips();
  refreshMarkBadges();
};
hooks.rerenderLibrary = () => renderLibrary({ preserveScroll: true });
hooks.requestDelete = requestDelete;
hooks.nextPage = nextPage;
hooks.rerenderReader = renderReader;
hooks.retryPdfOpen = retryPendingPdf;
hooks.clearPendingPdf = clearPendingPdf;
initCullSelectionButtons();
initPluginProgress();
initUpdateUi();
initConvertProgress();
hooks.resolveTarget = resolveAndShow;
hooks.toggleSelectItem = toggleSelectItem;
hooks.setSelectionIds = setSelectionIds;
hooks.inlineRenameState = inlineRenameState;
hooks.startInlineRename = startInlineRename;

/* First screen before any IPC resolves: empty library with defaults,
   in the system language. Init re-renders with real settings (or
   opens the target) right after, so this only removes the blank
   startup frame. */
setLanguage(settings.language);
applyI18n();
renderShortcutTables();
renderLibrary({ resetScroll: true });

let appReady = false;
let queuedTarget = null;
window.viewer.onOpenTarget((target) => {
  // Before init finishes, queue instead of racing it (init would
  // otherwise overwrite the opened book with the library view).
  if (!appReady) { queuedTarget = target; return; }
  window.viewer.takePendingTarget().catch(() => {});
  resolveAndShow(target);
});

/* ---------- init ---------- */
(async () => {
  let initial = { settings: {}, initialTarget: null };
  try {
    initial = await window.viewer.getInitialState();
  } catch (err) {
    logEvent('init_failed', err);
  }
  try {
    setSettings(initial.settings || {});
    setIsFullscreen(!!initial.isFullscreen);
    if (initial.appVersion) $('appVersion').textContent = initial.appVersion;
    normalizeSettings();
    setLanguage(settings.language);
    applyI18n();
    renderShortcutTables();
    // Core UI only (background, thumb size, filter): syncing the
    // ~40 settings-panel controls and building its tabs/search is
    // deferred to idle below; opening the panel forces it anyway.
    applySettingsToUi({ panel: false });
  } catch (err) {
    logEvent('init_failed', err);
    setSettings({});
    normalizeSettings();
  }
  // Remembered passwords are loaded by the backend at startup
  // (DPAPI-wrapped in the DB); nothing to seed from here.
  const pending = await window.viewer.takePendingTarget().catch(() => null);
  appReady = true;
  await loadResumeSlot();
  const target = queuedTarget || pending || initial.initialTarget;
  queuedTarget = null;
  if (target) resolveAndShow(target);
  else renderLibrary({ resetScroll: true });
  scheduleSettingsInit();
})();
