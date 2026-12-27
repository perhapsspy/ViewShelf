/* Plugin notice bar + download, app auto-update, and archive
   conversion (split from culling.js v2.8.5). Notice priority:
   a running conversion/download/update owns the bar; async
   completions check owner identity before hiding or acting. */
// <imports>
import { currentLocale, t } from './i18n.js';
import { $, hooks, reader, settings, view } from './state.js';
import { saveSettings, toast } from './util.js';
// </imports>

/* RAW badge/develop entry only for actual RAW files: a JPEG
   page must never wear the RAW badge even if a stale page.raw
   flag rides along. */
const RAW_EXT_RE = /\.(cr2|cr3|crw|nef|nrw|arw|srf|sr2|dng|orf|rw2|rwl|pef|raf|srw|mrw|3fr|fff|iiq|x3f|erf|kdc|mos)$/i;
export function isRawSource(path) {
  return RAW_EXT_RE.test(String(path || ''));
}

/* ---------- plugin notice bar + download ---------- */
let pluginStatusCache = null;
export async function refreshPluginStatus() {
  try {
    pluginStatusCache = await window.viewer.pluginStatus();
  } catch {
    pluginStatusCache = [];
  }
  return pluginStatusCache;
}
export function pluginInstalled(kind) {
  return !!(pluginStatusCache || []).some(
    (s) => s.kind === kind && s.state === 'installed');
}
let noticeKind = null;
/* Notice lifetime bound to one file (v2.8.4): other file/list,
   or (convert) another page, hides it. Update is global. */
let noticeOwner = null; // {key, page} | null
function currentNoticeKey() {
  if (view !== 'reader' || !reader || !reader.item) return null;
  return `${reader.item.path}\0${reader.item.nestedEntry || ''}`;
}
export function syncNoticeLifecycle() {
  if (!noticeKind || !noticeOwner) return;
  const key = currentNoticeKey();
  if (key !== noticeOwner.key
      || (noticeKind === 'convert' && reader
        && reader.page !== noticeOwner.page)) {
    hidePluginNotice();
  }
}
let downloading = false;
let converting = false;
let updating = false;
/* Notice priority (v2.8.5): while a conversion / plugin
   download / update install is running in the notice bar, no
   other notice may overwrite it (progress + cancel would be
   lost). Async completions check owner identity before hiding
   or acting, so a late finish never stomps a newer notice or
   navigates away from where the user now is. */
function noticeBusy() {
  return converting || updating
    || (downloading && !!noticeKind);
}
export function noticeBusyForTest() { return noticeBusy(); }
export async function showPluginNotice(kind, { force = false } = {}) {
  if (noticeBusy() && noticeKind !== kind) return;
  const dismissed = kind === 'raw'
    ? settings.pluginNoticeRawDismissed : settings.pluginNoticePdfDismissed;
  if (dismissed && !force) return;
  // Installed plugin: no notice at all, whatever the caller thought.
  const statuses = await refreshPluginStatus();
  if (noticeBusy() && noticeKind !== kind) return; // busy meanwhile
  const status = (statuses || []).find((s) => s.kind === kind);
  if (status && status.state === 'installed'
      && status.detail !== 'restart_required') {
    if (!noticeBusy()) hidePluginNotice();
    return;
  }
  const broken = status && status.state !== 'missing'
    && status.state !== 'installed' ? status.state
    : status && status.detail === 'restart_required' ? 'installed' : null;
  const bar = $('pluginNotice');
  if (!bar) return;
  noticeKind = kind;
  noticeOwner = { key: currentNoticeKey(), page: reader ? reader.page : 0 };
  bar.replaceChildren();
  const text = document.createElement('span');
  text.className = 'plugin-notice-text';
  text.textContent = broken
    ? t('plugin.brokenNotice', { reason: t(`plugin.state.${broken}`) + (status.detail ? `, ${t(`plugin.detail.${status.detail}`)}` : '') })
    : t(kind === 'raw' ? 'plugin.rawNotice' : 'plugin.pdfNotice');
  const progress = document.createElement('span');
  progress.className = 'plugin-notice-progress dim hidden';
  progress.id = 'pluginNoticeProgress';
  const download = document.createElement('button');
  download.className = 'bar-btn primary-btn';
  download.id = 'pluginDownloadBtn';
  download.textContent = t(broken ? 'plugin.reinstall' : 'plugin.download');
  download.disabled = false;
  download.addEventListener('click', () => downloadPlugin(kind));
  const dismiss = document.createElement('button');
  dismiss.className = 'bar-btn';
  dismiss.textContent = t('plugin.dismiss');
  dismiss.addEventListener('click', () => {
    saveSettings(kind === 'raw'
      ? { pluginNoticeRawDismissed: true }
      : { pluginNoticePdfDismissed: true });
    if (kind === 'pdf' && hooks.clearPendingPdf) hooks.clearPendingPdf();
    hidePluginNotice();
  });
  const close = document.createElement('button');
  close.className = 'bar-btn';
  close.textContent = '✕';
  close.title = t('common.close');
  close.addEventListener('click', () => {
    if (kind === 'pdf' && hooks.clearPendingPdf) hooks.clearPendingPdf();
    hidePluginNotice();
  });
  bar.append(text, progress, download, dismiss, close);
  bar.classList.remove('hidden');
}
export function hidePluginNotice() {
  const bar = $('pluginNotice');
  if (bar) bar.classList.add('hidden');
  noticeKind = null;
  noticeOwner = null;
}
export function maybeShowRawNotice() {
  if (!reader || !reader.photoBook) return;
  const page = reader.pages[reader.page];
  if (!page || !page.raw || !isRawSource(page.source)) return;
  if (reader.rawPluginInstalled) return;
  showPluginNotice('raw');
}
const STAGE_KEYS = {
  manifest: 'plugin.stageManifest',
  download: 'plugin.stageDownload',
  verify: 'plugin.stageVerify',
  install: 'plugin.stageInstall',
  done: 'plugin.stageDone',
};
export async function downloadPlugin(kind) {
  if (downloading || converting || updating) return { ok: false };
  downloading = true;
  const ownerKind = noticeKind;
  const ownerKey = noticeOwner ? noticeOwner.key : null;
  const btn = $('pluginDownloadBtn');
  const progress = $('pluginNoticeProgress');
  if (btn) {
    btn.disabled = true;
    btn.textContent = t('plugin.downloading');
  }
  if (progress) progress.classList.remove('hidden');
  try {
    const res = await window.viewer.downloadPlugin(kind);
    if (res && res.ok) {
      await refreshPluginStatus();
      toast(t('plugin.installed'));
      // Only hide the bar if it is still this download's notice.
      if (noticeKind === ownerKind
          && (noticeOwner ? noticeOwner.key : null) === ownerKey) {
        hidePluginNotice();
      }
      if (reader && reader.photoBook && kind === 'raw') {
        reader.rawPluginInstalled = true;
        if (hooks.rerenderReader) hooks.rerenderReader();
      }
      if (kind === 'pdf' && hooks.retryPdfOpen) hooks.retryPdfOpen();
      if (hooks.syncPluginSettings) hooks.syncPluginSettings();
      return res;
    }
    const code = (res && res.errorKind) || 'plugin_install_failed';
    toast(t(`plugin.error.${code}`, {}, t('plugin.error.plugin_install_failed')));
    if (btn) {
      btn.disabled = false;
      btn.textContent = t('plugin.retry');
    }
    if (progress) {
      progress.textContent = t('plugin.manualHint');
      progress.classList.remove('hidden');
    }
    return res || { ok: false };
  } catch {
    toast(t('plugin.error.plugin_download_failed'));
    if (btn) {
      btn.disabled = false;
      btn.textContent = t('plugin.retry');
    }
    return { ok: false };
  } finally {
    downloading = false;
    const b = $('pluginDownloadBtn');
    if (b && b.disabled && b.textContent === t('plugin.downloading')) {
      b.disabled = false;
      b.textContent = t('plugin.retry');
    }
  }
}
export function initPluginProgress() {
  if (!window.viewer.onPluginProgress) return;
  window.viewer.onPluginProgress(({ kind, stage }) => {
    if (kind !== noticeKind && !downloading) return;
    const progress = $('pluginNoticeProgress');
    if (progress) {
      progress.textContent = t(STAGE_KEYS[stage] || 'plugin.downloading');
      progress.classList.remove('hidden');
    }
    const settingsProgress = $('pluginSettingsProgress');
    if (settingsProgress) {
      settingsProgress.textContent = t(STAGE_KEYS[stage] || 'plugin.downloading');
    }
  });
  refreshPluginStatus();
}

/* ---------- app auto-update ---------- */
let updateInfo = null;
let checkingUpdate = false;
export async function checkForUpdate({ quiet = false } = {}) {
  if (checkingUpdate) return updateInfo;
  checkingUpdate = true;
  try {
    updateInfo = await window.viewer.checkUpdate();
  } catch { updateInfo = null; }
  const stateEl = $('updateState');
  const dlBtn = $('updateDownloadBtn');
  if (updateInfo && updateInfo.available) {
    if (stateEl) stateEl.textContent = t('update.available', { version: updateInfo.latest });
    if (dlBtn) dlBtn.classList.remove('hidden');
    if (quiet) showUpdateNotice(updateInfo.latest);
  } else {
    if (stateEl) stateEl.textContent = updateInfo && !updateInfo.errorKind
      ? t('update.latest') : '';
    if (dlBtn) dlBtn.classList.add('hidden');
  }
  checkingUpdate = false;
  return updateInfo;
}
function showUpdateNotice(version) {
  if (noticeBusy()) return;
  const bar = $('pluginNotice');
  if (!bar) return;
  noticeKind = 'update';
  noticeOwner = null;
  bar.replaceChildren();
  const text = document.createElement('span');
  text.className = 'plugin-notice-text';
  text.textContent = t('update.available', { version });
  const btn = document.createElement('button');
  btn.className = 'bar-btn primary-btn';
  btn.id = 'pluginDownloadBtn';
  btn.textContent = t('update.install');
  btn.addEventListener('click', () => installUpdate());
  const close = document.createElement('button');
  close.className = 'bar-btn';
  close.textContent = '✕';
  close.addEventListener('click', hidePluginNotice);
  bar.append(text, btn, close);
  bar.classList.remove('hidden');
}
export async function installUpdate() {
  if (updating || converting || downloading) return;
  updating = true;
  const btn = $('pluginDownloadBtn') || $('updateDownloadBtn');
  if (btn) { btn.disabled = true; btn.textContent = t('plugin.downloading'); }
  try {
    const res = await window.viewer.downloadUpdate();
    if (!res || !res.ok) toast(t('update.failed'));
  } catch { toast(t('update.failed')); }
  updating = false;
  if (btn) { btn.disabled = false; btn.textContent = t('update.install'); }
}
export function initUpdateUi() {
  const checkBtn = $('updateCheckBtn');
  if (checkBtn) checkBtn.addEventListener('click', () => checkForUpdate());
  const dlBtn = $('updateDownloadBtn');
  if (dlBtn) dlBtn.addEventListener('click', () => installUpdate());
  // Re-check the setting when the timer fires, not when it is
  // armed: turning auto-check off within the first seconds (or
  // a settings load landing after init) must win.
  setTimeout(() => {
    if (settings.autoUpdateCheck !== false) {
      checkForUpdate({ quiet: true });
    }
  }, 3000);
}

/* ---------- streaming-unfriendly conversion ---------- */
/* Convert replaces the original (v2.8.4); menu entry stays
   available after "다시 보지 않기". */
export function syncConvertMenuBtn() {
  const btn = $('menuConvertBtn');
  if (!btn) return;
  // Single plain archives only (v2.8.5): chapter/nested/
  // container items are virtual slices, converting one would
  // replace the whole outer file with the slice.
  const kind = reader && reader.item ? reader.item.kind : '';
  const show = view === 'reader' && kind === 'archive'
    && !reader.item.nestedEntry && !reader.item.entryPrefix;
  btn.classList.toggle('hidden', !show);
}
export async function runConvert() {
  if (converting || downloading || updating || !reader || !reader.item) return;
  const original = reader.item;
  if (original.kind !== 'archive' || original.nestedEntry
      || original.entryPrefix) {
    toast(t('convert.error.convert_unsupported_kind'));
    return;
  }
  const ownerKey = currentNoticeKey();
  const ownerPage = reader.page;
  // Confirmation first (v2.8.5): replacement is destructive.
  // The preview counts non-image entries that would be dropped
  // and whether a password would be stripped; refusals
  // (duplicate names, ZIP64 limits) surface here, before the
  // user is asked to approve anything.
  let preview = null;
  try {
    preview = window.viewer.convertPreview
      ? await window.viewer.convertPreview(original) : null;
  } catch { preview = null; }
  if (!preview || !preview.ok) {
    const code = (preview && preview.errorKind) || 'convert_failed';
    toast(t(`convert.error.${code}`, {}, t('convert.failed')));
    return;
  }
  // The user may have moved while the preview ran.
  if (currentNoticeKey() !== ownerKey || !reader
      || reader.page !== ownerPage) return;
  const lines = [t('convert.confirmReplace')];
  if (preview.nonImageCount > 0) {
    lines.push(t('convert.confirmNonImage', { n: preview.nonImageCount }));
  } else {
    lines.push(t('convert.confirmImagesOnly'));
  }
  lines.push(t(preview.encrypted
    ? 'convert.confirmPassword' : 'convert.confirmPasswordMaybe'));
  const confirmed = hooks.confirmPrompt
    ? await hooks.confirmPrompt({
      title: t('convert.confirmTitle'),
      lines,
      confirmLabel: t('convert.action'),
      danger: true,
    }) : false;
  if (!confirmed) return;
  if (converting || currentNoticeKey() !== ownerKey) return;
  converting = true;
  const bar = $('pluginNotice');
  let progress = null;
  if (bar) {
    noticeKind = 'convert';
    noticeOwner = { key: ownerKey, page: ownerPage };
    bar.replaceChildren();
    const text = document.createElement('span');
    text.className = 'plugin-notice-text';
    text.textContent = t('convert.action') + '…';
    progress = document.createElement('span');
    progress.className = 'plugin-notice-progress dim';
    progress.id = 'convertProgress';
    progress.textContent = '0%';
    const cancel = document.createElement('button');
    cancel.className = 'bar-btn';
    cancel.textContent = t('common.cancel');
    cancel.addEventListener('click', () => window.viewer.cancelConvert());
    bar.append(text, progress, cancel);
    bar.classList.remove('hidden');
  }
  try {
    const res = await window.viewer.convertArchive(original).catch(() => null);
    const stillHere = currentNoticeKey() === ownerKey
      && reader && reader.page === ownerPage;
    if (noticeKind === 'convert' && noticeOwner
        && noticeOwner.key === ownerKey) {
      hidePluginNotice();
    }
    if (res && res.ok) {
      toast(t('convert.done', {
        before: ComicCore.formatBytes(res.beforeBytes, currentLocale()),
        after: ComicCore.formatBytes(res.afterBytes, currentLocale()),
      }));
      // Auto-open the converted file only when the user is
      // still exactly where conversion started.
      if (stillHere && hooks.resolveTarget) hooks.resolveTarget(res.path);
    } else {
      const code = (res && res.errorKind) || 'convert_failed';
      toast(t(`convert.error.${code}`, {}, t('convert.failed')));
    }
  } finally {
    converting = false;
  }
}
export function maybeShowConvertNotice(data) {
  if (!data || !data.convertSuggestion || !reader) return;
  if (noticeBusy()) return;
  if (!reader.item || reader.item.kind !== 'archive'
      || reader.item.nestedEntry || reader.item.entryPrefix) return;
  const dismissed = settings.convertDismissedPaths || [];
  if (dismissed.includes(reader.item.path)) return;
  const bar = $('pluginNotice');
  if (!bar) return;
  noticeKind = 'convert';
  noticeOwner = { key: currentNoticeKey(), page: reader.page };
  bar.replaceChildren();
  const text = document.createElement('span');
  text.className = 'plugin-notice-text';
  text.textContent = t('convert.notice');
  const btn = document.createElement('button');
  btn.className = 'bar-btn primary-btn';
  btn.textContent = t('convert.action');
  btn.addEventListener('click', () => runConvert());
  const dismiss = document.createElement('button');
  dismiss.className = 'bar-btn';
  dismiss.textContent = t('plugin.dismiss');
  dismiss.addEventListener('click', () => {
    const paths = [...(settings.convertDismissedPaths || []), reader.item.path].slice(-200);
    saveSettings({ convertDismissedPaths: paths });
    hidePluginNotice();
  });
  const close = document.createElement('button');
  close.className = 'bar-btn';
  close.textContent = '✕';
  close.addEventListener('click', hidePluginNotice);
  bar.append(text, btn, dismiss, close);
  bar.classList.remove('hidden');
}
export function initConvertProgress() {
  if (!window.viewer.onConvertProgress) return;
  window.viewer.onConvertProgress(({ percent }) => {
    const el = $('convertProgress');
    if (el) el.textContent = `${percent}%`;
  });
}
