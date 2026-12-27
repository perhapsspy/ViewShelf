/* Library cell element creation (split from library.js v2.1.0):
   cover, name (inline-rename click target), tag chips, meta,
   selection checkbox, pending inline-rename highlight. */
// <imports>
import { currentLocale, t } from './i18n.js';
import {
  clearMultiSelection, knownPageCount, libraryBasis, libraryOrder,
  markLibrarySelected, openLibraryItem, setLibraryBasisOrder,
  setLibrarySearch,
} from './library.js';
import { kindLabel } from './breadcrumb.js';
import { duplicateInfoFor } from './library-sort.js';
import { isRawSource, itemMark, markBadgeText } from './culling.js';
import { augmentItemContextMenu } from './menu.js';
import { createResumeProgressEl, resumeProgressFor } from './resume.js';
import {
  els, hooks, librarySelectedId, multiSelectedIds, scanGen,
  selectionMode, settings,
} from './state.js';
import { parseTagsEnabled } from './util.js';
// </imports>
export function createLibItemEl(item) {
  const el = document.createElement('div');
  el.className = 'lib-item'
    + (librarySelectedId && item.id === librarySelectedId ? ' selected' : '')
    + (multiSelectedIds.has(item.id) ? ' multi-selected' : '');
  el.tabIndex = 0;
  el.setAttribute('role', 'button');
  el.setAttribute('aria-label', ComicCore.itemDisplayName(item, parseTagsEnabled()));
  el._item = item;
  el._coverGen = scanGen;
  const metaLabel = ComicCore.metadataLabel(item.metadata, currentLocale());
  const tagList = ComicCore.itemTags(item, parseTagsEnabled());
  el.title = [
    tagList.length ? tagList.map((t) => `[${t}]`).join(' ') : '',
    metaLabel ? metaLabel.detail : '',
    ComicCore.itemMetaLabel(item, knownPageCount(item.id), currentLocale()),
    item.path,
  ].filter(Boolean).join('\n');
  const icon = item.kind === 'container' ? '📁'
    : item.kind === 'nested-archive' ? '📦'
    : item.kind === 'unsupported' ? '🚫'
    : item.kind === 'text' ? (item.ext === '.epub' ? '📗' : item.ext === '.docx' ? '📘' : item.ext === '.hwpx' ? '📙' : '📄')
    : item.kind === 'video' ? '▶'
    : item.kind === 'pdf' ? '📄'
    : item.kind === 'archive' || item.kind === 'archive-chapter' ? '📕' : '🖼';
  const coverEl = document.createElement('div');
  coverEl.className = 'cover';
  coverEl.textContent = icon;
  /* Folder badge (v2.6.1): folder/container identity, shown
     regardless of the meta toggle — it is what the item IS,
     not metadata about it. Once a cover image lands the 📁
     placeholder is gone, so the badge rides the cover corner.
     covers.applyCoverUrl preserves it like the resume bar. */
  if (item.kind === 'folder' || item.kind === 'container') {
    const badge = document.createElement('span');
    badge.className = 'kind-badge';
    badge.textContent = '📁';
    badge.title = kindLabel(item);
    badge.setAttribute('aria-label', kindLabel(item));
    coverEl.appendChild(badge);
  }
  /* Resume progress (v2.5.0, YouTube-style): thin bar at the cover's
     bottom edge on the one saved book. covers.applyCoverUrl keeps
     this node when the cover image lands. */
  const resumeProgress = resumeProgressFor(item, knownPageCount(item.id));
  if (resumeProgress) {
    el.classList.add('has-resume');
    coverEl.style.position = 'relative';
    coverEl.appendChild(createResumeProgressEl(resumeProgress));
    el.title = [resumeProgress.label, el.title].filter(Boolean).join('\n');
  }
  /* Duplicate badge (v2.7.0): same size + normalized name as
     another item in this folder. Always visible, like the
     folder badge; covers.applyCoverUrl preserves it. */
  const dup = duplicateInfoFor(item);
  if (dup) {
    const badge = document.createElement('span');
    badge.className = 'dup-badge';
    badge.textContent = t('dup.badge', { n: dup.count });
    coverEl.appendChild(badge);
  }
  /* Rating/flag badge (v2.8.0): bottom-left of the cover,
     preserved by covers.applyCoverUrl like the dup badge. */
  if (item.kind === 'photo') {
    const mark = itemMark(item);
    const text = markBadgeText(mark);
    if (text) {
      const badge = document.createElement('span');
      badge.className = 'mark-badge'
        + (mark.flag === 'reject' ? ' reject' : mark.flag === 'pick' ? ' pick' : '');
      badge.textContent = text;
      coverEl.appendChild(badge);
    }
    // RAW badge only on actual RAW files, never on a JPEG.
    if (isRawSource(item.path)) {
      const rawBadge = document.createElement('span');
      rawBadge.className = 'raw-badge';
      rawBadge.textContent = item.pairedJpeg ? 'RAW+JPG' : 'RAW';
      coverEl.appendChild(rawBadge);
    }
  }
  if (item.kind === 'video') {
    const badge = document.createElement('span');
    badge.className = 'video-badge';
    badge.textContent = '▶';
    coverEl.appendChild(badge);
  }
  const checkEl = document.createElement('input');
  checkEl.type = 'checkbox';
  checkEl.className = 'select-check';
  checkEl.checked = multiSelectedIds.has(item.id);
  checkEl.setAttribute('aria-label', t('selection.mode'));
  checkEl.addEventListener('click', (e) => {
    e.stopPropagation();
    if (hooks.toggleSelectItem) hooks.toggleSelectItem(item, e);
  });
  const bodyEl = document.createElement('div');
  const nameEl = document.createElement('div');
  nameEl.className = 'name';
  const tagsBox = document.createElement('div');
  tagsBox.className = 'tags';
  const metaEl = document.createElement('div');
  metaEl.className = 'meta';
  // Format (ZIP/RAR/…) is meta too: nothing shows when meta is off.
  metaEl.textContent = settings.libraryMetaInfo
    ? ComicCore.itemMetaLabel(item, knownPageCount(item.id), currentLocale())
    : '';
  bodyEl.append(nameEl, tagsBox, metaEl);
  el.append(checkEl, coverEl, bodyEl);
  /* Pending inline rename (v2.1.0): the cell shows the edited name
     highlighted, with conflict/invalid marked immediately. */
  const pending = hooks.inlineRenameState
    ? hooks.inlineRenameState(item.id) : null;
  if (pending) {
    el.classList.add('rename-changed');
    if (pending.status && pending.status !== 'ok'
        && pending.status !== 'unchanged') {
      el.classList.add('rename-invalid');
    }
    nameEl.textContent = pending.displayName;
    if (pending.status && pending.status !== 'ok'
        && pending.status !== 'unchanged') {
      const statusEl = document.createElement('div');
      statusEl.className = 'rename-status';
      statusEl.textContent = t(`rename.status.${pending.status}`);
      bodyEl.appendChild(statusEl);
    }
  } else {
    nameEl.textContent = ComicCore.itemDisplayName(item, parseTagsEnabled());
  }
  nameEl.title = t('inline.hint');
  nameEl.addEventListener('click', (e) => {
    if (selectionMode || e.ctrlKey || e.metaKey || e.shiftKey) return;
    if (!ComicCore.isRenamableKind(item.kind)) return;
    e.preventDefault();
    e.stopPropagation();
    if (hooks.startInlineRename) hooks.startInlineRename(item, el);
  });
  const tagsEl = el.querySelector('.tags');
  for (const tag of ComicCore.itemTags(item, parseTagsEnabled())) {
    const chip = document.createElement('span');
    chip.className = 'tag-chip';
    chip.textContent = tag;
    chip.title = t('library.searchTag', { tag });
    chip.tabIndex = 0;
    chip.setAttribute('role', 'button');
    chip.setAttribute('aria-label', chip.title);
    const applyTag = () => {
      if (libraryBasis() === 'filename') {
        setLibrarySearch(tag, { render: false });
        setLibraryBasisOrder('title', libraryOrder(), { resetScroll: true });
      } else setLibrarySearch(tag);
    };
    chip.addEventListener('click', (e) => { e.stopPropagation(); applyTag(); });
    chip.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' && e.key !== ' ') return;
      e.preventDefault();
      e.stopPropagation();
      applyTag();
    });
    tagsEl.appendChild(chip);
  }
  el.addEventListener('focus', () => markLibrarySelected(item.id));
  el.addEventListener('click', (e) => {
    // Ctrl/Shift+click is multi-selection, never open.
    if (e.ctrlKey || e.metaKey || e.shiftKey) {
      e.preventDefault();
      if (hooks.multiSelectClick) hooks.multiSelectClick(item, e);
      return;
    }
    if (selectionMode) {
      e.preventDefault();
      if (hooks.toggleSelectItem) hooks.toggleSelectItem(item, e);
      return;
    }
    markLibrarySelected(item.id);
    el.focus({ preventScroll: true });
    openLibraryItem(item);
  });
  el.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    markLibrarySelected(item.id);
    el.focus({ preventScroll: true });
    if (hooks.itemContextMenu) hooks.itemContextMenu(item, e);
    // Extra entries (open-from-start / archive contents / reveal
    // fallback) are appended by menu.js onto the menu delete.js
    // just built; see augmentItemContextMenu there.
    augmentItemContextMenu(item, e, { open: openLibraryItem });
  });
  el.addEventListener('keydown', (e) => {
    if (e.key !== 'Enter' && e.key !== ' ') return;
    if (e.target !== el) return; // tag chips handle their own keys
    e.preventDefault();
    e.stopPropagation();
    if (selectionMode) {
      if (hooks.toggleSelectItem) hooks.toggleSelectItem(item, e);
      return;
    }
    openLibraryItem(item);
  });
  return el;
}
