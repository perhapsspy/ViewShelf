/* Breadcrumb + item kind labels. */
// <imports>
import { formatNumber, t } from './i18n.js';
import { els, hooks, library } from './state.js';
import { parseTagsEnabled } from './util.js';
// </imports>

export function kindLabel(item) {
  if (item.kind === 'container') return t('kind.folder');
  if (item.kind === 'archive-chapter') {
    return item.pageCount
      ? t('kind.chapter', { n: formatNumber(item.pageCount) })
      : t('kind.chapterNoCount');
  }
  if (item.kind === 'nested-archive') {
    return item.pageCount
      ? t('kind.nestedPages', { n: formatNumber(item.pageCount) })
      : t('kind.nested');
  }
  if (item.kind === 'unsupported') return `🚫 ${(item.ext || '').replace('.', '').toUpperCase()}`;
  if (item.kind === 'text') return `${item.ext === '.epub' ? '📗' : item.ext === '.docx' ? '📘' : item.ext === '.hwpx' ? '📙' : '📄'} ${(item.ext || '').replace('.', '').toUpperCase()}`;
  if (item.kind === 'photo') return `🖼 ${(item.ext || '').replace('.', '').toUpperCase()}${item.pairedJpeg ? '+JPG' : ''}`;
  if (item.kind === 'pdf') return `📄 PDF`;
  if (item.kind === 'video') return `▶ ${(item.ext || '').replace('.', '').toUpperCase()}`;
  if (item.kind === 'archive') return `📕 ${(item.ext || '').replace('.', '').toUpperCase()}`;
  return t('kind.imageFolder');
}
export function renderBreadcrumb() {
  els.breadcrumb.replaceChildren();
  if (library.virtualArchive) {
    const back = document.createElement('button');
    back.textContent = t('breadcrumb.parent');
    back.title = back.textContent;
    back.addEventListener('click', () => hooks.openLibrary(library.virtualParentPath, { restore: true }));
    const sep = document.createElement('span');
    sep.className = 'sep';
    sep.textContent = '›';
    const here = document.createElement('span');
    here.textContent = `📕 ${ComicCore.itemDisplayName(library.virtualArchive, parseTagsEnabled())}`;
    els.breadcrumb.append(back, sep, here);
    return;
  }
  if (!library.path) {
    els.breadcrumb.textContent = t('breadcrumb.openFolder');
    return;
  }
  const parts = library.path.split(/[\\/]+/).filter(Boolean);
  const isUnc = library.path.startsWith('\\\\');
  let acc = isUnc ? '\\\\' : '';
  parts.forEach((part, i) => {
    if (i === 0 && /^[A-Za-z]:$/.test(part)) acc = `${part}\\`;
    else acc = acc.endsWith('\\') || acc === '' ? acc + part : `${acc}\\${part}`;
    const target = acc;
    const btn = document.createElement('button');
    btn.textContent = part;
    btn.title = target;
    btn.addEventListener('click', () => hooks.openLibrary(target, { restore: true }));
    els.breadcrumb.appendChild(btn);
    if (i < parts.length - 1) {
      const sep = document.createElement('span');
      sep.className = 'sep';
      sep.textContent = '›';
      els.breadcrumb.appendChild(sep);
    }
  });
}
export function parentOf(path) {
  if (!path || /^[A-Za-z]:[\\/]?$/.test(path) || path === '/') return null;
  const trimmed = path.replace(/[\\/]+$/, '');
  // UNC share root (\\server\share) has no parent folder; the old
  // code returned \\server, which cannot open and stranded Esc.
  if (/^\\\\[^\\/]+[\\/][^\\/]+$/.test(trimmed)) return null;
  const parent = trimmed.replace(/[\\/][^\\/]*$/, '');
  if (!parent || parent === trimmed) return null;
  if (/^[A-Za-z]:$/.test(parent)) return `${parent}\\`;
  return parent;
}
export function isRootPath(path) {
  if (!path) return false;
  const trimmed = path.replace(/[\\/]+$/, '');
  return /^[A-Za-z]:$/.test(trimmed) || path === '/'
    || /^\\\\[^\\/]+[\\/][^\\/]+$/.test(trimmed);
}
