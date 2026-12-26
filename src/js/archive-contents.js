/* Archive contents overlay for the open book (split from
   reader.js): every entry in the archive, filterable; entries
   that are pages of the open book jump to that page. Rendering
   is capped so a huge archive cannot freeze the UI. goToPage
   arrives via registerArchiveContentsContext (circular import). */
// <imports>
import { currentLocale, formatNumber, t } from './i18n.js';
import { PasswordCancelled, withPasswordRetry } from './password.js';
import { $, reader } from './state.js';
import { friendlyError } from './util.js';
// </imports>
let ctx = null;
export function registerArchiveContentsContext(c) { ctx = c; }
/* Book switch: close + invalidate any in-flight listing. */
export function resetArchiveContents() {
  archiveContentsOpen = false;
  archiveLoadToken += 1;
  clearTimeout(archiveFilterTimer);
  archiveFilterTimer = null;
}
const ARCHIVE_ENTRY_RENDER_CAP = 2000;
let archiveEntriesCache = [];
let archiveEntriesTruncated = false;
let archiveLoadToken = 0;
let archiveContentsOpen = false;
let archiveFilterTimer = null;
export function isArchiveContentsOpen() { return archiveContentsOpen; }
export function closeArchiveContents() {
  archiveContentsOpen = false;
  clearTimeout(archiveFilterTimer);
  archiveFilterTimer = null;
  const el = $('archiveContentsOverlay');
  if (el) el.classList.add('hidden');
  archiveLoadToken += 1; // a late listing must not reopen it
}
function ensureArchiveContentsOverlay() {
  let overlay = $('archiveContentsOverlay');
  if (!overlay) {
    overlay = document.createElement('div');
    overlay.id = 'archiveContentsOverlay';
    overlay.className = 'hidden';
    document.body.appendChild(overlay);
  }
  overlay.setAttribute('role', 'dialog');
  overlay.setAttribute('aria-modal', 'true');
  if (!overlay.querySelector('.archive-contents-box')) {
    const mk = (tag, id, cls, text) => {
      const el = document.createElement(tag);
      if (id) el.id = id;
      if (cls) el.className = cls;
      if (text) el.textContent = text;
      return el;
    };
    const box = mk('div', null, 'archive-contents-box');
    const header = mk('header');
    const closeBtn = mk('button', 'archiveContentsCloseBtn', 'bar-btn', '✕');
    closeBtn.title = t('common.close');
    closeBtn.setAttribute('aria-label', t('common.close'));
    closeBtn.type = 'button';
    header.append(mk('h2', 'archiveContentsTitle'), closeBtn);
    const filter = mk('input', 'archiveContentsFilter');
    filter.type = 'search';
    filter.maxLength = 256;
    box.append(header, filter, mk('div', 'archiveContentsStatus', 'dim'),
      mk('div', 'archiveContentsList'));
    overlay.appendChild(box);
  }
  Object.assign(overlay.style, { position: 'fixed', inset: '0', zIndex: '80',
    display: overlay.classList.contains('hidden') ? '' : 'flex',
    alignItems: 'center', justifyContent: 'center',
    background: 'rgba(0, 0, 0, 0.6)' });
  const box = overlay.querySelector('.archive-contents-box');
  if (box) Object.assign(box.style, { width: 'min(720px, 94vw)',
    maxHeight: '88vh', display: 'flex', flexDirection: 'column', gap: '10px',
    padding: '18px', borderRadius: '12px',
    background: 'var(--panel-solid, #1c1c20)',
    border: '1px solid var(--border, rgba(255,255,255,0.12))' });
  const list = $('archiveContentsList');
  if (list) Object.assign(list.style, { overflowY: 'auto',
    display: 'flex', flexDirection: 'column' });
  const header = box && box.querySelector('header');
  if (header) Object.assign(header.style, { display: 'flex',
    alignItems: 'center', justifyContent: 'space-between', gap: '10px' });
  if (!overlay.dataset.bound) {
    overlay.dataset.bound = '1';
    const closeBtn = $('archiveContentsCloseBtn');
    if (closeBtn) closeBtn.addEventListener('click', closeArchiveContents);
    overlay.addEventListener('click', (e) => {
      if (e.target === overlay) closeArchiveContents();
    });
    const filter = $('archiveContentsFilter');
    if (filter) {
      // Each pass rebuilds up to the render cap of rows; typing
      // (and IME composition) must not run it per keystroke.
      let composing = false;
      const schedule = () => {
        clearTimeout(archiveFilterTimer);
        archiveFilterTimer = setTimeout(() => {
          archiveFilterTimer = null;
          if (archiveContentsOpen) renderArchiveEntries(filter.value);
        }, 120);
      };
      filter.addEventListener('compositionstart', () => {
        composing = true;
        clearTimeout(archiveFilterTimer);
        archiveFilterTimer = null;
      });
      filter.addEventListener('compositionend', () => {
        composing = false;
        schedule();
      });
      filter.addEventListener('input', (e) => {
        if (!composing && !e.isComposing) schedule();
      });
    }
  }
  return overlay;
}
function normalizeArchiveEntries(result) {
  const list = Array.isArray(result) ? result
    : (result && Array.isArray(result.entries) ? result.entries : []);
  archiveEntriesTruncated = !!(result && result.truncated);
  return list.map((en) => {
    if (typeof en === 'string') return { name: en, size: null, isDir: en.endsWith('/') };
    const name = en.name || en.path || en.entry || en.fileName || '';
    return {
      name,
      nameLower: name.toLowerCase(),
      size: en.size ?? en.bytes ?? null,
      isDir: !!(en.isDir || en.dir || en.isDirectory || name.endsWith('/')),
      isSymlink: !!(en.isSymlink || en.is_symlink),
    };
  }).filter((en) => en.name);
}
/* Entry -> page maps, rebuilt only when the book's page list
   identity changes, not on every filter keystroke. */
let archivePageMaps = null; // {pages, byEntry, byBase}
function archiveEntryPageMaps() {
  if (archivePageMaps && archivePageMaps.pages === reader.pages) {
    return archivePageMaps;
  }
  const byEntry = new Map();
  const byBase = new Map();
  reader.pages.forEach((page, i) => {
    if (page.entry) byEntry.set(page.entry, i);
    if (page.name) {
      byEntry.set(page.name, i);
      const base = String(page.name).split(/[\\/]/).pop();
      byBase.set(base, byBase.has(base) ? -1 : i);
    }
  });
  archivePageMaps = { pages: reader.pages, byEntry, byBase };
  return archivePageMaps;
}
function renderArchiveEntries(filterText = '') {
  const list = $('archiveContentsList');
  const status = $('archiveContentsStatus');
  if (!list || !reader) return;
  const needle = String(filterText || '').trim().toLowerCase();
  const { byEntry: pageByEntry, byBase: pageByBase } = archiveEntryPageMaps();
  const matched = archiveEntriesCache.filter((en) => !needle
    || (en.nameLower || en.name.toLowerCase()).includes(needle));
  const shown = matched.slice(0, ARCHIVE_ENTRY_RENDER_CAP);
  list.replaceChildren();
  const fragment = document.createDocumentFragment
    ? document.createDocumentFragment() : null;
  const target = fragment || list;
  for (const en of shown) {
    const base = en.name.split(/[\\/]/).pop();
    let pageIndex = pageByEntry.get(en.name);
    if (pageIndex === undefined && pageByBase.get(base) >= 0) {
      pageIndex = pageByBase.get(base);
    }
    const row = document.createElement('button');
    row.type = 'button';
    row.className = 'archive-entry context-menu-item';
    row.title = en.name;
    Object.assign(row.style, { display: 'flex', gap: '12px',
      justifyContent: 'space-between', alignItems: 'center' });
    const nameEl = document.createElement('span');
    nameEl.className = 'archive-entry-name';
    nameEl.textContent = `${en.isSymlink ? '🔗 ' : en.isDir ? '📁 ' : ''}${en.name}`;
    Object.assign(nameEl.style, { overflow: 'hidden',
      textOverflow: 'ellipsis', whiteSpace: 'nowrap' });
    row.appendChild(nameEl);
    if (en.size !== null && en.size !== undefined) {
      const sizeEl = document.createElement('span');
      sizeEl.className = 'archive-entry-size dim';
      sizeEl.textContent = ComicCore.formatBytes
        ? ComicCore.formatBytes(en.size, currentLocale()) : String(en.size);
      row.appendChild(sizeEl);
    }
    if (pageIndex === undefined || en.isDir || en.isSymlink) {
      row.disabled = true;
    } else {
      row.dataset.pageIndex = String(pageIndex);
      if (pageIndex === reader.page) row.classList.add('current');
      row.addEventListener('click', () => {
        closeArchiveContents();
        ctx.goToPage(pageIndex);
      });
    }
    target.appendChild(row);
  }
  if (fragment) list.appendChild(fragment);
  if (status) {
    const count = t('reader.archiveContentsCount', {
      shown: formatNumber(shown.length),
      total: formatNumber(matched.length),
    });
    status.textContent = archiveEntriesTruncated
      ? `${count} · ${t('reader.archiveContentsTruncated')}` : count;
  }
}
function listArchiveEntriesFn(item) {
  // Nested archives: the backend command takes only a path, so it
  // would list the OUTER archive; unsupported until it grows a
  // nestedEntry parameter.
  if (item.nestedEntry) return null;
  return () => window.viewer.listArchiveEntries(item.path);
}
export async function openArchiveContents() {
  if (!reader || !reader.item || !reader.item.path) return;
  const item = reader.item;
  const overlay = ensureArchiveContentsOverlay();
  const title = $('archiveContentsTitle');
  if (title) {
    title.textContent = t('reader.archiveContents');
  }
  const filter = $('archiveContentsFilter');
  if (filter) {
    filter.value = '';
    filter.placeholder = t('reader.archiveContentsFilter');
  }
  const status = $('archiveContentsStatus');
  const list = $('archiveContentsList');
  if (list) list.replaceChildren();
  archiveEntriesCache = [];
  archiveContentsOpen = true;
  overlay.classList.remove('hidden');
  overlay.style.display = 'flex';
  const token = ++archiveLoadToken;
  const fn = listArchiveEntriesFn(item);
  if (!fn) {
    if (status) {
      status.textContent = t('reader.archiveContentsUnavailable');
    }
    return;
  }
  if (status) status.textContent = t('common.opening');
  try {
    const result = await withPasswordRetry(fn, item.name);
    if (token !== archiveLoadToken || !reader || reader.item !== item) return;
    archiveEntriesCache = normalizeArchiveEntries(result);
    renderArchiveEntries('');
    if (filter) filter.focus();
  } catch (err) {
    if (token !== archiveLoadToken) return;
    if (err instanceof PasswordCancelled) { closeArchiveContents(); return; }
    if (status) {
      status.textContent = friendlyError(err, t('reader.archiveContentsFailed'));
    }
  }
}
