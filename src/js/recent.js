/* Recent folders (v2.7.0): start-screen shortcuts to the last
   folders opened, capped, prunable, clearable, and disableable
   in settings (disabling erases the list). Stored in settings;
   paths only, never file contents. */
// <imports>
import { t } from './i18n.js';
import { $, hooks, library, settings } from './state.js';
import { saveSettings, toast } from './util.js';
// </imports>
export const RECENT_CAP = 12;

export function recentFolders() {
  return Array.isArray(settings.recentFolders)
    ? settings.recentFolders.filter((p) => typeof p === 'string' && p)
    : [];
}
function samePath(a, b) {
  return a.replace(/[\\/]+$/, '').toLowerCase()
    === b.replace(/[\\/]+$/, '').toLowerCase();
}
export function recordRecentFolder(dir) {
  if (settings.recentFoldersEnabled === false || !dir) return;
  const next = [dir, ...recentFolders().filter((p) => !samePath(p, dir))]
    .slice(0, RECENT_CAP);
  if (JSON.stringify(next) === JSON.stringify(recentFolders())) return;
  saveSettings({ recentFolders: next }).catch(() => {});
}
export async function clearRecentFolders() {
  await saveSettings({ recentFolders: [] });
  renderRecentFolders();
}
async function removeRecentFolder(dir) {
  await saveSettings({
    recentFolders: recentFolders().filter((p) => !samePath(p, dir)),
  });
  renderRecentFolders();
}
/* Prune folders that no longer exist. Network paths (UNC) are
   kept even when unreachable: a NAS being off must not erase
   the list. Runs once per start-screen render, async. */
let pruneInFlight = false;
async function pruneMissing() {
  if (pruneInFlight || !window.viewer.pathsExist) return;
  const local = recentFolders().filter((p) => !p.startsWith('\\\\'));
  if (!local.length) return;
  pruneInFlight = true;
  try {
    const exists = await window.viewer.pathsExist(local);
    const gone = new Set(local.filter((_, i) => !exists[i]));
    if (gone.size) {
      await saveSettings({
        recentFolders: recentFolders().filter((p) => !gone.has(p)),
      });
      renderRecentFolders();
    }
  } catch { /* keep list on error */ } finally {
    pruneInFlight = false;
  }
}
export function renderRecentFolders() {
  const box = $('recentFolders');
  if (!box) return;
  const show = settings.recentFoldersEnabled !== false
    && !library.path && recentFolders().length > 0;
  box.classList.toggle('hidden', !show);
  if (!show) return;
  box.replaceChildren();
  const head = document.createElement('div');
  head.className = 'recent-head';
  const title = document.createElement('span');
  title.textContent = t('recent.title');
  const actions = document.createElement('span');
  actions.className = 'recent-head-actions';
  const clear = document.createElement('button');
  clear.type = 'button';
  clear.className = 'bar-btn';
  clear.textContent = t('recent.clearAll');
  clear.title = t('settings.clearRecent');
  clear.addEventListener('click', () => clearRecentFolders());
  const disable = document.createElement('button');
  disable.type = 'button';
  disable.className = 'bar-btn';
  disable.textContent = t('recent.disableSave');
  disable.title = t('recent.disableRecentTitle');
  disable.addEventListener('click', async () => {
    const ok = hooks.confirmPrompt ? await hooks.confirmPrompt({
      title: t('recent.disableRecentTitle'),
      lines: [t('recent.disableRecentBody')],
      confirmLabel: t('recent.disableConfirm'),
      danger: true,
    }) : false;
    if (!ok) return;
    await saveSettings({ recentFoldersEnabled: false, recentFolders: [] });
    toast(t('toast.recentOff'));
    renderRecentFolders();
  });
  actions.append(clear, disable);
  head.append(title, actions);
  box.appendChild(head);
  for (const dir of recentFolders()) {
    const row = document.createElement('div');
    row.className = 'recent-row';
    const open = document.createElement('button');
    open.type = 'button';
    open.className = 'recent-open';
    open.title = dir;
    const name = dir.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || dir;
    const nameEl = document.createElement('span');
    nameEl.textContent = `📁 ${name}`;
    const pathEl = document.createElement('span');
    pathEl.className = 'dim recent-path';
    pathEl.textContent = dir;
    open.append(nameEl, pathEl);
    open.addEventListener('click', () => {
      if (hooks.openLibrary) hooks.openLibrary(dir, { restore: true });
    });
    const remove = document.createElement('button');
    remove.type = 'button';
    remove.className = 'bar-btn recent-remove';
    remove.textContent = '×';
    remove.title = t('recent.remove');
    remove.setAttribute('aria-label', t('recent.remove'));
    remove.addEventListener('click', () => removeRecentFolder(dir));
    row.append(open, remove);
    box.appendChild(row);
  }
  pruneMissing();
}
