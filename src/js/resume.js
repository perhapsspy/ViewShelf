/* Per-book progress (absorbs the old single resume slot): every
   book keeps its own position, LRU-capped by progressCap. Each
   saved book shows a thin progress bar under its cover, opening
   it resumes at the saved page, reaching the last page deletes
   the record, and the start screen lists recently read books
   as a cover strip on the start screen. renderResumeBar keeps its
   name/exports for existing callers. */
// <imports>
import { formatNumber, t } from './i18n.js';
import { $, els, hooks, library, progressSlots, reader, resumeSlot, setProgressSlots, setResumeSlot, settings, view } from './state.js';
import { parseTagsEnabled, saveSettings, toast } from './util.js';
import { coverBackendGen } from './covers.js';
// </imports>

/* Does this library item correspond to the saved slot? Exact id
   first; otherwise same path + nested entry, so a chapter resume
   still marks its parent archive cell (and a folder-book resume
   marks the folder cell). Two different chapters of one archive
   (both ids carry a '#…' suffix) never match each other. */
function slotMatchesItem(slot, item) {
  if (!slot || !slot.item || !item) return false;
  const saved = slot.item;
  if (item.id && saved.id && item.id === saved.id) return true;
  if (!item.path || !saved.path || item.path !== saved.path) return false;
  if ((item.nestedEntry || null) !== (saved.nestedEntry || null)) return false;
  const itemSuffixed = String(item.id || '').includes('#');
  const savedSuffixed = String(saved.id || '').includes('#');
  if (itemSuffixed && savedSuffixed) return false;
  return true;
}
export function resumeSlotForItem(item) {
  if (!settings.resumeEnabled || !item) return null;
  return progressSlots.find((slot) => slotMatchesItem(slot, item)) || null;
}
export function progressKeyForItem(item) {
  if (!item) return '';
  if (item.id) return item.id;
  return item.nestedEntry ? `${item.path}#${item.nestedEntry}` : (item.path || '');
}
/* Progress for a cell: {page,total,ratio,label} or null. Total
   comes from the slot (saved as reader.pages.length); fallbackTotal
   (item.pageCount / session-known count) covers older slots.
   Without any total the bar still shows, ratio 0 — the label then
   carries the page only. */
export function resumeProgressFor(item, fallbackTotal = null) {
  const slot = resumeSlotForItem(item);
  if (!slot) return null;
  const page = Math.max(0, slot.page || 0);
  const total = slot.pageCount || fallbackTotal || item.pageCount || 0;
  const ratio = total > 0
    ? Math.min(1, Math.max(0,
      (page + (slot.scrollRatio ? slot.scrollRatio : 1)) / total)) : 0;
  return {
    page,
    total,
    ratio,
    label: t('resume.label', {
      name: slot.displayName || '',
      page: formatNumber(page + 1),
      total: total ? ` / ${formatNumber(total)}` : '',
    }),
  };
}
export function createResumeProgressEl(progress) {
  const bar = document.createElement('div');
  bar.className = 'resume-progress';
  bar.title = progress.label;
  bar.setAttribute('role', 'progressbar');
  bar.setAttribute('aria-label', progress.label);
  bar.setAttribute('aria-valuemin', '0');
  bar.setAttribute('aria-valuemax', '100');
  bar.setAttribute('aria-valuenow', String(Math.round(progress.ratio * 100)));
  // Inline fallback until styles.css gains .resume-progress
  // (cover is position:relative, set by library-cell/refresh).
  bar.style.position = 'absolute';
  bar.style.left = '0';
  bar.style.right = '0';
  bar.style.bottom = '0';
  bar.style.height = '4px';
  bar.style.background = 'rgba(255, 255, 255, 0.25)';
  const fill = document.createElement('div');
  fill.className = 'resume-progress-fill';
  fill.style.height = '100%';
  fill.style.background = 'var(--accent)';
  fill.style.width = `${Math.round(progress.ratio * 1000) / 10}%`;
  bar.appendChild(fill);
  return bar;
}
/* Sync progress bars on already-rendered cells (slot loaded,
   cleared, or toggled while the library is on screen). Cells
   created later get their bar from library-cell.js. */
function refreshResumeProgressBars() {
  const grid = els.grid;
  if (!grid || !grid.children) return;
  for (const el of grid.children) {
    if (!el._item || !el.querySelector) continue;
    const cover = el.querySelector('.cover');
    if (!cover) continue;
    const progress = resumeProgressFor(el._item);
    const existing = cover.querySelector
      ? cover.querySelector('.resume-progress') : null;
    if (progress && !existing) {
      cover.style.position = 'relative';
      cover.appendChild(createResumeProgressEl(progress));
      el.classList.add('has-resume');
    } else if (progress && existing) {
      const fresh = createResumeProgressEl(progress);
      existing.title = fresh.title;
      existing.setAttribute('aria-label', fresh.getAttribute('aria-label'));
      existing.setAttribute('aria-valuenow',
        fresh.getAttribute('aria-valuenow'));
      const fill = existing.querySelector('.resume-progress-fill');
      if (fill) fill.style.width = fresh.children[0].style.width;
    } else if (!progress && existing) {
      existing.remove();
      el.classList.remove('has-resume');
    }
  }
}

/* ---------- per-book progress ---------- */
/* "보던 것" cover strip on the start screen. Click opens at the
   saved position; × deletes that progress record. Hidden when
   empty (no empty section). */
const recentCoverMemo = new Map(); // item id -> url, bounded
let recentStripSignature = '';
export function renderRecentBooks() {
  const box = $('recentBooks');
  if (!box) return;
  // Only the visible start screen pays for cover IPC: reading a
  // book saves progress constantly and must not re-render (and
  // re-fetch up to 12 covers) behind the reader.
  const startVisible = view === 'library' && !library.path
    && els.libraryEmpty && !els.libraryEmpty.classList.contains('hidden');
  if (!startVisible) { recentStripSignature = ''; return; }
  const slots = settings.resumeEnabled ? progressSlots.slice(0, 12) : [];
  const signature = slots.map((s) => `${progressKeyForItem(s.item)}:${s.page}`).join('|');
  if (signature && signature === recentStripSignature && box.children.length) return;
  recentStripSignature = signature;
  box.replaceChildren();
  box.classList.toggle('hidden', slots.length === 0);
  if (!slots.length) return;
  const head = document.createElement('div');
  head.className = 'recent-head';
  const title = document.createElement('span');
  title.textContent = t('recent.booksTitle');
  const actions = document.createElement('span');
  actions.className = 'recent-head-actions';
  const clearAll = document.createElement('button');
  clearAll.type = 'button';
  clearAll.className = 'bar-btn';
  clearAll.textContent = t('recent.clearAll');
  clearAll.title = t('settings.clearResume');
  clearAll.addEventListener('click', async () => {
    await clearResumeSlot();
    toast(t('toast.resumeCleared'));
  });
  const disable = document.createElement('button');
  disable.type = 'button';
  disable.className = 'bar-btn';
  disable.textContent = t('recent.disableSave');
  disable.title = t('recent.disableResumeTitle');
  disable.addEventListener('click', async () => {
    const ok = hooks.confirmPrompt ? await hooks.confirmPrompt({
      title: t('recent.disableResumeTitle'),
      lines: [t('recent.disableResumeBody')],
      confirmLabel: t('recent.disableConfirm'),
      danger: true,
    }) : false;
    if (!ok) return;
    await saveSettings({ resumeEnabled: false });
    await clearResumeSlot();
    toast(t('toast.resumeOff'));
  });
  actions.append(clearAll, disable);
  head.append(title, actions);
  box.appendChild(head);
  const strip = document.createElement('div');
  strip.className = 'recent-strip';
  for (const slot of slots) {
    const card = document.createElement('div');
    card.className = 'recent-card';
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'recent-card-open';
    const total = slot.pageCount || 0;
    const label = `${slot.displayName || ''} · ${formatNumber((slot.page || 0) + 1)}${total ? ` / ${formatNumber(total)}` : ''}`;
    btn.title = label;
    btn.setAttribute('aria-label', label);
    const cover = document.createElement('span');
    cover.className = 'recent-cover';
    cover.textContent = '📖';
    const img = document.createElement('img');
    img.alt = '';
    img.draggable = false;
    img.className = 'hidden';
    cover.appendChild(img);
    const memoUrl = slot.item && recentCoverMemo.get(slot.item.id);
    if (memoUrl) {
      img.src = memoUrl;
      img.classList.remove('hidden');
      cover.classList.add('has-cover');
    } else if (window.viewer.getCover && slot.item) {
      window.viewer.getCover(slot.item, coverBackendGen, 'preview')
        .then((res) => {
          if (res && res.url) {
            if (recentCoverMemo.size >= 24) {
              recentCoverMemo.delete(recentCoverMemo.keys().next().value);
            }
            recentCoverMemo.set(slot.item.id, res.url);
            if (img.isConnected) {
              img.src = res.url;
              img.classList.remove('hidden');
              cover.classList.add('has-cover');
            }
          }
        })
        .catch(() => { /* placeholder stays */ });
    }
    const ratio = total > 0
      ? Math.min(1, Math.max(0, ((slot.page || 0) + 1) / total)) : 0;
    const bar = document.createElement('span');
    bar.className = 'recent-progress';
    const fill = document.createElement('span');
    fill.style.width = `${Math.round(ratio * 1000) / 10}%`;
    bar.appendChild(fill);
    cover.appendChild(bar);
    const name = document.createElement('span');
    name.className = 'recent-card-name';
    name.textContent = slot.displayName || '';
    btn.append(cover, name);
    btn.addEventListener('click', () => {
      if (hooks.openReaderBook) {
        hooks.openReaderBook(slot.item, [slot.item], 0, slot.parentPath || '',
          slot.page || 0);
      }
    });
    const remove = document.createElement('button');
    remove.type = 'button';
    remove.className = 'bar-btn recent-card-remove';
    remove.textContent = '×';
    remove.title = t('recent.remove');
    remove.setAttribute('aria-label', t('recent.remove'));
    remove.addEventListener('click', () => {
      const key = progressKeyForItem(slot.item);
      setProgressSlots(progressSlots.filter(
        (s) => progressKeyForItem(s.item) !== key));
      renderResumeBar();
      if (window.viewer.deleteProgress) {
        window.viewer.deleteProgress(key).catch(() => {});
      }
    });
    card.append(btn, remove);
    strip.appendChild(card);
  }
  box.appendChild(strip);
}
export function renderResumeBar() {
  const slot = settings.resumeEnabled ? resumeSlot : null;
  // The top-bar chip is gone (v2.5.0). If the old markup is still
  // present it stays hidden; integration removes it from index.html
  // (and resumeBar/resumeText from state.js els).
  if (els.resumeBar) els.resumeBar.classList.add('hidden');
  const status = $('resumeStatusText');
  if (status) {
    status.textContent = slot
      ? `${t('resume.status', {
        name: slot.displayName || '',
        page: formatNumber((slot.page || 0) + 1),
      })} · ${t('resume.count', { n: formatNumber(progressSlots.length) })}`
      : t('resume.none');
  }
  refreshResumeProgressBars();
  renderRecentBooks();
}
export async function loadResumeSlot() {
  try {
    const list = window.viewer.getProgressList
      ? await window.viewer.getProgressList()
      : [await window.viewer.getResume()].filter(Boolean);
    setProgressSlots(Array.isArray(list) ? list : []);
  } catch {
    setProgressSlots([]);
  }
  renderResumeBar();
}
export async function clearResumeSlot() {
  setProgressSlots([]);
  renderResumeBar();
  try { await window.viewer.clearResume(); } catch { /* already gone */ }
}
let resumeSaveTimer = null;
let resumeSavedKey = '';
function resumePayload() {
  if (!reader || !reader.item || !settings.resumeEnabled) return null;
  if ((settings.progressCap ?? 200) <= 0) return null;
  return {
    item: reader.item,
    parentPath: reader.parentPath || null,
    page: reader.page,
    pageCount: reader.pages.length,
    scrollRatio: reader.mode === 'text' ? (reader.scrollRatio || 0) : 0,
    displayName: ComicCore.itemDisplayName(reader.item, parseTagsEnabled()),
  };
}
export function saveResumeNow() {
  const payload = resumePayload();
  if (!payload) return;
  const key = `${payload.item.id}|${payload.page}|${Math.round((payload.scrollRatio || 0) * 20)}`;
  if (key === resumeSavedKey) return;
  resumeSavedKey = key;
  const slotKey = progressKeyForItem(payload.item);
  // Last page reached = finished: drop the record instead of
  // saving a position at the very end. Text books also need the
  // scroll at the end of the last chapter.
  const atLastPage = payload.pageCount > 0
    && payload.page >= payload.pageCount - 1
    && (reader.mode !== 'text' || (payload.scrollRatio || 0) >= 0.98);
  if (atLastPage) {
    setProgressSlots(progressSlots.filter(
      (slot) => progressKeyForItem(slot.item) !== slotKey));
    renderResumeBar();
    if (window.viewer.deleteProgress) {
      window.viewer.deleteProgress(slotKey).catch(() => {});
    }
    return;
  }
  const cap = Math.min(1000, Math.max(0, settings.progressCap ?? 200));
  setProgressSlots([
    { ...payload, savedAt: Date.now() },
    ...progressSlots.filter(
      (slot) => progressKeyForItem(slot.item) !== slotKey),
  ].slice(0, cap));
  renderResumeBar();
  window.viewer.saveResume(payload).catch(() => {});
}
export function scheduleResumeSave() {
  if (!settings.resumeEnabled || (settings.progressCap ?? 200) <= 0) return;
  clearTimeout(resumeSaveTimer);
  resumeSaveTimer = setTimeout(saveResumeNow, 600);
}
