'use strict';
/* Tauri bridge: exposes the window.viewer API the frontend modules
   call. File paths from Rust are turned into asset: URLs here. */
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

  const openTargetCallbacks = [];
  const dragDropCallbacks = [];

  window.viewer = {
    getInitialState: () => invoke('get_initial_state'),
    startWindowDrag: () => {
      try {
        const win = T.window && T.window.getCurrentWindow
          ? T.window.getCurrentWindow() : null;
        if (win && win.startDragging) return win.startDragging();
      } catch { /* drag is best-effort */ }
      return Promise.resolve();
    },
    takePendingTarget: () => invoke('take_pending_target'),
    saveSettings: (partial) => invoke('save_settings', { partial }),
    resolveTarget: (targetPath) => invoke('resolve_target', { targetPath }).then(withPageUrls),
    startScan: (dir, generation, basis, order, parseTags) => invoke('start_scan', { dir, generation, basis, order, parseTags }),
    cancelScan: () => invoke('cancel_scan'),
    cancelExtract: () => invoke('cancel_extract'),
    onScanChunk: (cb) => { T.event.listen('scan-chunk', (e) => cb(e.payload)); },
    onScanDone: (cb) => { T.event.listen('scan-done', (e) => cb(e.payload)); },
    onScanError: (cb) => { T.event.listen('scan-error', (e) => cb(e.payload)); },
    onScanIndex: (cb) => { T.event.listen('scan-index', (e) => cb(e.payload)); },
    cacheFolderIndex: (dir, basis, order, parseTags, total, sections) =>
      invoke('cache_folder_index', { dir, basis, order, parseTags, total, sections }),
    openBook: (item) => invoke('open_book', { item }).then(withPageUrls),
    // Streaming archives: extract only the requested pages. nestedEntry
    // names an archive-inside-the-archive entry (item.nestedEntry) whose
    // pages are being read; null for ordinary books.
    getPages: (archivePath, requests, nestedEntry) => invoke('get_pages', {
      archivePath, requests, nestedEntry: nestedEntry || null,
    }).then((pages) => pages.map((pg) => ({
      index: pg.index,
      url: pg.path ? convertFileSrc(pg.path) : null,
      notice: pg.notice || null,
    }))),
    cancelPages: () => invoke('cancel_pages'),
    // Filename decoding for legacy archives: 'auto'|'cp949'|'sjis'|'gbk'|'utf8'.
    setFilenameEncoding: (enc) => invoke('set_filename_encoding', { enc }),
    // Archive passwords: submitPassword adds one to the backend session
    // list; setSessionPasswords seeds it (remembered passwords at start).
    // open_book/resolve_target/get_pages reject with a string starting
    // PASSWORD_REQUIRED or PASSWORD_WRONG when a password is needed.
    submitPassword: (pw) => invoke('submit_password', { pw }),
    setSessionPasswords: (list) => invoke('set_session_passwords', { list: list || [] }),
    // Remembered passwords: stored DPAPI-wrapped by the backend.
    rememberPassword: (pw) => invoke('remember_password', { pw }),
    forgetPasswords: () => invoke('forget_passwords'),
    // Covers now come from the thumbnail DB as data URLs; a plain file
    // path (rare fallback) still goes through convertFileSrc.
    // stage 'preview' (160px, fast fill) then 'full' (480px upgrade);
    // resolves {url, quality} where quality says what actually came back.
    getCover: (item, generation, stage) => invoke('get_cover', { item, generation, stage })
      .then((res) => {
        if (!res || !res.url) return null;
        return {
          url: res.url.startsWith('data:') ? res.url : convertFileSrc(res.url),
          quality: res.quality || 'full',
        };
      }),
    cancelCovers: () => invoke('cancel_covers'),
    refreshCover: (item) => invoke('refresh_cover', { item }),
    // Thumbnail DB: wipe, usage stats, and per-page drawer thumbnails.
    // get_page_thumb takes individual Option params, so args is spread
    // as the invoke payload (all keys always present, nulls included).
    clearThumbs: () => invoke('clear_thumbs'),
    thumbStats: () => invoke('thumb_stats'),
    getPageThumb: (args) => invoke('get_page_thumb', args),
    openDialog: (kind, title) => invoke('open_dialog', { kind, title }),
    // LUT preview: read one user-picked .cube as text (size-capped
    // in the backend); parsing/applying is frontend-only.
    readLutFile: (path) => invoke('read_lut_file', { path }),
    toggleFullscreen: () => invoke('toggle_fullscreen'),
    registerContextMenu: () => invoke('register_context_menu'),
    unregisterContextMenu: () => invoke('unregister_context_menu'),
    contextMenuStatus: () => invoke('context_menu_status'),
    clearCache: () => invoke('clear_cache'),
    // Per-book progress (absorbs the single resume slot) +
    // per-folder view state (basis/order).
    getResume: () => invoke('get_resume'),
    getProgressList: () => invoke('get_progress_list'),
    saveResume: (slot) => invoke('save_resume', { slot }),
    deleteProgress: (key) => invoke('delete_progress', { key }),
    clearResume: () => invoke('clear_resume'),
    getFolderView: (key) => invoke('get_folder_view', { key }),
    saveFolderView: (key, basis, order) => invoke('save_folder_view', { key, basis, order }),
    // Per-book settings overrides (v2.4.0): one JSON row per book.
    getBookSettings: (key) => invoke('get_book_settings', { key }),
    saveBookSettings: (key, data) => invoke('save_book_settings', { key, data }),
    clearBookSettings: (key) => invoke('clear_book_settings', { key }),
    openLog: () => invoke('open_log'),
    openSupportLink: () => invoke('open_support_link'),
    openVideo: (path) => invoke('open_video', { path }),
    // Delete (v2.0.0): plan first for the confirmation summary, then
    // delete (recycle bin unless permanent). Results carry per-item
    // errorKind tokens the UI localizes.
    planDelete: (items, pairDelete) => invoke('plan_delete', { items, pairDelete: !!pairDelete }),
    deleteItems: (items, permanent, pairDelete) => invoke('delete_items', { items, permanent, pairDelete: !!pairDelete }),
    renameItems: (pairs) => invoke('rename_items', { pairs }),
    revealInExplorer: (path) => invoke('reveal_in_explorer', { path }),
    listArchiveEntries: (path) => invoke('list_archive_entries', { path }),
    pathsExist: (paths) => invoke('paths_exist', { paths }),
    // Photo culling + plugins (v2.8.0).
    getPhotoMarks: (paths) => invoke('get_photo_marks', { paths }),
    setPhotoMark: (path, rating, flag, writeXmp, flagChanged) =>
      invoke('set_photo_mark', { path, rating, flag, writeXmp: !!writeXmp, flagChanged: !!flagChanged }),
    getExif: (path) => invoke('get_exif', { path }),
    getPhotoImage: (path) => invoke('get_photo_image', { path })
      .then((res) => (res && res.ok && res.path
        ? { ok: true, url: convertFileSrc(res.path) } : res)),
    pluginStatus: () => invoke('plugin_status'),
    downloadPlugin: (kind) => invoke('download_plugin', { kind }),
    checkUpdate: () => invoke('check_update'),
    downloadUpdate: () => invoke('download_update'),
    convertArchive: (item) => invoke('convert_archive', { item }),
    convertPreview: (item) => invoke('convert_preview', { item }),
    cancelConvert: () => invoke('cancel_convert'),
    onConvertProgress: (cb) => { T.event.listen('convert-progress', (e) => cb(e.payload)); },
    onPluginProgress: (cb) => { T.event.listen('plugin-progress', (e) => cb(e.payload)); },
    logEvent: (message) => invoke('log_event', { message }).catch(() => {}),
    // HTML5 drop files carry no path in Tauri; native drag-drop below does.
    getPathForFile: () => null,
    onExtractProgress: (cb) => { T.event.listen('extract-progress', (e) => cb(e.payload)); },
    onOpenTarget: (cb) => {
      openTargetCallbacks.push(cb);
      T.event.listen('open-target', (e) => cb(e.payload));
    },
    onDragDrop: (cb) => { dragDropCallbacks.push(cb); },
    onFullscreenChanged: (cb) => { T.event.listen('fullscreen-changed', (e) => cb(e.payload)); },
  };

  // Native drag & drop: Tauri reports real filesystem paths.
  try {
    const webview = T.webviewWindow.getCurrentWebviewWindow();
    webview.onDragDropEvent((event) => {
      const { type, paths } = event.payload;
      for (const cb of dragDropCallbacks) cb(type, paths || []);
      if (!dragDropCallbacks.length && type === 'drop' && paths.length) {
        for (const cb of openTargetCallbacks) cb(paths[0]);
      }
    });
  } catch (err) { /* drag-drop unavailable; other entry points still work */ }
})();
