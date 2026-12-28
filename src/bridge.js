'use strict';
/* Tauri bridge: single owner of the IPC contract. Modules call
   window.viewer.<method>; only this file names Rust commands,
   argument keys, and event channels. Rust file paths become
   asset: URLs here.
   COMMANDS: method -> [rust command, args, result transform?].
   Args are payload keys in caller order; suffix coerces a value:
   name! boolean, name? null when falsy.
   A leading '@' takes one object and forwards only listed keys
   (missing -> null). frontend.test.js checks this table against
   the Rust #[tauri::command] signatures + generate_handler!, so
   a rename on either side fails tests, not runtime calls. */
/** @typedef {[string, string?, Function?]} CommandSpec */
(function () {
  const T = window.__TAURI__;
  if (!T || !T.core) {
    const box = document.createElement('div');
    box.style.padding = '2rem';
    box.style.fontFamily = 'sans-serif';
    // i18n module is not loaded yet; branch on the system language.
    box.textContent = String(navigator.language || '').toLowerCase().startsWith('ko')
      ? '앱 초기화 실패 — WebView2 런타임 확인 후 다시 실행'
      : 'App initialization failed — check the WebView2 runtime and run it again.';
    document.body.replaceChildren(box);
    return;
  }
  const invoke = T.core.invoke;
  const convertFileSrc = T.core.convertFileSrc;

  function withPageUrls(data) {
    if (data && Array.isArray(data.pages)) {
      for (const page of data.pages) {
        if (page.path && !page.url) page.url = convertFileSrc(page.path);
      }
    }
    return data;
  }
  // Streaming archives: only the requested pages come back.
  const pageResults = (pages) => pages.map((pg) => ({
    index: pg.index,
    url: pg.path ? convertFileSrc(pg.path) : null,
    notice: pg.notice || null,
  }));
  // Covers are thumbnail-DB data URLs; a plain path (rare fallback)
  // still goes through convertFileSrc. Resolves {url, quality}.
  const coverResult = (res) => (!res || !res.url ? null : {
    url: res.url.startsWith('data:') ? res.url : convertFileSrc(res.url),
    quality: res.quality || 'full',
  });
  const photoImageResult = (res) => (res && res.ok && res.path
    ? { ok: true, url: convertFileSrc(res.path) } : res);

  /* Password commands: open_book/resolve_target/get_pages reject
     with a string starting PASSWORD_REQUIRED or PASSWORD_WRONG.
     Remembered passwords are stored DPAPI-wrapped by the backend.
     Delete results carry per-item errorKind tokens the UI localizes.
     read_lut_file is size-capped in the backend. */
  /** @type {Object<string, CommandSpec>} */
  const COMMANDS = {
    getInitialState: ['get_initial_state'], takePendingTarget: ['take_pending_target'],
    saveSettings: ['save_settings', 'partial'],
    resolveTarget: ['resolve_target', 'targetPath', withPageUrls],
    startScan: ['start_scan', 'dir generation basis order parseTags'],
    cancelScan: ['cancel_scan'], cancelExtract: ['cancel_extract'],
    cancelPages: ['cancel_pages'], cancelCovers: ['cancel_covers'],
    cancelConvert: ['cancel_convert'],
    cacheFolderIndex: ['cache_folder_index', 'dir basis order parseTags total sections'],
    openBook: ['open_book', 'item', withPageUrls],
    getPages: ['get_pages', 'archivePath requests nestedEntry?', pageResults],
    setFilenameEncoding: ['set_filename_encoding', 'enc'], submitPassword: ['submit_password', 'pw'],
    rememberPassword: ['remember_password', 'pw'],
    forgetPasswords: ['forget_passwords'],
    getCover: ['get_cover', 'item generation stage', coverResult],
    refreshCover: ['refresh_cover', 'item'],
    clearThumbs: ['clear_thumbs'], thumbStats: ['thumb_stats'],
    getPageThumb: ['get_page_thumb', '@archivePath nestedEntry index entry size filePath'],
    openDialog: ['open_dialog', 'kind title'], readLutFile: ['read_lut_file', 'path'],
    toggleFullscreen: ['toggle_fullscreen'], registerContextMenu: ['register_context_menu'],
    unregisterContextMenu: ['unregister_context_menu'], contextMenuStatus: ['context_menu_status'],
    clearCache: ['clear_cache'],
    getResume: ['get_resume'], getProgressList: ['get_progress_list'],
    saveResume: ['save_resume', 'slot'], deleteProgress: ['delete_progress', 'key'],
    clearResume: ['clear_resume'], getFolderView: ['get_folder_view', 'key'],
    saveFolderView: ['save_folder_view', 'key basis order'], getBookSettings: ['get_book_settings', 'key'],
    saveBookSettings: ['save_book_settings', 'key data'], clearBookSettings: ['clear_book_settings', 'key'],
    openLog: ['open_log'], openSupportLink: ['open_support_link'],
    openVideo: ['open_video', 'path'], planDelete: ['plan_delete', 'items pairDelete!'],
    deleteItems: ['delete_items', 'items permanent pairDelete!'], renameItems: ['rename_items', 'pairs'],
    revealInExplorer: ['reveal_in_explorer', 'path'], listArchiveEntries: ['list_archive_entries', 'path'],
    pathsExist: ['paths_exist', 'paths'], getPhotoMarks: ['get_photo_marks', 'paths'],
    setPhotoMark: ['set_photo_mark', 'path rating flag writeXmp! flagChanged!'], getExif: ['get_exif', 'path'],
    getPhotoImage: ['get_photo_image', 'path', photoImageResult],
    pluginStatus: ['plugin_status'], downloadPlugin: ['download_plugin', 'kind'],
    checkUpdate: ['check_update'], downloadUpdate: ['download_update'],
    convertArchive: ['convert_archive', 'item'], convertPreview: ['convert_preview', 'item'],
    logEvent: ['log_event', 'message'],
  };

  function coerce(token, value) {
    if (token.endsWith('!')) return !!value;
    if (token.endsWith('?')) return value || null;
    return value;
  }
  const argName = (token) => token.replace(/[!?]$/, '');

  function command([cmd, args, transform]) {
    const tokens = args ? args.replace(/^@/, '').split(' ') : [];
    const objectArg = !!args && args.startsWith('@');
    return (...values) => {
      let payload;
      if (objectArg) {
        const source = values[0] || {};
        payload = Object.fromEntries(tokens.map(
          (token) => [argName(token), source[argName(token)] ?? null]));
      } else if (tokens.length) {
        payload = Object.fromEntries(tokens.map(
          (token, i) => [argName(token), coerce(token, values[i])]));
      }
      const result = payload === undefined ? invoke(cmd) : invoke(cmd, payload);
      return transform ? result.then(transform) : result;
    };
  }

  const openTargetCallbacks = [];
  const dragDropCallbacks = [];
  const listen = (channel) => (cb) => {
    T.event.listen(channel, (e) => cb(e.payload));
  };

  window.viewer = Object.freeze({
    ...Object.fromEntries(Object.entries(COMMANDS)
      .map(([method, spec]) => [method, command(spec)])),
    // Logging must never break the caller.
    logEvent: (message) => invoke('log_event', { message }).catch(() => {}),
    startWindowDrag: () => {
      try {
        const win = T.window && T.window.getCurrentWindow
          ? T.window.getCurrentWindow() : null;
        if (win && win.startDragging) return win.startDragging();
      } catch { /* drag is best-effort */ }
      return Promise.resolve();
    },
    // HTML5 drop files carry no path in Tauri; native drag-drop below does.
    getPathForFile: () => null,
    onScanChunk: listen('scan-chunk'), onScanDone: listen('scan-done'),
    onScanError: listen('scan-error'), onScanIndex: listen('scan-index'),
    onConvertProgress: listen('convert-progress'),
    onPluginProgress: listen('plugin-progress'),
    onExtractProgress: listen('extract-progress'),
    onFullscreenChanged: listen('fullscreen-changed'),
    onOpenTarget: (cb) => {
      openTargetCallbacks.push(cb);
      listen('open-target')(cb);
    },
    onDragDrop: (cb) => { dragDropCallbacks.push(cb); },
  });

  // Native drag & drop: Tauri reports real filesystem paths.
  try {
    const webview = T.webviewWindow.getCurrentWebviewWindow();
    webview.onDragDropEvent((event) => {
      const { type, paths } = event.payload;
      for (const cb of dragDropCallbacks) cb(type, paths || []);
      if (!dragDropCallbacks.length && type === 'drop' && paths && paths.length) {
        for (const cb of openTargetCallbacks) cb(paths[0]);
      }
    });
  } catch (err) { /* drag-drop unavailable; other entry points still work */ }
})();
