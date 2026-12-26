/* Per-book settings overrides (v2.4.0).
   Global settings are the defaults. Changing a book-scoped item
   while a book is open stores only that field in the book's row
   (book_settings table) and it wins over the global value.
   Clearing a group — or the whole row — returns the book to the
   global defaults. Mode and filename encoding live in the same
   row, so every per-book choice shares one structure. */
import { $, settings } from './state.js';

export let currentBookKey = null;
export let currentOverrides = {};

export function bookKey(item) {
  if (!item || !item.path) return null;
  return item.nestedEntry ? `${item.path}\0${item.nestedEntry}` : item.path;
}

/* Effective settings for the open book: global defaults with the
   book's overrides on top. Readers of book-scoped fields must use
   this, never the raw global settings. */
export function effectiveSettings() {
  return ComicCore.resolveBookSettings(settings, currentOverrides);
}
export function effectiveValue(key) {
  return currentOverrides[key] !== undefined && currentOverrides[key] !== null
    ? currentOverrides[key] : settings[key];
}
export function overrideGroupsActive() {
  return ComicCore.bookOverrideGroupsActive(currentOverrides);
}
export function hasAnyOverride() {
  return Object.values(overrideGroupsActive()).some(Boolean);
}

let saveTimer = null;
let pendingWrite = null; // debounced write for the current book
function flushPendingWrite() {
  clearTimeout(saveTimer);
  saveTimer = null;
  if (pendingWrite) {
    const write = pendingWrite;
    pendingWrite = null;
    write();
  }
}
function persistOverrides(immediate = false) {
  const key = currentBookKey;
  if (!key || !window.viewer.saveBookSettings) return;
  const snapshot = { ...currentOverrides };
  const write = () => {
    window.viewer.saveBookSettings(key, snapshot).catch(() => {});
  };
  clearTimeout(saveTimer);
  saveTimer = null;
  pendingWrite = null;
  if (immediate) write();
  else {
    pendingWrite = write;
    saveTimer = setTimeout(flushPendingWrite, 250);
  }
}

/* Load the override row for a book about to open. Encoding must be
   known before the archive is listed, so openReaderBook calls this
   first; setReader calls it again as a no-op cache hit. */
export async function loadBookOverrides(item) {
  const key = bookKey(item);
  if (key === currentBookKey) return currentOverrides;
  // A debounced write for the previous book must land now:
  // switching books used to clearTimeout it away (lost override).
  flushPendingWrite();
  currentBookKey = key;
  currentOverrides = {};
  if (key && window.viewer.getBookSettings) {
    const data = await window.viewer.getBookSettings(key).catch(() => null);
    // A faster book switch may have superseded this load.
    if (currentBookKey !== key) return currentOverrides;
    if (data && typeof data === 'object') currentOverrides = data;
  }
  syncBookSettingsMenu();
  return currentOverrides;
}

/* Merge changed fields into the book row. A value equal to the
   global default drops the field instead of storing a redundant
   override, so toggling back clears the dot by itself. */
export function setBookOverride(partial) {
  if (!currentBookKey) return;
  for (const [key, value] of Object.entries(partial)) {
    if (value === null || value === undefined
        || value === settings[key] || (key === 'encoding' && value === 'auto')) {
      delete currentOverrides[key];
    } else {
      currentOverrides[key] = value;
    }
  }
  persistOverrides();
  syncBookSettingsMenu();
}

export function clearBookOverrideGroup(group) {
  const wasActive = overrideGroupsActive()[group];
  currentOverrides = ComicCore.withoutBookOverrideGroup(currentOverrides, group);
  persistOverrides(true);
  syncBookSettingsMenu();
  return wasActive;
}

export function clearAllBookOverrides() {
  const wasActive = overrideGroupsActive();
  currentOverrides = {};
  const key = currentBookKey;
  clearTimeout(saveTimer);
  saveTimer = null;
  pendingWrite = null; // superseded by the clear below
  if (key && window.viewer.clearBookSettings) {
    window.viewer.clearBookSettings(key).catch(() => {});
  }
  syncBookSettingsMenu();
  return wasActive;
}

/* Reflect effective values + override dots into the reader
   overflow menu. Controls show the effective value (override if
   present, else global default); a dot marks overridden groups
   and their reset buttons enable only then. */
export function syncBookSettingsMenu() {
  const eff = effectiveSettings();
  const active = overrideGroupsActive();
  const setChecked = (id, value) => {
    const el = $(id);
    if (el) el.checked = !!value;
  };
  const setRange = (id, valId, value) => {
    const el = $(id);
    if (el && document.activeElement !== el) el.value = value;
    const label = $(valId);
    if (label) label.textContent = value;
  };
  setChecked('bookCoverAlone', eff.coverAlone);
  setChecked('bookSpreadOffset', eff.spreadOffset);
  setChecked('bookTrimMargins', eff.trimMargins);
  setRange('bookTrimStrength', 'bookTrimStrengthVal', eff.trimStrength);
  setRange('bookBrightness', 'bookBrightnessVal', eff.brightness);
  setRange('bookContrast', 'bookContrastVal', eff.contrast);
  setRange('bookGamma', 'bookGammaVal', eff.gamma);
  setChecked('bookGrayscale', eff.grayscale);
  setRange('bookTextFontSize', 'bookTextFontSizeVal', eff.textFontSize);
  setRange('bookTextLineHeight', 'bookTextLineHeightVal', eff.textLineHeight);
  setRange('bookTextMargin', 'bookTextMarginVal', eff.textMargin);
  const themeSel = $('bookTextTheme');
  if (themeSel && document.activeElement !== themeSel) {
    themeSel.value = eff.textTheme || 'dark';
  }
  setChecked('bookInvert', eff.invert);
  const enc = $('bookEncodingSelect');
  if (enc && document.activeElement !== enc) {
    enc.value = currentOverrides.encoding || 'auto';
  }
  for (const dot of document.querySelectorAll('[data-override-dot]')) {
    dot.classList.toggle('hidden', !active[dot.dataset.overrideDot]);
  }
  for (const btn of document.querySelectorAll('[data-reset-group]')) {
    btn.disabled = !active[btn.dataset.resetGroup];
  }
  const resetAll = $('bookSettingsResetAll');
  if (resetAll) resetAll.disabled = !hasAnyOverride();
  const moreBtn = $('readerMoreBtn');
  if (moreBtn) moreBtn.classList.toggle('has-override', hasAnyOverride());
}
