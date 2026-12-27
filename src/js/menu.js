/* Floating hybrid menu + fullscreen-only cursor auto-hide.
   Also owns the library item context-menu additions (v2.5.0):
   open-from-start, archive contents, reveal fallback. The base
   menu (open/rename/delete/reveal) is built by delete.js. */
// <imports>
import { closeContextMenu } from './delete.js';
import { currentLocale, formatNumber, t } from './i18n.js';
import { resumeSlotForItem } from './resume.js';
import {
  $, els, isFullscreen, multiSelectedIds, setIsFullscreen, settings, view,
} from './state.js';
import { friendlyError, parseTagsEnabled, saveSettings, toast } from './util.js';
// </imports>

let uiTimer = null;
/* ---------- floating UI (hybrid menu) ----------
   Hidden by default. Revealed by the top/bottom edge strips, Tab, or
   pinned. Pointer resting on a bar keeps it; leaving hides after
   1.2s, no input at all after 2.4s. Scrolling / page turns hide it
   immediately (callers invoke hideUi). Pinned = no auto-hide, but a
   manual toggle (Tab / edge click) still hides. */
export let uiPointerOnBar = false;
/* Cursor auto-hide: fullscreen + idle only, fully decoupled from the
   menu. (Regression: body.ui-hidden had cursor:none, so hiding the
   menu in a window made the pointer vanish while reading.) */
export let cursorTimer = null;
export function pokeCursor() {
  document.body.classList.remove('cursor-hidden');
  clearTimeout(cursorTimer);
  if (!isFullscreen) return;
  cursorTimer = setTimeout(() => {
    if (isFullscreen && view === 'reader'
        && els.settingsPanel.classList.contains('hidden')
        && els.thumbDrawer.classList.contains('hidden')) {
      document.body.classList.add('cursor-hidden');
    }
  }, 3000);
}
document.addEventListener('mousemove', pokeCursor, { passive: true });
document.addEventListener('pointerdown', pokeCursor, { passive: true });
export function syncFullscreenUi() {
  document.body.classList.toggle('fullscreen', isFullscreen);
  for (const id of ['fullscreenBtn', 'libFullscreenBtn']) {
    const btn = $(id);
    if (btn) btn.setAttribute('aria-pressed', isFullscreen ? 'true' : 'false');
  }
}
if (window.viewer.onFullscreenChanged) {
  window.viewer.onFullscreenChanged((fs) => {
    const was = isFullscreen;
    setIsFullscreen(!!fs);
    syncFullscreenUi();
    pokeCursor();
    // Entering fullscreen: say how to get out, every time. The
    // reader bars auto-hide and the library has no edge menu, so
    // without this the exit keys are undiscoverable.
    if (fs && !was) toast(t('fullscreen.entered'));
  });
}
/* Hidden bars are inert + visibility:hidden (v2.8.5): keyboard
   focus and screen readers must not reach invisible controls. */
export function syncBarInert() {
  const hidden = view === 'reader'
    && !document.body.classList.contains('ui-visible');
  for (const bar of document.querySelectorAll('.floating-bar')) {
    if ('inert' in bar) bar.inert = hidden;
    bar.setAttribute('aria-hidden', hidden ? 'true' : 'false');
  }
}
/* Auto-hide exceptions: an open bar menu or keyboard focus
   inside a bar keeps the bars up. */
function uiAutoHideBlocked() {
  if (document.querySelector('.bar-menu:not(.hidden)')) return true;
  const ae = document.activeElement;
  return !!(ae && ae !== document.body && ae.closest
    && ae.closest('.floating-bar'));
}
export function showUi() {
  pokeCursor();
  document.body.classList.add('ui-visible');
  document.body.classList.remove('ui-hidden');
  syncBarInert();
  clearTimeout(uiTimer);
  if (!settings.menuPinned && !uiPointerOnBar) {
    uiTimer = setTimeout(() => hideUi(), 2400);
  }
}
export function hideUi(force = false) {
  if (view !== 'reader') return;
  if (settings.menuPinned && !force) return;
  if (!force && uiAutoHideBlocked()) return;
  if (!els.settingsPanel.classList.contains('hidden')) return;
  if (!els.thumbDrawer.classList.contains('hidden')) return;
  clearTimeout(uiTimer);
  document.body.classList.remove('ui-visible');
  document.body.classList.add('ui-hidden');
  syncBarInert();
}
export function toggleUi() {
  if (document.body.classList.contains('ui-visible')) hideUi(true);
  else showUi();
}
for (const edge of [els.edgeTop, els.edgeBottom]) {
  edge.addEventListener('mouseenter', () => { if (view === 'reader') showUi(); });
}
for (const bar of document.querySelectorAll('.floating-bar')) {
  bar.addEventListener('mouseenter', () => {
    uiPointerOnBar = true;
    clearTimeout(uiTimer);
    document.body.classList.add('ui-visible');
    document.body.classList.remove('ui-hidden');
    syncBarInert();
  });
  bar.addEventListener('mouseleave', () => {
    uiPointerOnBar = false;
    clearTimeout(uiTimer);
    if (!settings.menuPinned) uiTimer = setTimeout(() => hideUi(), 1200);
  });
}
/* Edge click toggles. Once the menu is shown the bar covers the edge
   strip, so the click lands on the bar background instead: treat a
   click within 56px of the top/bottom edge on a non-interactive
   target as the edge click. Buttons/slider keep their own behavior. */
els.readerView.addEventListener('click', (e) => {
  if (view !== 'reader') return;
  const nearEdge = e.clientY <= 56 || e.clientY >= window.innerHeight - 56;
  if (!nearEdge) return;
  if (e.target.closest('button, input, select, a')) return;
  if (!e.target.closest('.edge-zone, .floating-bar')) return;
  if (!els.settingsPanel.classList.contains('hidden')) return;
  if (!els.thumbDrawer.classList.contains('hidden')) return;
  toggleUi();
});
syncBarInert();
els.pinBtn.addEventListener('click', () => {
  saveSettings({ menuPinned: !settings.menuPinned }).then(showUi);
  showUi();
});

/* ---------- library item context menu additions (v2.5.0) ----------
   delete.js builds #itemContextMenu (open / rename / delete /
   reveal-in-explorer). augmentItemContextMenu runs right after
   it (called from library-cell) and inserts the entries below
   without duplicating ones already present. If the base menu
   never ran (hook unwired), a minimal menu is built here. */
function contextMenuButton(label, action) {
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = 'context-menu-item';
  btn.textContent = label;
  btn.title = label;
  btn.addEventListener('click', () => {
    // delete.js owns the open flag; hiding the element alone
    // would leave isContextMenuOpen() true for the next Escape.
    closeContextMenu();
    action();
  });
  return btn;
}
async function revealItem(item) {
  try {
    const ok = await window.viewer.revealInExplorer(item.path);
    if (ok === false) toast(t('menu.revealFailed'));
  } catch { toast(t('menu.revealFailed')); }
}
export function augmentItemContextMenu(item, event, actions = {}) {
  const menu = $('itemContextMenu');
  if (!menu || !item) return;
  const open = actions.open;
  // Multi-selection menus act on the whole selection (delete.js);
  // single-item entries would mislead there.
  if (multiSelectedIds.size > 1 && multiSelectedIds.has(item.id)) return;
  const labels = [...(menu.children || [])]
    .map((el) => el.textContent);
  const slot = resumeSlotForItem(item);
  const additions = [];
  if (open && slot && (slot.page || 0) > 0 && item.kind !== 'container') {
    additions.push({
      at: 1, // right after "열기" (which now resumes)
      btn: contextMenuButton(
        t('menu.openFromStart'),
        () => open(item, { fromStart: true })),
    });
  }
  // Archive contents: plain archives and chapter items (path is
  // the archive). Nested archives are excluded — the backend
  // command takes only a path, so it would list the OUTER archive;
  // it needs a nestedEntry parameter to support those.
  if (item.kind === 'video' && open) {
    additions.push({
      at: 0,
      btn: contextMenuButton(t('video.play'), () => open(item)),
    });
  }
  if (item.path && (item.kind === 'archive'
      || item.kind === 'archive-chapter')) {
    additions.push({
      beforeLabel: t('menu.reveal'),
      btn: contextMenuButton(
        t('menu.archiveContents'),
        () => openArchiveContents(item)),
    });
  }
  // Reveal already ships in delete.js (menu.reveal ->
  // reveal_in_explorer); only add it if that entry is absent.
  if (item.path && !labels.includes(t('menu.reveal'))) {
    additions.push({
      btn: contextMenuButton(t('menu.reveal'), () => revealItem(item)),
    });
  }
  if (!additions.length) return;
  if (menu.classList.contains('hidden') && !(menu.children || []).length) {
    // Base menu did not run: minimal fallback menu.
    if (open) {
      menu.appendChild(contextMenuButton(
        t('menu.open'), () => open(item)));
    }
    for (const { btn } of additions) menu.appendChild(btn);
    menu.classList.remove('hidden');
    const x = event ? event.clientX : 0;
    const y = event ? event.clientY : 0;
    menu.style.left = `${Math.max(4, Math.min(x, window.innerWidth - 240))}px`;
    menu.style.top = `${Math.max(4, Math.min(y, window.innerHeight - 200))}px`;
    return;
  }
  for (const addition of additions) {
    const children = [...(menu.children || [])];
    let ref = null;
    if (addition.beforeLabel) {
      ref = children.find((el) => el.textContent === addition.beforeLabel)
        || null;
    } else if (addition.at !== undefined) {
      ref = children[addition.at] || null;
    }
    menu.insertBefore(addition.btn, ref);
  }
  // Extra entries can push the menu past the bottom edge; the base
  // positioning only reserved room for its own entries.
  const height = menu.offsetHeight || 0;
  const top = parseFloat(menu.style.top) || 0;
  if (height && top + height > window.innerHeight - 4) {
    menu.style.top = `${Math.max(4, window.innerHeight - height - 4)}px`;
  }
}

/* ---------- archive contents dialog ----------
   Built once, lazily, here (#archiveEntriesOverlay >
   .password-box.archive-entries-box); styles.css themes it.
   Backend: list_archive_entries(path) via bridge
   listArchiveEntries. Entry field spellings are normalized
   defensively below (name|path, size|bytes, isDir|is_dir|dir|folder). */
const ARCHIVE_ENTRIES_RENDER_CAP = 5000;
let archiveEntriesToken = 0;
let archiveEntriesOpen = false;
function ensureArchiveEntriesDialog() {
  let overlay = $('archiveEntriesOverlay');
  if (overlay && $('archiveEntriesList')) return overlay;
  overlay = document.createElement('div');
  overlay.id = 'archiveEntriesOverlay';
  overlay.className = 'hidden';
  const box = document.createElement('div');
  box.className = 'password-box archive-entries-box';
  box.style.width = 'min(640px, 92vw)';
  box.style.maxHeight = '86vh';
  const title = document.createElement('h2');
  title.id = 'archiveEntriesTitle';
  const summary = document.createElement('p');
  summary.id = 'archiveEntriesSummary';
  summary.className = 'dim';
  const list = document.createElement('div');
  list.id = 'archiveEntriesList';
  list.style.overflowY = 'auto';
  list.style.fontSize = '13px';
  const actions = document.createElement('div');
  actions.className = 'password-actions';
  const closeBtn = document.createElement('button');
  closeBtn.id = 'archiveEntriesCloseBtn';
  closeBtn.className = 'bar-btn';
  closeBtn.textContent = t('common.close');
  closeBtn.title = closeBtn.textContent;
  actions.appendChild(closeBtn);
  box.append(title, summary, list, actions);
  overlay.appendChild(box);
  document.body.appendChild(overlay);
  closeBtn._archiveWired = true;
  closeBtn.addEventListener('click', closeArchiveContents);
  overlay.addEventListener('click', (e) => {
    if (e.target === overlay) closeArchiveContents();
  });
  return overlay;
}
function closeArchiveContents() {
  archiveEntriesOpen = false;
  archiveEntriesToken += 1; // in-flight listing result is dropped
  const overlay = $('archiveEntriesOverlay');
  if (overlay) overlay.classList.add('hidden');
}
document.addEventListener('keydown', (e) => {
  if (!archiveEntriesOpen) return;
  if (e.key === 'Escape') {
    e.preventDefault();
    e.stopPropagation();
    closeArchiveContents();
  }
}, true);
function normalizeArchiveEntry(entry) {
  if (Array.isArray(entry)) {
    return { name: String(entry[0] ?? ''), size: entry[1], isDir: !!entry[2] };
  }
  const e = entry || {};
  return {
    name: String(e.name ?? e.path ?? e.entry ?? ''),
    size: e.size ?? e.bytes ?? e.length ?? null,
    isDir: !!(e.isDir ?? e.is_dir ?? e.dir ?? e.folder ?? e.isFolder),
    isSymlink: !!(e.isSymlink ?? e.is_symlink),
  };
}
function listArchiveEntries(path) {
  return window.viewer.listArchiveEntries(path);
}
export async function openArchiveContents(item) {
  const overlay = ensureArchiveEntriesDialog();
  const token = ++archiveEntriesToken;
  const title = $('archiveEntriesTitle');
  const summary = $('archiveEntriesSummary');
  const list = $('archiveEntriesList');
  const closeBtn = $('archiveEntriesCloseBtn');
  if (closeBtn && !closeBtn._archiveWired) {
    closeBtn._archiveWired = true;
    closeBtn.addEventListener('click', closeArchiveContents);
    overlay.addEventListener('click', (e) => {
      if (e.target === overlay) closeArchiveContents();
    });
  }
  title.textContent = t('archiveContents.title');
  summary.textContent = ComicCore.itemDisplayName(item, parseTagsEnabled());
  list.replaceChildren();
  const loading = document.createElement('div');
  loading.className = 'archive-entry dim';
  loading.textContent = t('archiveContents.loading');
  list.appendChild(loading);
  archiveEntriesOpen = true;
  overlay.classList.remove('hidden');
  if (closeBtn) closeBtn.focus();
  let entries;
  try {
    const result = await listArchiveEntries(item.path);
    entries = (Array.isArray(result) ? result
      : (result && result.entries) || []).map(normalizeArchiveEntry);
  } catch (err) {
    if (token !== archiveEntriesToken) return;
    list.replaceChildren();
    const failed = document.createElement('div');
    failed.className = 'archive-entry dim';
    failed.textContent = friendlyError(err, t('archiveContents.failed'));
    list.appendChild(failed);
    return;
  }
  if (token !== archiveEntriesToken) return;
  const totalBytes = entries.reduce(
    (sum, e) => sum + (e.isDir ? 0 : Number(e.size) || 0), 0);
  summary.textContent = t('archiveContents.summary', {
    name: ComicCore.itemDisplayName(item, parseTagsEnabled()),
    n: formatNumber(entries.length),
    size: ComicCore.formatBytes(totalBytes, currentLocale()) || '0B',
  });
  list.replaceChildren();
  if (!entries.length) {
    const empty = document.createElement('div');
    empty.className = 'archive-entry dim';
    empty.textContent = t('archiveContents.empty');
    list.appendChild(empty);
    return;
  }
  // Archive order is preserved (that is the point of the view);
  // rendering is capped so a 100k-entry archive cannot freeze
  // the dialog — the summary still reports the true total.
  const shown = entries.slice(0, ARCHIVE_ENTRIES_RENDER_CAP);
  const fragment = document.createDocumentFragment
    ? document.createDocumentFragment() : null;
  const target = fragment || list;
  for (const entry of shown) {
    const row = document.createElement('div');
    row.className = entry.isDir
      ? 'archive-entry archive-entry-dir' : 'archive-entry';
    row.style.display = 'flex';
    row.style.justifyContent = 'space-between';
    row.style.gap = '16px';
    row.style.padding = '3px 0';
    const name = document.createElement('span');
    name.className = 'archive-entry-name';
    name.style.overflow = 'hidden';
    name.style.textOverflow = 'ellipsis';
    name.style.whiteSpace = 'nowrap';
    name.textContent = `${entry.isSymlink ? '🔗 ' : entry.isDir ? '📁 ' : ''}${entry.name}`;
    name.title = entry.name;
    const size = document.createElement('span');
    size.className = 'archive-entry-size dim';
    size.style.flex = 'none';
    size.textContent = entry.isSymlink
      ? t('archiveContents.symlink')
      : entry.isDir
      ? t('archiveContents.folder')
      : (ComicCore.formatBytes(entry.size, currentLocale()) || '');
    row.append(name, size);
    target.appendChild(row);
  }
  if (fragment) list.appendChild(fragment);
  if (entries.length > shown.length) {
    const more = document.createElement('div');
    more.className = 'archive-entry dim';
    more.textContent = t('archiveContents.truncated', {
      n: formatNumber(entries.length - shown.length),
    });
    list.appendChild(more);
  }
}
