/* Shared state: DOM handles, settings, view/library/reader.
   All file access goes through window.viewer (bridge.js);
   pure logic lives in core.js (window.ComicCore) + virtual.js. */
export const $ = (id) => document.getElementById(id);
export const els = {
  libraryView: $('libraryView'), readerView: $('readerView'),
  breadcrumb: $('breadcrumb'), search: $('searchInput'), sort: $('sortSelect'),
  grid: $('libraryGrid'), libraryMain: $('libraryMain'), libraryBar: $('libraryBar'), libraryEmpty: $('libraryEmpty'),
  bookStage: $('bookStage'), webtoonStage: $('webtoonStage'), textStage: $('textStage'),
  clickLeft: $('clickLeft'), clickRight: $('clickRight'),
  readerTitle: $('readerTitle'), pageSlider: $('pageSlider'), pageLabel: $('pageLabel'),
  modeBtn: $('modeBtn'), spreadBtn: $('spreadBtn'), directionBtn: $('directionBtn'), fitBtn: $('fitBtn'),
  prevVolumeBtn: $('prevVolumeBtn'), nextVolumeBtn: $('nextVolumeBtn'),
  thumbDrawer: $('thumbDrawer'), settingsPanel: $('settingsPanel'),
  loading: $('loadingOverlay'), loadingText: $('loadingText'),
  progressBar: $('progressBar'), progressLabel: $('progressLabel'),
  toast: $('toast'), contextMenuState: $('contextMenuState'),
  scanStatus: $('scanStatus'), scanStatusText: $('scanStatusText'),
  indexRail: $('indexRail'), indexBubble: $('indexBubble'),
  metaToggleBtn: $('metaToggleBtn'),
  magnifierLens: $('magnifierLens'),
  edgeTop: $('edgeTop'), edgeBottom: $('edgeBottom'), pinBtn: $('pinBtn'),
};

export let settings = {};
export const SETTING_DEFAULTS = {
  trimMargins: false, trimStrength: 24, magnifier: false, // trimStrength: backend default must match
  brightness: 100, contrast: 100, gamma: 100,
  grayscale: false, invert: false, noUpscale: false, spreadOffset: false,
  rememberPasswords: false,
  // Thumbnail DB cache (backend defaults must match).
  thumbEncrypt: true, thumbCapMb: 200, thumbCapCount: 2000,
  thumbExpireDays: 30, thumbClearOnExit: false,
  // Scroll feel + hybrid menu.
  scrollPreset: 'smooth', wheelScale: 1.4, touchpadScale: 1.0,
  smoothScrollMs: 280, scrollEasing: 'easeOut', inertiaFriction: 0.94,
  keyboardScrollPct: 45, menuPinned: false,
  libraryThumbSize: 170,
  // View basis (filename/title/author) + order, meta line, resume.
  libraryBasis: 'title', libraryOrder: 'asc',
  libraryMetaInfo: true, resumeEnabled: true, progressCap: 200,
  recentFoldersEnabled: true, recentFolders: [],
  textFontSize: 18, textLineHeight: 1.7, textMargin: 24, textTheme: 'dark',
  // Reader/library defaults mirrored from the backend so the first
  // frame before IPC already matches (single list, keep in sync
  // with default_settings in main.rs).
  direction: 'ltr', spread: false, coverAlone: true, fit: 'screen',
  modePref: 'auto', webtoonWidth: 900, webtoonGap: 0,
  background: '#111111', glassTransparency: 45, backgroundTransparency: 0,
  autoNextVolume: true, startMode: 'windowed',
  libraryView: 'grid', parseNameTags: true,
  language: 'auto', // 'auto' | 'ko' | 'en' (v2.0.0)
  // Photo culling + plugins (v2.8.0); backend defaults must match.
  cullAutoAdvance: true, cullWriteXmp: true, cullPairDelete: true,
  exifOverlay: false, histogram: false,
  pluginNoticeRawDismissed: false, pluginNoticePdfDismissed: false,
  autoUpdateCheck: true, convertDismissedPaths: [], holdZoom: true,
  // LUT preview (page mode only, originals untouched): selected is
  // '' | 'preset:<id>' | 'file:<path>'; user .cube paths persist.
  lutEnabled: false, lutSelected: '', lutStrength: 100, lutUserFiles: [],
};
export function normalizeSettings() {
  // Legacy single librarySort -> basis + order, before defaults
  // fill (backend migrates too; this covers older payloads).
  if (settings.librarySort !== undefined && window.ComicCore) {
    const mapped = ComicCore.basisOrderFromLegacySort(settings.librarySort);
    if (settings.libraryBasis === undefined || settings.libraryBasis === null) {
      settings.libraryBasis = mapped.basis;
    }
    if (settings.libraryOrder === undefined || settings.libraryOrder === null) {
      settings.libraryOrder = mapped.order;
    }
    delete settings.librarySort;
  }
  for (const [key, value] of Object.entries(SETTING_DEFAULTS)) {
    if (settings[key] === undefined || settings[key] === null) {
      settings[key] = Array.isArray(value) ? [...value] : value;
    }
  }
  // Saved passwords live DPAPI-wrapped in the backend DB; the
  // frontend never sees or stores them.
  delete settings.savedPasswords;
  delete settings.filenameEncoding; // per-book since v2.3.0
  if (window.ComicCore) {
    settings.libraryBasis = ComicCore.normalizeBasis(settings.libraryBasis);
    settings.libraryOrder = ComicCore.normalizeOrder(settings.libraryOrder);
  }
  settings.libraryThumbSize = Math.min(360, Math.max(80,
    Math.round(Number(settings.libraryThumbSize) || 170)));
  settings.glassTransparency = Math.min(80, Math.max(0,
    Math.round(Number(settings.glassTransparency) || 0)));
  settings.backgroundTransparency = Math.min(80, Math.max(0,
    Math.round(Number(settings.backgroundTransparency) || 0)));
  if (!['auto', 'ko', 'en'].includes(settings.language)) {
    settings.language = 'auto';
  }
  if (window.ComicCore && ComicCore.normalizeLutState) {
    Object.assign(settings, ComicCore.normalizeLutState(settings));
  }
}
export let view = 'library';
export let library = { path: null, items: [], scanning: false };
export let reader = null; // {item,pages,siblings,index,parentPath,page,mode}
export let zoom = 1;
export let pan = { x: 0, y: 0 };
export let rotation = 0;
/* Generation tokens: bumping one invalidates in-flight scan/open work so
   stale results never pollute the current view. */
export let scanGen = 0;
export let openGen = 0;
/* Library navigation stack state, keyed by folder / chapter-list
   identity. Returning from a book, a child folder, or a chapter list
   restores scroll + selection + search; a fresh external open and
   search/sort changes start at the top instead. */
export const libraryNavStates = new Map();
export let pendingLibraryRestore = null;
export let librarySelectedId = null;
/* Multi-selection (Ctrl/Shift+click, Ctrl+A): ids only, so virtualized
   cells can reflect it whenever they are (re)created. Managed by
   delete.js; cleared on folder navigation / search change. */
export const multiSelectedIds = new Set();
export let selectionAnchorId = null;
/* Selection mode (v2.1.0): checkboxes on cells, plain click
   toggles selection instead of opening. Session-only. */
export let selectionMode = false;
export let isFullscreen = false;
/* Single-slot resume entry {item, parentPath, page, pageCount,
   displayName, savedAt} or null. Loaded at init, overwritten by
   every book opened, erased on toggle-off/clear/expiry. */
export let resumeSlot = null;

/* Imported live bindings are read-only, so shared mutable state is
   reassigned through these setters; property mutation (settings.fit,
   reader.page, ...) stays direct. */
export function setSettings(v) { settings = v; }
export function setView(v) { view = v; }
export function setLibrary(v) { library = v; }
export function setReaderState(v) { reader = v; }
export function setZoom(v) { zoom = v; }
export function setPan(v) { pan = v; }
export function setRotation(v) { rotation = v; }
export function setIsFullscreen(v) { isFullscreen = v; }
export function setLibrarySelectedId(v) { librarySelectedId = v; }
export function setSelectionAnchorId(v) { selectionAnchorId = v; }
export function setSelectionMode(v) { selectionMode = !!v; }
export function setResumeSlot(v) { resumeSlot = v; }
/* Per-book progress, newest first. resumeSlot mirrors the head
   for the settings status line. */
export let progressSlots = [];
export function setProgressSlots(v) {
  progressSlots = Array.isArray(v) ? v : [];
  resumeSlot = progressSlots[0] || null;
}
export function setPendingLibraryRestore(v) { pendingLibraryRestore = v; }
export function bumpScanGen() { scanGen += 1; return scanGen; }
export function bumpOpenGen() { openGen += 1; return openGen; }

/* Late-bound callbacks wired in main.js, keeping the module graph
   acyclic where the original single file called across sections. */
export const hooks = {
  applySettingsToUi: null, // settings.js, called by util.saveSettings
  openReaderBook: null, // reader.js, called by library.openLibraryItem
  coverResync: null, // library render, called by covers on COVER_STALE
  pageFailure: null, // reader renderBook, called by pages on failure
  upgradeVisiblePages: null, // reader, called on zoom/magnifier enable
  trimApplied: null, // webtoon height sync, called by trim.reapplyTrim
  multiSelectClick: null, // delete.js, called by library cell click
  itemContextMenu: null, // delete.js, called by library cell contextmenu
  selectionChanged: null, // delete.js selection bar sync
  openRename: null, // rename.js, called by delete.js context menu
  onLibraryRendered: null, // delete.js selection bar sync after render
  toggleSelectItem: null, // delete.js, checkbox / selection-mode click
  setSelectionIds: null, // delete.js, rubber-band result
  inlineRenameState: null, // rename.js, pending inline edit for a cell
  startInlineRename: null, // rename.js, name click in library
  rerenderLibrary: null, // library.js, culling filter changes
  requestDelete: null, // delete.js, reject bulk delete
  nextPage: null, // reader.js, rating auto-advance
  rerenderReader: null, // reader.js, plugin installed mid-read
  retryPdfOpen: null, // reader/library, PDF plugin installed
  clearPendingPdf: null, // reader, drop pending PDF open
  resolveTarget: null, // reader, converted file open
  confirmPrompt: null, // delete.js confirmation popup
  syncPluginSettings: null, // settings.js plugin rows
};

normalizeSettings();
