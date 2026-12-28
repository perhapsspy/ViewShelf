/* Small helpers: toast, friendly errors, loading, settings save. */
// <imports>
import { effectiveValue } from './book-settings.js';
import { t } from './i18n.js';
import { els, hooks, normalizeSettings, reader, setSettings, settings } from './state.js';
// </imports>

let toastTimer = null;
/* ---------- small helpers (mirrors src/lib/core.js) ---------- */
export function visiblePages(page, count) {
  return ComicCore.visiblePages(page, count, {
    spread: settings.spread && !(reader && (reader.photoBook || reader.pdfBook)),
    coverAlone: effectiveValue('coverAlone'),
    spreadOffset: effectiveValue('spreadOffset'),
  });
}
export function detectMode(ratios) {
  const valid = ratios.filter((r) => Number.isFinite(r) && r > 0);
  if (!valid.length) return 'book';
  /* v2.5.0: 1.55 caught ordinary portrait illustration (2:3 = 1.5,
     9:16 = 1.78). Webtoon slices are typically 1:2.5 or taller,
     so 1.9 separates them from portrait pages; a book sliced at
     exactly 1:2 still qualifies. Manual per-book memory wins. */
  return valid.filter((r) => r >= 1.9).length / valid.length >= 0.5 ? 'webtoon' : 'book';
}
/* Bottom overlay stack (v2.8.6): notice bar, rating bar, EXIF
   line and toast all used to sit at fixed bottom-center offsets
   and overlapped each other (RAW notice + next-volume toast).
   One stack, bottom-up in priority order; each visible element
   pushes the next one up. A MutationObserver relayouts on any
   show/hide, so callers never coordinate positions. */
const STACK_IDS = ['pluginNotice', 'readerCullBar', 'exifOverlay', 'toast'];
let stackRaf = 0;
export function layoutOverlayStack() {
  let bottom = 22;
  for (const id of STACK_IDS) {
    const el = document.getElementById(id);
    if (!el || el.classList.contains('hidden')) continue;
    el.style.bottom = `${bottom}px`;
    bottom += (el.offsetHeight || 0) + 10;
  }
  const mark = document.getElementById('readerMark');
  if (mark && !mark.classList.contains('hidden')) {
    mark.style.bottom = `${bottom}px`;
  }
  const drawer = document.getElementById('thumbDrawer');
  if (drawer && !drawer.classList.contains('hidden')) {
    drawer.style.bottom = `${bottom}px`;
  }
}
function scheduleStackLayout() {
  if (stackRaf) return;
  stackRaf = requestAnimationFrame(() => {
    stackRaf = 0;
    layoutOverlayStack();
  });
}
if (typeof MutationObserver !== 'undefined' && typeof document !== 'undefined') {
  const stackObserver = new MutationObserver(scheduleStackLayout);
  for (const id of [...STACK_IDS, 'readerMark', 'thumbDrawer']) {
    const el = document.getElementById(id);
    if (el) {
      stackObserver.observe(el, {
        attributes: true, attributeFilter: ['class'], childList: true,
      });
    }
  }
  window.addEventListener('resize', scheduleStackLayout);
}
export function toast(msg) {
  els.toast.textContent = msg;
  els.toast.classList.remove('hidden');
  layoutOverlayStack();
  clearTimeout(toastTimer);
  // Longer messages stay longer so they can actually be read.
  const ms = Math.min(7000, 2400 + String(msg).length * 45);
  toastTimer = setTimeout(() => {
    els.toast.classList.add('hidden');
    layoutOverlayStack();
  }, ms);
}
/* Reveal in Explorer with the shared failure toast (3 callers). */
export async function revealInExplorer(path) {
  try {
    if (await window.viewer.revealInExplorer(path) === false) {
      toast(t('menu.revealFailed'));
    }
  } catch { toast(t('menu.revealFailed')); }
}
/* Map any backend/OS error to a kind phrase in the app's tone.
   The Korean keyword matching below classifies backend error strings
   and stays as-is regardless of UI language.
   Raw messages (OS errors, 7z stderr, paths) never reach the toast;
   the kind token is what the diagnostic log records. */
export function errorKind(raw) {
  const s = String(raw || '');
  if (s.startsWith('PASSWORD_REQUIRED')) return 'password_required';
  if (s.startsWith('PASSWORD_WRONG')) return 'password_wrong';
  if (s.includes('PAGE_EXTRACT_TIMEOUT')) return 'timeout';
  if (s.includes('취소')) return 'cancelled';
  if (s.includes('시간 초과') || s.includes('너무 오래 걸려')) return 'timeout';
  if (s.includes('이미지가 없') || s.includes('이미지를 찾지 못')) return 'no_images';
  if (s.includes('분할')) return 'split_missing_part';
  if (s.includes('중첩')) return 'nested';
  if (s.includes('경로를 찾지 못')) return 'path_not_found';
  if (s.includes('지원하지 않는')) return 'unsupported';
  if (s.includes('너무 많') || s.includes('너무 커') || s.includes('너무 깊이')) return 'too_large';
  if (s.includes('폴더를 읽지 못')) return 'folder_unreadable';
  if (s.includes('본문이 비어')) return 'empty_book';
  if (s.includes('임시 폴더')) return 'temp_failed';
  if (s.includes('심링크')) return 'symlink_blocked';
  if (s.includes('EPUB') || s.includes('DOCX') || s.includes('HWPX')) return 'document_failed';
  if (s.includes('내부 오류') || s.includes('오류가 발생했어')) return 'internal';
  if (s.includes('7-Zip')) return 'seven_failed';
  if (s.includes('목록') || s.includes('읽지 못')) return 'list_failed';
  if (s.includes('해제') || s.includes('추출')) return 'extract_failed';
  return 'other';
}
/* Phrases live in the i18n dictionary (error.*); the Proxy keeps the
   old ERROR_PHRASES[kind] access working in the current language. */
export function errorPhrase(kind) { return t(`error.${kind}`); }
export const ERROR_PHRASES = new Proxy({}, {
  get: (_target, kind) => errorPhrase(String(kind)),
});
export function friendlyError(err, prefix) {
  const phrase = errorPhrase(errorKind((err && err.message) || err));
  return prefix ? `${prefix}: ${phrase}` : phrase;
}
export function showLoading(text) {
  els.loadingText.textContent = text;
  els.progressBar.style.width = '0%';
  els.progressLabel.textContent = '';
  els.loading.classList.remove('hidden');
}
export function hideLoading() { els.loading.classList.add('hidden'); }
window.viewer.onExtractProgress((percent) => {
  els.progressBar.style.width = `${percent}%`;
  els.progressBar.setAttribute('aria-valuenow', String(Math.round(percent)));
  els.progressLabel.textContent = percent >= 100 ? '' : t('common.openingPercent', { percent });
});

export function parseTagsEnabled() { return settings.parseNameTags !== false; }
/* Privacy-first: log stage/kind tokens only — never filenames,
   paths, titles, or raw error messages. */
export function logEvent(stage, err) {
  const kind = errorKind((err && err.message) || err);
  try { window.viewer.logEvent && window.viewer.logEvent(`${stage} kind=${kind}`); } catch { /* ignore */ }
}
/* Saves are serialized through a queue: two overlapping saves
   (slider drag + toggle) could otherwise resolve out of order and
   the older backend snapshot would overwrite the newer local edit,
   both in memory and on disk. Local application stays immediate;
   when a queued save confirms, still-queued newer partials are
   re-applied on top of the confirmed snapshot until their own
   confirmation lands. */
let saveQueue = Promise.resolve();
const queuedPartials = [];
export function saveSettings(partial) {
  // Apply locally first so controls respond even if persisting fails;
  // a failed save must not make buttons look dead.
  setSettings({ ...settings, ...partial });
  normalizeSettings();
  if (hooks.applySettingsToUi) hooks.applySettingsToUi();
  queuedPartials.push(partial);
  const run = async () => {
    try {
      const saved = await window.viewer.saveSettings(partial);
      if (saved && saved._persistFailed) {
        delete saved._persistFailed;
        toast(t('toast.settingsSaveFailed'));
      }
      const i = queuedPartials.indexOf(partial);
      if (i >= 0) queuedPartials.splice(i, 1);
      setSettings({ ...saved });
      // A backend that does not know a key yet must not silently reset
      // it to the default; keys it returns (possibly clamped) win.
      for (const key of Object.keys(partial)) {
        if (settings[key] === undefined) settings[key] = partial[key];
      }
      for (const newer of queuedPartials) Object.assign(settings, newer);
      normalizeSettings();
      if (hooks.applySettingsToUi) hooks.applySettingsToUi();
    } catch (err) {
      const i = queuedPartials.indexOf(partial);
      if (i >= 0) queuedPartials.splice(i, 1);
      logEvent('save_settings_failed', err);
      toast(t('toast.settingsSaveFailed'));
    }
  };
  saveQueue = saveQueue.then(run, run);
  return saveQueue;
}
