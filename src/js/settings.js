/* Settings panel: categories, bindings, apply-to-UI. */
// <imports>
import { effectiveValue, syncBookSettingsMenu } from './book-settings.js';
import { applyI18n, formatNumber, setLanguage, t } from './i18n.js';
import { applyLibraryThumbSize, clearResumeSlot, renderLibrary, renderResumeBar } from './library.js';
import { showUi } from './menu.js';
import { renderReader } from './reader.js';
import { renderShortcutTables } from './shortcuts.js';
import { hideMagnifier } from './stage.js';
import { clearRecentFolders, renderRecentFolders } from './recent.js';
import { $, els, hooks, library, progressSlots, reader, settings, SETTING_DEFAULTS, view } from './state.js';
import { applyImageAdjust, reapplyTrim } from './trim.js';
import { saveSettings, toast } from './util.js';
import { downloadPlugin, refreshPluginStatus, syncReaderPhotoUi } from './culling.js';
import { syncLutUi } from './lut.js';
// </imports>

/* ---------- settings categories (tabs + search) ---------- */
export function initSettingsTabs() {
  const tabs = [...document.querySelectorAll('.settings-tab')];
  const sections = [...document.querySelectorAll('.settings-section')];
  const search = $('settingsSearch');
  const show = (cat) => {
    for (const t of tabs) {
      const on = t.dataset.cat === cat;
      t.classList.toggle('active', on);
      t.setAttribute('aria-selected', on ? 'true' : 'false');
      t.tabIndex = on ? 0 : -1;
    }
    for (const sec of sections) sec.classList.toggle('hidden', sec.dataset.cat !== cat);
  };
  for (const t of tabs) t.addEventListener('click', () => { search.value = ''; $('settingsNoResult').classList.add('hidden'); show(t.dataset.cat); });
  // Roving-tabindex arrow navigation across the tab strip.
  $('settingsTabs').addEventListener('keydown', (e) => {
    const i = tabs.indexOf(document.activeElement);
    if (i < 0) return;
    let j = null;
    if (e.key === 'ArrowRight') j = (i + 1) % tabs.length;
    else if (e.key === 'ArrowLeft') j = (i - 1 + tabs.length) % tabs.length;
    else if (e.key === 'Home') j = 0;
    else if (e.key === 'End') j = tabs.length - 1;
    if (j === null) return;
    e.preventDefault();
    tabs[j].focus(); tabs[j].click();
  });
  search.addEventListener('input', () => {
    const q = search.value.trim().toLowerCase();
    for (const d of document.querySelectorAll('.settings-advanced')) d.open = !!q;
    if (!q) {
      $('settingsNoResult').classList.add('hidden');
      for (const el of document.querySelectorAll('.settings-section .setting-row.hidden, .settings-section .setting-actions.hidden, .settings-section .setting-group.hidden, .settings-section .shortcut-help.hidden, .settings-section .about-box.hidden')) el.classList.remove('hidden');
      show(tabs.find((t) => t.classList.contains('active'))?.dataset.cat || 'general');
      return;
    }
    for (const sec of sections) {
      let any = false;
      let heading = null; let headingHit = false;
      const flushHeading = () => {
        if (heading) heading.classList.toggle('hidden', !headingHit);
      };
      for (const row of sec.querySelectorAll(
        '.setting-group, .setting-row, .setting-actions, .shortcut-help, .about-box')) {
        if (row.classList.contains('setting-group')) {
          flushHeading(); heading = row; headingHit = false; continue;
        }
        const hit = row.textContent.toLowerCase().includes(q)
          || (row.dataset.search || '').toLowerCase().includes(q)
          || (heading && heading.textContent.toLowerCase().includes(q));
        row.classList.toggle('hidden', !hit);
        if (hit) { any = true; headingHit = true; }
      }
      flushHeading();
      sec.classList.toggle('hidden', !any);
    }
    $('settingsNoResult').classList.toggle(
      'hidden', sections.some((sec) => !sec.classList.contains('hidden')));
  });
  // Leaving search restores row visibility for the active tab.
  search.addEventListener('change', () => {
    if (search.value.trim()) return;
    for (const el of document.querySelectorAll('.settings-section .hidden')) {
      if (!el.classList.contains('settings-section')) el.classList.remove('hidden');
    }
  });
  show('general');
}

/* ---------- settings panel ---------- */
/* Core UI (background, thumb size, toolbar state, image filter)
   applies immediately; the ~40 panel controls sync only when the
   panel is open (or forced), so startup and toolbar toggles never
   pay for a hidden panel. openSettings syncs before showing. */
/* Only a plain hex color may reach the --bg custom property:
   settings come from a file/backend payload, and an arbitrary
   string there (url(...)) would become a network fetch. */
export function safeBackground(value) {
  return /^#[0-9a-f]{6}$/i.test(String(value || ''))
    ? String(value) : '#111111';
}
/* Default indication + per-row reset (v2.7.5): a row whose value
   differs from SETTING_DEFAULTS shows a ↺ button (title carries
   the default value); clicking restores it through the control's
   own change/input path so every existing binding applies.
   Labels are associated with their control for click/keyboard. */
const SETTING_KEY_BY_CONTROL = {
  setAutoNext: 'autoNextVolume', setRecentEnabled: 'recentFoldersEnabled',
};
function settingKeyForControl(el) {
  if (SETTING_KEY_BY_CONTROL[el.id]) return SETTING_KEY_BY_CONTROL[el.id];
  const key = el.id.replace(/^set/, '');
  return key.charAt(0).toLowerCase() + key.slice(1);
}
const resetButtons = [];
export function refreshSettingDefaults() {
  for (const { btn, row, key } of resetButtons) {
    const def = SETTING_DEFAULTS[key];
    const cur = settings[key];
    const modified = typeof def === 'boolean'
      ? !!cur !== def : String(cur ?? '') !== String(def ?? '');
    row.classList.toggle('modified', modified);
    btn.classList.toggle('hidden', !modified);
    btn.disabled = !modified;
    btn.title = t('settings.resetDefaultValue', { value: String(def) });
    btn.setAttribute('aria-label', btn.title);
  }
}
function initSettingDefaults() {
  for (const row of document.querySelectorAll('#settingsPanel .setting-row')) {
    const el = row.querySelector('input[id^="set"], select[id^="set"]');
    if (!el || el.id === 'setScrollPreset') continue;
    const key = settingKeyForControl(el);
    if (!(key in SETTING_DEFAULTS)) continue;
    const label = row.querySelector('label');
    if (label && !label.htmlFor) label.htmlFor = el.id;
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'setting-reset hidden';
    btn.textContent = '↺';
    btn.addEventListener('click', () => {
      const def = SETTING_DEFAULTS[key];
      if (el.type === 'checkbox') el.checked = !!def;
      else el.value = def;
      el.dispatchEvent(new Event(
        el.type === 'range' ? 'input' : 'change', { bubbles: true }));
      refreshSettingDefaults();
    });
    row.appendChild(btn);
    resetButtons.push({ btn, row, key });
  }
  els.settingsPanel.addEventListener('input', () => {
    requestAnimationFrame(refreshSettingDefaults);
  });
  els.settingsPanel.addEventListener('change', () => {
    requestAnimationFrame(refreshSettingDefaults);
  });
  refreshSettingDefaults();
}
/* Theme from the picked background (v2.7.6): text/panel/glass
   colors follow its luminance so a light background stays
   readable; glass and window-background transparency are
   user sliders. Only validated values reach CSS variables. */
export function applyTheme() {
  if (!window.ComicCore || !window.ComicCore.themeForBackground) {
    document.documentElement.style.setProperty(
      '--bg', safeBackground(settings.background));
    return;
  }
  const theme = window.ComicCore.themeForBackground(
    safeBackground(settings.background),
    settings.glassTransparency, settings.backgroundTransparency);
  const root = document.documentElement;
  for (const [name, value] of Object.entries(theme.vars)) {
    root.style.setProperty(name, value);
  }
  root.style.setProperty('--bg', safeBackground(settings.background));
  document.body.classList.toggle('light-bg', theme.light);
  root.style.colorScheme = theme.light ? 'light' : 'dark';
}
export function applySettingsToUi(opts = {}) {
  applyTheme();
  applyLibraryThumbSize();
  $('magnifierBtn').classList.toggle('active', !!settings.magnifier);
  $('magnifierBtn').setAttribute('aria-pressed', settings.magnifier ? 'true' : 'false');
  els.pinBtn.classList.toggle('pinned', !!settings.menuPinned);
  els.pinBtn.setAttribute('aria-pressed', settings.menuPinned ? 'true' : 'false');
  els.pinBtn.title = t(settings.menuPinned ? 'reader.pinUntitle' : 'reader.pinTitle');
  applyImageAdjust();
  syncBookSettingsMenu();
  syncLutUi();
  if (!settings.magnifier) hideMagnifier();
  if (opts.panel === false) return;
  if (opts.panel !== true && els.settingsPanel.classList.contains('hidden')) return;
  $('setLanguage').value = settings.language || 'auto';
  $('setParseNameTags').checked = settings.parseNameTags !== false;
  $('setResumeEnabled').checked = settings.resumeEnabled !== false;
  if ($('setProgressCap')) $('setProgressCap').value = settings.progressCap ?? 200;
  $('setRecentEnabled').checked = settings.recentFoldersEnabled !== false;
  renderResumeBar();
  $('setModePref').value = settings.modePref;
  $('setCoverAlone').checked = !!settings.coverAlone;
  applyModeContext();
  $('setWebtoonWidth').value = settings.webtoonWidth;
  $('setTextFontSize').value = settings.textFontSize;
  $('textFontSizeVal').textContent = settings.textFontSize;
  $('setTextLineHeight').value = settings.textLineHeight;
  $('textLineHeightVal').textContent = settings.textLineHeight;
  $('setTextMargin').value = settings.textMargin;
  $('textMarginVal').textContent = settings.textMargin;
  $('setTextTheme').value = ['dark', 'light', 'sepia']
    .includes(settings.textTheme) ? settings.textTheme : 'dark';
  $('setWebtoonGap').value = settings.webtoonGap;
  $('setBackground').value = safeBackground(settings.background);
  $('setGlassTransparency').value = settings.glassTransparency ?? 45;
  $('glassTransparencyVal').textContent = `${settings.glassTransparency ?? 45}%`;
  $('setBackgroundTransparency').value = settings.backgroundTransparency ?? 0;
  $('backgroundTransparencyVal').textContent = `${settings.backgroundTransparency ?? 0}%`;
  $('setAutoNext').checked = !!settings.autoNextVolume;
  $('setStartMode').value = settings.startMode;
  $('setSpreadOffset').checked = !!settings.spreadOffset;
  $('setNoUpscale').checked = !!settings.noUpscale;
  $('setTrimMargins').checked = !!settings.trimMargins;
  $('setTrimStrength').value = settings.trimStrength;
  $('trimStrengthVal').textContent = settings.trimStrength;
  $('setBrightness').value = settings.brightness;
  $('brightnessVal').textContent = settings.brightness;
  $('setContrast').value = settings.contrast;
  $('contrastVal').textContent = settings.contrast;
  $('setGamma').value = settings.gamma;
  $('gammaVal').textContent = settings.gamma;
  $('setGrayscale').checked = !!settings.grayscale;
  $('setInvert').checked = !!settings.invert;
  $('setRememberPasswords').checked = !!settings.rememberPasswords;
  $('setThumbEncrypt').checked = !!settings.thumbEncrypt;
  $('setThumbCapMb').value = settings.thumbCapMb;
  $('setThumbCapCount').value = settings.thumbCapCount;
  $('setThumbExpireDays').value = settings.thumbExpireDays;
  $('setThumbClearOnExit').checked = !!settings.thumbClearOnExit;
  const setCheck = (id, value) => { const el = $(id); if (el) el.checked = !!value; };
  setCheck('setCullAutoAdvance', settings.cullAutoAdvance !== false);
  setCheck('setCullWriteXmp', settings.cullWriteXmp !== false);
  setCheck('setCullPairDelete', settings.cullPairDelete !== false);
  setCheck('setAutoUpdateCheck', settings.autoUpdateCheck !== false);
  setCheck('setHoldZoom', settings.holdZoom !== false);
  setCheck('setExifOverlay', settings.exifOverlay);
  setCheck('setHistogram', settings.histogram);
  $('setScrollPreset').value = settings.scrollPreset;
  $('setWheelScale').value = settings.wheelScale;
  $('wheelScaleVal').textContent = Number(settings.wheelScale).toFixed(1);
  $('setTouchpadScale').value = settings.touchpadScale;
  $('touchpadScaleVal').textContent = Number(settings.touchpadScale).toFixed(1);
  $('setSmoothScrollMs').value = settings.smoothScrollMs;
  $('smoothScrollMsVal').textContent = settings.smoothScrollMs;
  $('setScrollEasing').value = settings.scrollEasing;
  $('setInertiaFriction').value = settings.inertiaFriction;
  $('inertiaFrictionVal').textContent = Number(settings.inertiaFriction).toFixed(2);
  $('setKeyboardScrollPct').value = settings.keyboardScrollPct;
  $('keyboardScrollPctVal').textContent = settings.keyboardScrollPct;
  refreshSettingDefaults();
}
export async function refreshContextMenuState() {
  const registered = await window.viewer.contextMenuStatus().catch(() => false);
  els.contextMenuState.textContent = t(registered ? 'settings.registered' : 'settings.notRegistered');
}
export async function refreshThumbStats() {
  const el = $('thumbStatsText');
  try {
    const stats = await window.viewer.thumbStats();
    const mb = formatNumber(stats.bytes / 1048576, {
      minimumFractionDigits: 1, maximumFractionDigits: 1,
    });
    el.textContent = t(stats.encrypted
      ? 'settings.thumbStatsEncrypted' : 'settings.thumbStatsPlain',
    { count: formatNumber(stats.count), mb });
  } catch {
    el.textContent = t('settings.thumbStatsUnknown');
  }
}
let settingsInitDone = false;
export function ensureSettingsInit() {
  if (settingsInitDone) return;
  settingsInitDone = true;
  initSettingsTabs();
  initSettingDefaults();
  applySettingsToUi({ panel: true });
}
/* Panel tabs/search init is deferred off the startup path; opening
   the panel before idle fires forces it synchronously. */
export function scheduleSettingsInit() {
  if (window.requestIdleCallback) {
    requestIdleCallback(() => ensureSettingsInit(), { timeout: 2000 });
  } else setTimeout(ensureSettingsInit, 300);
}
export function openSettings() {
  ensureSettingsInit();
  els.settingsPanel.classList.remove('hidden');
  applySettingsToUi();
  $('settingsSearch').focus();
  refreshContextMenuState();
  refreshThumbStats();
  syncPluginSettings();
  showUi();
}
export function closeSettings() {
  els.settingsPanel.classList.add('hidden');
  if (view === 'reader') showUi();
}
$('libSettingsBtn').addEventListener('click', openSettings);
$('readerSettingsBtn').addEventListener('click', openSettings);
$('settingsCloseBtn').addEventListener('click', closeSettings);

export const rerenderReaderOnly = () => { if (view === 'reader' && reader && reader.mode === 'book') renderReader(); };
export const settingBindings = [
  ['setParseNameTags', 'parseNameTags', (_v, el) => el.checked],
  ['setModePref', 'modePref', (v) => v],
  ['setCoverAlone', 'coverAlone', (_v, el) => el.checked],
  ['setWebtoonWidth', 'webtoonWidth',
    (v) => Math.min(2400, Math.max(320, Number(v) || 900))],
  ['setTextTheme', 'textTheme',
    (v) => (['dark', 'light', 'sepia'].includes(v) ? v : 'dark'),
    () => { if (view === 'reader') renderReader(); }],
  ['setWebtoonGap', 'webtoonGap',
    (v) => Math.min(80, Math.max(0, Number(v) || 0))],
  ['setBackground', 'background', (v) => safeBackground(v)],
  ['setAutoNext', 'autoNextVolume', (_v, el) => el.checked],
  ['setStartMode', 'startMode', (v) => v],
  ['setSpreadOffset', 'spreadOffset', (_v, el) => el.checked, rerenderReaderOnly],
  ['setNoUpscale', 'noUpscale', (_v, el) => el.checked, () => {
    els.bookStage.classList.toggle('no-upscale', !!settings.noUpscale);
    els.webtoonStage.classList.toggle('no-upscale', !!settings.noUpscale);
    if (effectiveValue('trimMargins')) reapplyTrim();
  }],
  ['setTrimMargins', 'trimMargins', (_v, el) => el.checked, () => reapplyTrim()],
  // Filter changes apply via applySettingsToUi; no re-render (would
  // reset webtoon scroll).
  ['setGrayscale', 'grayscale', (_v, el) => el.checked, () => {}],
  ['setInvert', 'invert', (_v, el) => el.checked, () => {}],
  // Thumbnail DB: applied by the backend on save; never re-render.
  ['setThumbEncrypt', 'thumbEncrypt', (_v, el) => el.checked, () => refreshThumbStats()],
  ['setThumbCapMb', 'thumbCapMb',
    (v) => Math.min(2000, Math.max(10, Number(v) || 200)), () => {}],
  ['setThumbCapCount', 'thumbCapCount',
    (v) => Math.min(20000, Math.max(100, Number(v) || 2000)), () => {}],
  ['setThumbExpireDays', 'thumbExpireDays',
    (v) => Math.min(365, Math.max(1, Number(v) || 30)), () => {}],
  ['setThumbClearOnExit', 'thumbClearOnExit', (_v, el) => el.checked, () => {}],
  ['setCullAutoAdvance', 'cullAutoAdvance', (_v, el) => el.checked, () => {}],
  ['setCullWriteXmp', 'cullWriteXmp', (_v, el) => el.checked, () => {}],
  ['setCullPairDelete', 'cullPairDelete', (_v, el) => el.checked, () => {}],
  ['setAutoUpdateCheck', 'autoUpdateCheck', (_v, el) => el.checked, () => {}],
  ['setHoldZoom', 'holdZoom', (_v, el) => el.checked, () => {}],
  ['setExifOverlay', 'exifOverlay', (_v, el) => el.checked, () => syncReaderPhotoUi()],
  ['setHistogram', 'histogram', (_v, el) => el.checked, () => syncReaderPhotoUi()],
];
for (const [id, key, parse, after] of settingBindings) {
  $(id).addEventListener('change', (e) => {
    saveSettings({ [key]: parse(e.target.value, e.target) }).then(() => {
      if (after) after();
      else if (view === 'reader') renderReader();
      else renderLibrary({ preserveScroll: true });
    });
  });
}
/* Settings rows that only apply to one reading mode follow the
   effective mode (open reader wins; auto shows everything). */
export function applyModeContext() {
  const effective = (view === 'reader' && reader) ? reader.mode : settings.modePref;
  for (const row of document.querySelectorAll('[data-context]')) {
    const ctx = row.dataset.context;
    const hide = (effective === 'webtoon' && (ctx === 'page' || ctx === 'spread'))
      || (effective === 'book' && ctx === 'scroll')
      || (ctx === 'spread' && !settings.spread);
    row.classList.toggle('context-hidden', hide);
  }
}
/* Sliders apply live; persistence is debounced. */
export function bindRange(id, key, valId, after, extra) {
  const el = $(id);
  let timer = null;
  el.addEventListener('input', () => {
    settings[key] = Number(el.value);
    $(valId).textContent = el.value;
    if (after) after();
    clearTimeout(timer);
    timer = setTimeout(() => {
      saveSettings({ [key]: settings[key], ...(extra ? extra() : {}) });
    }, 400);
    el._bindTimer = timer;
  });
}
bindRange('setBrightness', 'brightness', 'brightnessVal', applyImageAdjust);
bindRange('setGlassTransparency', 'glassTransparency', 'glassTransparencyVal', () => { applyTheme(); $('glassTransparencyVal').textContent = `${settings.glassTransparency}%`; });
bindRange('setBackgroundTransparency', 'backgroundTransparency', 'backgroundTransparencyVal', () => { applyTheme(); $('backgroundTransparencyVal').textContent = `${settings.backgroundTransparency}%`; });
const rerenderText = () => { if (view === 'reader' && reader && reader.mode === 'text') renderReader(); };
bindRange('setTextFontSize', 'textFontSize', 'textFontSizeVal', rerenderText);
bindRange('setTextLineHeight', 'textLineHeight', 'textLineHeightVal', rerenderText);
bindRange('setTextMargin', 'textMargin', 'textMarginVal', rerenderText);
bindRange('setContrast', 'contrast', 'contrastVal', applyImageAdjust);
bindRange('setGamma', 'gamma', 'gammaVal', applyImageAdjust);
export let trimStrengthTimer = null;
bindRange('setTrimStrength', 'trimStrength', 'trimStrengthVal', () => {
  if (!effectiveValue('trimMargins')) return;
  clearTimeout(trimStrengthTimer);
  trimStrengthTimer = setTimeout(reapplyTrim, 300);
});
export const SCROLL_PRESETS = {
  snappy: {
    wheelScale: 1.0, touchpadScale: 1.0, smoothScrollMs: 0,
    scrollEasing: 'easeOut', inertiaFriction: 0.90, keyboardScrollPct: 45,
  },
  smooth: {
    wheelScale: 1.4, touchpadScale: 1.0, smoothScrollMs: 280,
    scrollEasing: 'easeOut', inertiaFriction: 0.94, keyboardScrollPct: 45,
  },
  heavy: {
    wheelScale: 2.2, touchpadScale: 1.3, smoothScrollMs: 450,
    scrollEasing: 'easeInOut', inertiaFriction: 0.97, keyboardScrollPct: 60,
  },
};
export function markScrollCustom() {
  settings.scrollPreset = 'custom';
  $('setScrollPreset').value = 'custom';
}
export const scrollCustomExtra = () => ({ scrollPreset: 'custom' });
bindRange('setWheelScale', 'wheelScale', 'wheelScaleVal', markScrollCustom, scrollCustomExtra);
bindRange('setTouchpadScale', 'touchpadScale', 'touchpadScaleVal', markScrollCustom, scrollCustomExtra);
bindRange('setSmoothScrollMs', 'smoothScrollMs', 'smoothScrollMsVal', markScrollCustom, scrollCustomExtra);
bindRange('setInertiaFriction', 'inertiaFriction', 'inertiaFrictionVal', markScrollCustom, scrollCustomExtra);
bindRange('setKeyboardScrollPct', 'keyboardScrollPct', 'keyboardScrollPctVal', markScrollCustom, scrollCustomExtra);
$('setScrollPreset').addEventListener('change', (e) => {
  for (const id of ['setWheelScale', 'setTouchpadScale', 'setSmoothScrollMs',
    'setInertiaFriction', 'setKeyboardScrollPct']) {
    if ($(id)._bindTimer) clearTimeout($(id)._bindTimer);
  }
  const preset = SCROLL_PRESETS[e.target.value];
  if (preset) saveSettings({ scrollPreset: e.target.value, ...preset });
  else saveSettings({ scrollPreset: 'custom' }); // keep current values
});
$('setScrollEasing').addEventListener('change', (e) => {
  saveSettings({ scrollEasing: e.target.value, scrollPreset: 'custom' });
});
$('resetAdjustBtn').addEventListener('click', async () => {
  await saveSettings({
    brightness: 100, contrast: 100, gamma: 100, grayscale: false, invert: false,
  });
  toast(t('toast.adjustReset'));
});
$('setRememberPasswords').addEventListener('change', async (e) => {
  if (e.target.checked) {
    await saveSettings({ rememberPasswords: true });
  } else {
    await saveSettings({ rememberPasswords: false });
    // Backend save also erases; explicit forget as belt and braces.
    window.viewer.forgetPasswords().catch(() => {});
    toast(t('toast.passwordsCleared'));
  }
});
$('registerMenuBtn').addEventListener('click', async () => {
  const res = await window.viewer.registerContextMenu();
  toast(t(res.ok ? 'toast.menuRegistered'
      : res.reason === 'not-windows' ? 'toast.menuRegisterNotWindows'
      : 'toast.menuRegisterFailed'));
  refreshContextMenuState();
});
$('unregisterMenuBtn').addEventListener('click', async () => {
  const res = await window.viewer.unregisterContextMenu();
  toast(t(res.ok ? 'toast.menuUnregistered' : 'toast.menuUnregisterFailed'));
  refreshContextMenuState();
});
$('openLogBtn').addEventListener('click', () => { window.viewer.openLog().catch(() => {}); });
/* Support link (start screen + settings About): fixed URL opened
   in the external browser by the backend. */
for (const btn of document.querySelectorAll('[data-support-link]')) {
  btn.addEventListener('click', () => { window.viewer.openSupportLink().catch(() => {}); });
}
$('clearCacheBtn').addEventListener('click', async () => {
  const res = await window.viewer.clearCache().catch(() => null);
  toast(t(res && res.ok ? 'toast.cacheCleared' : 'toast.cacheClearFailed'));
});
$('clearThumbsBtn').addEventListener('click', async () => {
  try {
    const res = await window.viewer.clearThumbs();
    toast(res && res.ok
      ? t('toast.thumbsCleared', { n: formatNumber(res.removed ?? 0) })
      : t('toast.thumbsClearFailed'));
  } catch {
    toast(t('toast.thumbsClearFailed'));
  }
  refreshThumbStats();
});

$('setResumeEnabled').addEventListener('change', async (e) => {
  if (!e.target.checked && progressSlots.length && hooks.confirmPrompt) {
    const ok = await hooks.confirmPrompt({
      title: t('recent.disableResumeTitle'),
      lines: [t('recent.disableResumeBody')],
      confirmLabel: t('recent.disableConfirm'),
      danger: true,
    });
    if (!ok) { e.target.checked = true; return; }
  }
  await saveSettings({ resumeEnabled: e.target.checked });
  if (!e.target.checked) {
    await clearResumeSlot();
    toast(t('toast.resumeOff'));
  }
  renderResumeBar();
});
if ($('setProgressCap')) {
  $('setProgressCap').addEventListener('change', async (e) => {
    const cap = Math.min(1000, Math.max(0, Math.round(Number(e.target.value) || 0)));
    e.target.value = cap;
    await saveSettings({ progressCap: cap });
    // Backend pruned LRU (cap 0 erases); reload the list.
    const { loadResumeSlot } = await import('./resume.js');
    await loadResumeSlot();
  });
}
$('clearResumeBtn').addEventListener('click', async () => {
  await clearResumeSlot();
  toast(t('toast.resumeCleared'));
});
$('setRecentEnabled').addEventListener('change', async (e) => {
  if (!e.target.checked && (settings.recentFolders || []).length
      && hooks.confirmPrompt) {
    const ok = await hooks.confirmPrompt({
      title: t('recent.disableRecentTitle'),
      lines: [t('recent.disableRecentBody')],
      confirmLabel: t('recent.disableConfirm'),
      danger: true,
    });
    if (!ok) { e.target.checked = true; return; }
  }
  // Turning it off erases the list for real (privacy).
  await saveSettings(e.target.checked
    ? { recentFoldersEnabled: true }
    : { recentFoldersEnabled: false, recentFolders: [] });
  if (!e.target.checked) toast(t('toast.recentOff'));
  renderRecentFolders();
});
$('clearRecentBtn').addEventListener('click', () => clearRecentFolders());

/* Language (v2.0.0): apply immediately, persist after. The whole UI
   re-renders in the new language: static attributes, library cells /
   rail, reader toolbar/title, and the settings panel itself. */
export function applyLanguage() {
  setLanguage(settings.language);
  applyI18n();
  renderShortcutTables();
  applySettingsToUi();
  if (view === 'reader' && reader) renderReader();
  else renderLibrary({ preserveScroll: true });
  if (!els.settingsPanel.classList.contains('hidden')) {
    refreshContextMenuState();
    refreshThumbStats();
  }
}
$('setLanguage').addEventListener('change', (e) => {
  settings.language = e.target.value;
  applyLanguage();
  saveSettings({ language: e.target.value });
});


/* Plugin rows (v2.8.0): state + download/retry per kind. */
export async function syncPluginSettings() {
  const statuses = await refreshPluginStatus();
  for (const kind of ['raw', 'pdf']) {
    const stateEl = $(kind === 'raw' ? 'pluginRawState' : 'pluginPdfState');
    const btn = $(kind === 'raw' ? 'pluginRawBtn' : 'pluginPdfBtn');
    if (!stateEl || !btn) continue;
    const status = (statuses || []).find((s) => s.kind === kind);
    const state = status ? status.state : 'missing';
    stateEl.textContent = t(`plugin.state.${state}`)
      + (status && status.detail
        ? ` (${t(`plugin.detail.${status.detail}`)})` : '')
      + (status && status.sha256 ? ` · ${status.sha256.slice(0, 12)}…` : '');
    btn.textContent = t(state === 'installed' ? 'plugin.reinstall' : 'plugin.download');
  }
}
hooks.syncPluginSettings = syncPluginSettings;
for (const [id, kind] of [['pluginRawBtn', 'raw'], ['pluginPdfBtn', 'pdf']]) {
  const btn = $(id);
  if (btn) btn.addEventListener('click', async () => {
    btn.disabled = true;
    await downloadPlugin(kind);
    btn.disabled = false;
    syncPluginSettings();
  });
}
const noticeResetBtn = $('pluginNoticeResetBtn');
if (noticeResetBtn) noticeResetBtn.addEventListener('click', () => {
  saveSettings({
    pluginNoticeRawDismissed: false,
    pluginNoticePdfDismissed: false,
  });
});
