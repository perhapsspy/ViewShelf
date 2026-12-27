/* Folder open mode (v2.8.6): mixed folder defaults to collection
   or list by classification; top-bar toggle switches, remembered
   per folder in settings (capped). */
// <imports>
import { t } from './i18n.js';
import { parentOf } from './breadcrumb.js';
import { $, hooks, library, reader, settings, view } from './state.js';
import { saveSettings } from './util.js';
// </imports>
/* Folder open mode (v2.8.6): a mixed folder defaults to a
   collection (reader pages) or list by classification; the top
   bar toggle switches, remembered per folder in settings. */
/* Self-images item ("폴더명 (이미지)") points at the folder
   already being listed; routing it through remembered list
   mode reopened the same library (bare refresh, v2.9.1). */
export function isSelfImagesItem(item, libraryPath) {
  return !!(item && (item.selfImages
    || String(item.id).endsWith('#self')
    || (libraryPath && item.path === libraryPath)));
}
export function folderOpenMode(path) {
  const modes = settings.folderOpenModes || {};
  return modes[path] === 'list' || modes[path] === 'collection'
    ? modes[path] : null;
}
function setFolderOpenMode(path, mode) {
  const modes = { ...(settings.folderOpenModes || {}) };
  delete modes[path];
  modes[path] = mode;
  const keys = Object.keys(modes);
  for (const key of keys.slice(0, Math.max(0, keys.length - 200))) {
    delete modes[key];
  }
  settings.folderOpenModes = modes;
  saveSettings({ folderOpenModes: modes });
}
export function syncFolderModeBtns() {
  const libBtn = $('libFolderModeBtn');
  if (libBtn) {
    const show = view === 'library' && !!library.path
      && !library.virtualArchive
      && library.items.some((i) => i.kind === 'photo'
        || i.kind === 'folder' || i.kind === 'unsupported');
    libBtn.classList.toggle('hidden', !show);
    libBtn.textContent = t('folderMode.collection');
    libBtn.title = t('folderMode.toCollection');
  }
  const readerBtn = $('readerFolderModeBtn');
  if (readerBtn) {
    const kind = reader && reader.item ? reader.item.kind : '';
    readerBtn.classList.toggle('hidden',
      !(kind === 'folder' || kind === 'container'));
    readerBtn.textContent = t('folderMode.list');
    readerBtn.title = t('folderMode.toList');
  }
}
export function toggleFolderMode() {
  if (view === 'reader' && reader && reader.item
      && (reader.item.kind === 'folder'
        || reader.item.kind === 'container')) {
    setFolderOpenMode(reader.item.path, 'list');
    hooks.openLibrary(reader.item.path, { restore: true });
    return;
  }
  if (view === 'library' && library.path && !library.virtualArchive) {
    setFolderOpenMode(library.path, 'collection');
    const name = library.path.split(/[\\/]/).filter(Boolean).pop()
      || library.path;
    const item = {
      id: `folder:${library.path}`, kind: 'folder',
      path: library.path, fileName: name, name,
    };
    hooks.openReaderBook(item, [item], 0,
      parentOf(library.path), 0, null);
  }
}
