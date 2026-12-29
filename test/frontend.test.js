'use strict';
/* Static regression checks for reader UI bugs that only showed on
   Windows (cursor vanishing in a window, original-size alignment,
   click zones blocking drag). These guard the invariants, not pixels. */
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const root = path.join(__dirname, '..');
// Windows checkouts may convert LF to CRLF (core.autocrlf); static
// source assertions must not depend on checkout line endings.
const readText = (file) =>
  fs.readFileSync(file, 'utf8').replace(/\r\n/g, '\n');
const css = readText(path.join(root, 'src/styles.css'), 'utf8');
const moduleFiles = fs.readdirSync(path.join(root, 'src/js'))
  .filter((f) => f.endsWith('.js')).sort();
const app = moduleFiles
  .map((f) => readText(path.join(root, 'src/js', f), 'utf8'))
  .join('\n');
const html = readText(path.join(root, 'src/index.html'), 'utf8');

// Cursor: menu hiding must never hide the pointer; only the
// fullscreen+idle class may.
assert.ok(!/body\.ui-hidden\s*\{[^}]*cursor:\s*none/.test(css),
  'ui-hidden must not hide cursor');
assert.ok(/body\.cursor-hidden\s*\{[^}]*cursor:\s*none/.test(css),
  'cursor-hidden class exists');
assert.ok(app.includes('onFullscreenChanged'), 'fullscreen state tracked');
assert.ok(app.includes("if (!isFullscreen) return;"), 'cursor timer fullscreen-only');

// Original size: centered via auto margins (safe centering), initial
// scroll centered once per page.
// of-type, not child: the LUT overlay canvas is a stage sibling.
assert.ok(css.includes('#bookStage.fit-original img:only-of-type'), 'single page centered');
assert.ok(css.includes('#bookStage.fit-original.spread img:first-of-type'), 'spread pair centered');
assert.ok(app.includes('centerOriginalStage'), 'initial center scroll');
assert.ok(!/#bookStage\.fit-original\s*\{[^}]*justify-content:\s*center/.test(css),
  'no unsafe flex centering that clips overflow');

// Click zones must not block drag-scroll; side click handled unified.
assert.ok(/\.click-zone\s*\{[^}]*pointer-events:\s*none/.test(css),
  'click zones pointer-events none');
assert.ok(app.includes('sidePress'), 'unified side-click handler');

// Freeze mitigations.
assert.ok(!/\.floating-bar\s*\{[^}]*backdrop-filter/.test(css),
  'no backdrop blur on reader bars over huge pages (v2.7.0 glass split)');
assert.ok(app.includes("settings.fit === 'original') return;"),
  'no full-size preload decode in original fit');

// Settings categories: tabs for all six, sections tagged, ids unique.
for (const cat of ['general', 'book', 'webtoon', 'thumbs', 'shortcuts', 'advanced']) {
  assert.ok(html.includes(`role="tab" aria-selected="false" data-cat="${cat}"`), `tab ${cat}`);
  assert.ok(html.includes(`settings-section" data-cat="${cat}"`), `section ${cat}`);
}
assert.ok(html.includes('id="settingsSearch"'), 'settings search');
const ids = [...html.matchAll(/ id="([^"]+)"/g)].map((m) => m[1]);
assert.strictEqual(new Set(ids).size, ids.length, 'no duplicate ids');
// Every settings control id the JS binds still exists.
for (const id of ['setParseNameTags', 'setModePref',
  'setCoverAlone', 'setWebtoonWidth', 'setScrollPreset',
  'setThumbEncrypt', 'clearThumbsBtn', 'registerMenuBtn', 'openLogBtn']) {
  assert.ok(ids.includes(id), `setting control ${id} present`);
}

// Icon toolbar: icon buttons with tooltip/aria, active state styling.
for (const id of ['modeBtn', 'spreadBtn', 'directionBtn', 'fitBtn',
  'prevVolumeBtn', 'nextVolumeBtn']) {
  const tag = html.match(new RegExp(`<button id="${id}"[^>]*>`))[0];
  assert.ok(tag.includes('icon-btn'), `${id} icon button`);
  assert.ok(tag.includes('aria-label'), `${id} aria-label`);
  assert.ok(tag.includes('title='), `${id} tooltip`);
}
assert.ok(css.includes('.icon-btn.active'), 'active icon state');
  // v2.2.0: toolbar/settings dedup — frequent toggles live only
  // on toolbars, not duplicated in settings.
  for (const id of ['setLibraryMetaInfo', 'setDirection', 'setSpread',
    'setFit', 'setMagnifier']) {
    assert.ok(!ids.includes(id), `${id} not duplicated in settings`);
  }
  for (const id of ['metaToggleBtn', 'directionBtn', 'spreadBtn',
    'fitBtn', 'magnifierBtn']) {
    assert.ok(ids.includes(id), `${id} on toolbar`);
  }
assert.ok(!html.includes('⏮ 이전 권') && !html.includes('다음 권 ⏭'),
  'volume buttons icon-only');

// Naming: page/scroll, not book/webtoon, in user-facing strings.
assert.ok(!html.includes('웹툰 모드') && !html.includes('책 모드'), 'renamed modes');
assert.ok(html.includes('페이지 넘김') && html.includes('세로 스크롤'), 'new mode names');
// Fit lives on the reader toolbar (cycle button), not settings.
assert.ok(!html.includes('id="setFit"'), 'no fit control in settings');
// Mode-context rows + contextual toolbar.
assert.ok(html.includes('data-context="page"') && html.includes('data-context="scroll"'),
  'context rows tagged');
assert.ok(app.includes('applyModeContext'), 'settings context applied');
assert.ok(app.includes("els.fitBtn.classList.toggle('hidden', isWebtoon || isText)"),
  'page-only toolbar buttons hidden in scroll mode');


// v1.3.1 audit fixes.
// About/license section + version display.
assert.ok(html.includes('data-cat="about"'), 'about tab');
assert.ok(html.includes('id="appVersion"'), 'app version shown');
assert.ok(html.includes('7-Zip') && html.includes('LGPL')
  && html.includes('https://www.7-zip.org/'), '7-Zip LGPL notice');
assert.ok(html.includes('id="crateLicenses"'), 'crate license list embedded');
// Search-empty state with clear button.
assert.ok(html.includes('id="emptyClearSearchBtn"'), 'clear search button');
assert.ok(app.includes('검색 결과 없음'), 'search-miss empty text');
// Keyboard access: focusable items/chips/thumbs + focus-visible outline.
assert.ok(app.includes("el.tabIndex = 0") && app.includes("chip.tabIndex = 0")
  && app.includes("thumb.tabIndex = 0"), 'keyboard-focusable items');
assert.ok(css.includes(':focus-visible'), 'focus-visible outline');
// Toast wraps and stays proportionally longer.
assert.ok(/\/\/#toast/.test(css) || css.includes('#toast {'), 'toast style');
assert.ok(/#toast \{[^}]*max-width/.test(css) && /#toast \{[^}]*pre-wrap/.test(css),
  'toast max-width/wrap');
assert.ok(app.includes('2400 + String(msg).length'), 'toast duration by length');
// Raw errors never toasted: friendly mapping everywhere.
assert.ok(app.includes('function friendlyError'), 'friendly error mapping');
assert.ok(!/toast\(`[^`]*\$\{err\.message/.test(app), 'no raw error in toast');
// Loading label neutral + Esc cancels loading.
assert.ok(!app.includes('압축파일 목록 조회 중'), 'neutral loading label');
assert.ok(app.includes("$('loadingCancelBtn').click()"), 'Esc cancels loading');
// Modifier guard: Ctrl+F must not fullscreen.
assert.ok(app.includes('if (e.ctrlKey || e.metaKey || e.altKey) return;'),
  'character shortcuts ignore modifiers');
// Shortcut help: ONE source (shortcuts.js) renders both the
// settings tab and the overlay; index.html only carries shells.
assert.ok(html.includes('id="settingsShortcutTable"')
  && html.includes('id="helpShortcutTable"'), 'shortcut table shells');
assert.ok(app.includes('renderShortcutTables'), 'shortcut tables rendered');
{
  const shortcutsSrc = readText(
    path.join(root, 'src/js/shortcuts.js'), 'utf8');
  const controlsSrc = readText(
    path.join(root, 'src/js/controls.js'), 'utf8');
  // Every key the handler implements is documented (the self-review
  // found 11 undocumented: Ctrl+,, B, ., S, I, V, U, C, E, Shift+E,
  // 1, =/_, Shift+Space, library Home/End).
  const documented = [...shortcutsSrc.matchAll(/\['[a-zA-Z0-9_.]+', '([^']+)'\]/g)]
    .map((m) => m[1]).join(' ');
  for (const key of ['Ctrl+,', 'B', '.', 'S', 'I', 'V', 'U', 'C', 'E',
    'Shift+E', '1', '=', '_', 'Shift+Space', 'Home', 'End', 'Shift+R',
    'Ctrl+O', 'Ctrl+F', 'Ctrl+A', 'F2', 'Del', 'Ctrl+V', 'Tab', 'Esc']) {
    assert.ok(documented.includes(key), `shortcut ${key} documented`);
  }
  // And the handler really implements the previously-missing set.
  for (const probe of ["e.key === ','", "k === 'b'", "k === 's'",
    "k === 'i'", "k === 'v'", "k === 'u'", "=== 'c'", "=== 'e'",
    "e.key === '.'", "case '=':", "case '_':", 'e.shiftKey']) {
    assert.ok(controlsSrc.includes(probe), `handler implements ${probe}`);
  }
}
// aria-pressed only on true toggles; fit segments are radios.
assert.ok(!app.includes("seg.setAttribute('aria-pressed'"), 'segments not aria-pressed');
assert.ok(app.includes("seg.setAttribute('aria-checked'"), 'segments aria-checked');
assert.ok(app.includes('btn.removeAttribute(\'aria-pressed\')'), 'cycle btn no aria-pressed');
// Disabled states + aria-labels + settings no-result.
assert.ok(app.includes("$('libUpBtn').disabled"), 'up button disabled state');
assert.ok(app.includes("$('prevPageBtn').disabled")
  && app.includes("$('nextPageBtn').disabled"), 'page buttons disabled state');
for (const id of ['settingsCloseBtn', 'helpCloseBtn', 'libSettingsBtn', 'viewToggleBtn']) {
  const tag = html.match(new RegExp(`<button id="${id}"[^>]*>`))[0];
  assert.ok(tag.includes('aria-label'), `${id} aria-label`);
}
assert.ok(html.includes('id="settingsNoResult"'), 'settings search no-result');
// trimStrength default matches backend (24).
assert.ok(app.includes('trimStrength: 24'), 'trimStrength default 24');

console.log('frontend.test.js: all passed');

// v1.3.2 security audit fixes.
const bridge = readText(path.join(root, 'src/bridge.js'), 'utf8');
const conf = JSON.parse(readText(
  path.join(root, 'src-tauri/tauri.conf.json'), 'utf8'));
assert.ok(!app.includes('innerHTML') && !bridge.includes('innerHTML'),
  'no innerHTML anywhere (DOM API only)');
assert.ok(!/settings\.savedPasswords(?!\s*;)/.test(app.replace('delete settings.savedPasswords;', '')),
  'frontend never holds saved passwords');
assert.ok(bridge.includes('remember_password') && bridge.includes('forget_passwords'),
  'password storage via backend DPAPI commands');
assert.ok(!conf.app.security.csp.includes("script-src 'self' 'unsafe-inline'"),
  'CSP script-src has no unsafe-inline');
assert.ok(conf.app.security.csp.includes("script-src 'self'"), 'CSP script-src self');
assert.deepStrictEqual(conf.app.security.assetProtocol.scope, [],
  'asset scope empty statically (runtime allow-list only)');
assert.ok(app.includes('res.ok') && app.includes('캐시 일부 삭제 실패'),
  'clearCache failure surfaced');
console.log('frontend.test.js: v1.3.2 checks passed');

// v1.3.3: library scroll/selection restore, fit upscale, thumb size.
// Navigation state is captured before leaving and restored on return;
// search/sort reset to the top instead.
assert.ok(app.includes('libraryNavStates'), 'nav state stack');
assert.ok(app.includes('captureLibraryState(item.id)'), 'capture on item open');
assert.ok(app.includes('scheduleLibraryRestore'), 'async restore scheduling');
assert.ok(app.includes('pendingLibraryRestore'), 'pending restore during scan');
assert.ok(app.includes("renderLibrary({ resetScroll: true })"),
  'search/sort reset scroll');
assert.ok(app.includes("openLibrary(reader.parentPath,\n        { restore: true"),
  'reader back restores parent list');
assert.ok(app.includes('state.selectedId = reader.item.id'),
  'selection follows current volume');
assert.ok(css.includes('.lib-item.selected'), 'selected highlight');
assert.ok(app.includes("focus({ preventScroll: true })"), 'focus restore');
// Fit modes enlarge small pages; only original / no-upscale opt-in
// keeps natural size. Scroll mode already width-fills.
assert.ok(/#bookStage\.fit-screen img \{[^}]*width:\s*100%[^}]*height:\s*100%/.test(css),
  'fit-screen upscales');
assert.ok(/#bookStage\.fit-width img \{[^}]*width:\s*100%/.test(css),
  'fit-width upscales');
assert.ok(/#bookStage\.fit-height img \{[^}]*height:\s*100%/.test(css),
  'fit-height upscales');
assert.ok(css.includes('#bookStage.no-upscale.fit-screen img'),
  'no-upscale opt-in caps fit-screen');
assert.ok(app.includes('noUpscale: false'), 'no-upscale default off');
assert.ok(/#webtoonStage img \{[^}]*width:\s*100%/.test(css),
  'scroll mode width-fills (upscales)');
// Thumbnail size slider + Ctrl+wheel, persisted, anchor-preserving.
assert.ok(html.includes('id="setLibraryThumbSize"'), 'thumb size slider');
assert.ok(/id="setLibraryThumbSize"[^>]*min="80"[^>]*max="360"/.test(html),
  'thumb size wide range');
assert.ok(app.includes('libraryThumbSize: 170'), 'thumb size default');
assert.ok(app.includes('setLibraryThumbSize'), 'thumb size setter');
assert.ok(app.includes("els.libraryMain.addEventListener('wheel'"),
  'ctrl+wheel on library');
assert.ok(css.includes('var(--lib-thumb-size)'), 'grid driven by thumb size var');
assert.ok(app.includes('shortcut.libCtrlWheelKey'),
  'ctrl+wheel in shortcut help source');
console.log('frontend.test.js: v1.3.3 checks passed');

// v1.4.0: ES module split + library virtualization + scroll pooling
// + display-downscale (maxDim) wiring.
assert.ok(html.includes('<script type="module" src="js/main.js"></script>'),
  'module entry point');
assert.ok(!fs.existsSync(path.join(root, 'src/app.js')), 'app.js split away');
for (const file of moduleFiles) {
  const lines = readText(path.join(root, 'src/js', file), 'utf8')
    .split('\n').length;
  // i18n.js is string tables; it grows with every UI string.
  const cap = file === 'i18n.js' ? 1370 : 900; // v2.8.0 culling/plugin, v2.9.0 LibRaw notice, LUT preview strings
  assert.ok(lines <= cap, `${file} under ${cap} lines (${lines})`);
}
assert.ok(app.includes('virtualWindow('), 'library window math used');
assert.ok(app.includes('poolRange('), 'scroll pool math used');
assert.ok(app.includes('maxDim'), 'maxDim request wiring');
assert.ok(app.includes('desiredVariant'), 'variant selection');
assert.ok(app.includes('scheduleSettingsInit'), 'settings init deferred');
console.log('frontend.test.js: v1.4.0 static checks passed');

// v1.5.0: basis segment + order select, index rail, meta toggle,
// single-slot resume, per-folder view state.
assert.ok(html.includes('id="basisSegment"'), 'basis segment');
for (const basis of ['filename', 'title', 'author']) {
  assert.ok(html.includes(`data-basis="${basis}"`), `basis ${basis}`);
}
for (const order of ['asc', 'desc', 'mtimeDesc', 'mtimeAsc']) {
  assert.ok(html.includes(`<option value="${order}"`), `order ${order}`);
}
assert.ok(!html.includes('value="filenameDesc"'), 'legacy sort options gone');
assert.ok(html.includes('id="indexRail"') && html.includes('id="indexBubble"'),
  'index rail + bubble');
assert.ok(html.includes('id="metaToggleBtn"'), 'meta quick toggle');
assert.ok(!html.includes('id="resumeBar"'), 'resume chip gone (v2.6.0 progress bar)');
assert.ok(html.includes('id="setResumeEnabled"')
  && html.includes('id="clearResumeBtn"'), 'resume setting + clear');
assert.ok(app.includes('r >= 1.9'), 'mode detection threshold 1.9 (portrait illustration stays book)');
assert.ok(app.includes('getBookSettings') && app.includes('saveBookSettings'),
  'per-book settings row wired');
assert.ok(app.includes('getFolderView') && app.includes('saveFolderView'),
  'per-folder view wiring');
assert.ok(app.includes('jumpToIndexGroup'), 'index jump');
assert.ok(app.includes('scheduleResumeSave'), 'resume save hook');
assert.ok(css.includes('#indexRail'), 'rail style');
console.log('frontend.test.js: v1.5.0 static checks passed');
assert.ok(app.includes('applyBackendIndex'), 'backend index wiring');
assert.ok(app.includes('onScanIndex'), 'scan-index event');
assert.ok(app.includes('cacheFolderIndex'), 'index cache on basis change');
assert.ok(css.includes('#indexRail.collecting'), 'collecting rail style');
assert.ok(app.includes("queueCover(el, 'full')"), 'cover upgrade queue');
assert.ok(app.includes('COVER_CONCURRENCY = 4'), 'cover concurrency 4');
assert.ok(app.includes("rootMargin: '1200px 0px'"), 'cover prefetch margin');
console.log('frontend.test.js: v1.6.0 static checks passed');

// v2.0.0 ViewShelf: i18n, delete UI, direction/boundary wiring.
{
  const bridgeText = readText(path.join(root, 'src/bridge.js'), 'utf8');
  const coreText = readText(path.join(root, 'src/core.js'), 'utf8');
  assert.ok(html.includes('<title>ViewShelf</title>'), 'ViewShelf title');
  // No stale static version: placeholder until the backend reports.
  assert.ok(html.includes('ViewShelf <span id="appVersion">—</span>'),
    'app version placeholder, filled from backend');
  assert.ok(!html.includes('vendor/License-7zip.txt'),
    'no nonexistent license path reference');
  assert.ok(html.includes('about.appLicenseBody') && app.includes('MIT License'),
    'app MIT notice in about');
  for (const text of [html, app, bridgeText, coreText]) {
    assert.ok(!text.includes('코믹 뷰어'), 'old name gone');
  }
  for (const id of ['setLanguage', 'selectionBar', 'selectionCount',
    'selectionDeleteBtn', 'selectionClearBtn', 'deleteOverlay',
    'deleteTitle', 'deleteMessage', 'deleteConfirmBtn', 'deleteCancelBtn',
    'itemContextMenu']) {
    assert.ok(ids.includes(id), `v2 element ${id}`);
  }
  assert.ok((html.match(/data-i18n/g) || []).length > 150, 'i18n attributes');
  assert.ok(bridgeText.includes("['plan_delete',"), 'plan_delete bridge');
  assert.ok(bridgeText.includes("['delete_items',"), 'delete_items bridge');
  assert.ok(bridgeText.includes("['reveal_in_explorer',"), 'reveal bridge');
  assert.ok(app.includes('turnDeltaForSide'), 'direction rule wired');
  assert.ok(app.includes('boundaryAction'), 'boundary arm wired');
  assert.ok(app.includes('requestDeleteSelection'), 'delete selection wired');
  assert.ok(app.includes('applyI18n'), 'applyI18n wired');
  assert.ok(css.includes('.lib-item.multi-selected'), 'multi-selected style');
  assert.ok(css.includes('#deleteOverlay') && css.includes('#itemContextMenu')
    && css.includes('.danger-btn'), 'delete/menu styles');
  console.log('frontend.test.js: v2.0.0 static checks passed');
}

// v2.1.0: selection mode, rubber band, inline rename wiring.
{
  for (const id of ['selectionModeBtn', 'rubberBand', 'inlineRenameBar',
    'inlineRenameSummary', 'inlineRenameApplyBtn',
    'inlineRenameCancelBtn']) {
    assert.ok(ids.includes(id), `v2.1 element ${id}`);
  }
  assert.ok(app.includes('rubberBandIndices'), 'rubber band geometry wired');
  // v2.1.1 regression: auto-scroll edge detection must use the
  // viewport clientY, not content-space y (which made the band
  // auto-scroll and stretch over every row).
  assert.ok(app.includes('clientY: point.clientY')
    && app.includes('bandDrag.clientY = point.clientY')
    && !app.includes('clientY: point.y')
    && !app.includes('bandDrag.clientY = point.y'),
  'rubber band auto-scroll uses clientY');
  assert.ok(app.includes('setSelectionModeUi'), 'selection mode toggle');
  assert.ok(app.includes('select-check'), 'cell checkboxes');
  assert.ok(app.includes('startInlineRename'), 'inline rename wired');
  assert.ok(app.includes('fillInlineFromText'), 'paste fill wired');
  assert.ok(css.includes('#rubberBand') && css.includes('.select-check')
    && css.includes('.rename-changed') && css.includes('#inlineRenameBar'),
    'v2.1 styles');
  assert.ok(ids.includes('libFullscreenBtn'), 'library fullscreen button');
  assert.ok(app.includes('exit-fullscreen'), 'Esc exits fullscreen');
  assert.ok(app.includes('fullscreen.entered'), 'fullscreen exit hint toast');
  assert.strictEqual((html.match(/shortcut-table/g) || []).length, 2,
    'grouped shortcut table in settings + help');
  assert.ok(app.includes('shortcut.group.reading')
    && app.includes('shortcut.group.file'), 'shortcut groups in source');
  console.log('frontend.test.js: v2.1.0 static checks passed');
}

// v2.3.0: batch rename dialog is an editable sheet, not a preview.
{
  assert.ok(ids.includes('renameSheet') && ids.includes('renameSheetWrap'),
    'rename sheet elements');
  // Scoped to the rename sheet: LUT 미리보기 elsewhere is fine.
  const renameHtml = html.slice(html.indexOf('id="renameSheetWrap"'));
  assert.ok(!renameHtml.includes('미리보기') && !html.includes('rename.preview'),
    'no preview wording in rename dialog');
  assert.ok(app.includes('rename-sheet-input') && app.includes('pasteIntoSheet')
    && app.includes('manualSheetIds'), 'editable sheet wiring');
  assert.ok(css.includes('.rename-row.changed')
    && css.includes('.rename-row.sheet-selected')
    && css.includes('.rename-sheet-input.invalid'), 'sheet styles');
  console.log('frontend.test.js: v2.3.0 static checks passed');
}

// v2.3.0: compact toolbars — overflow menus, short labels, plain tone.
{
  for (const id of ['basisSortBtn', 'basisSortMenu', 'libMoreBtn',
    'libMoreMenu', 'readerMoreBtn', 'readerMoreMenu']) {
    assert.ok(ids.includes(id), `toolbar menu ${id}`);
  }
  const libBar = html.slice(html.indexOf('id="libraryBar"'),
    html.indexOf('id="libraryBody"'));
  assert.ok(libBar.indexOf('id="selectionModeBtn"')
    > libBar.indexOf('id="libMoreMenu"'), 'selection mode folded into more menu');
  assert.ok(libBar.indexOf('id="metaToggleBtn"')
    > libBar.indexOf('id="libMoreMenu"'), 'meta toggle folded into more menu');
  assert.ok(libBar.indexOf('id="basisSegment"')
    > libBar.indexOf('id="basisSortMenu"'), 'basis folded into basis/sort menu');
  assert.ok(html.includes('data-i18n="library.openShort"'),
    'folder open button short label (icon + 열기)');
  assert.ok(app.includes('setupBarMenu'), 'overflow menu wiring');
  assert.ok(!app.includes('열어줘') && !app.includes('해줘'),
    'no conversational tone in UI strings');
  console.log('frontend.test.js: v2.3.0 toolbar/tone static checks passed');
}

// v2.3.0: filename encoding is per-book; settings details folded.
{
  assert.ok(!ids.includes('setFilenameEncoding'),
    'global encoding setting removed');
  assert.ok(ids.includes('bookEncodingSelect'),
    'per-book encoding in reader more menu');
  assert.ok(html.indexOf('id="bookEncodingSelect"')
    > html.indexOf('id="readerMoreMenu"'), 'encoding inside reader menu');
  assert.ok(app.includes('setBookOverride({ encoding: enc })'),
    'per-book encoding wiring');
  assert.ok((html.match(/settings-advanced/g) || []).length >= 2,
    'scroll/thumb details folded');
  console.log('frontend.test.js: v2.3.0 encoding/settings static checks passed');
  assert.ok(css.includes('.edge-zone { position: absolute; left: 0; right: 0; height: 56px'),
    'reader menu hover edge is 56px');
}

// v2.4.0: drag rescroll fix — incremental drag, external-shift
// aware scroll animation, stale-velocity guard, placeholder ratio.
{
  assert.ok(app.includes('appliedDy') && app.includes('applyDragDelta'),
    'drag applies incremental delta');
  assert.ok(!app.includes('drag.scrollTop - dy'),
    'absolute drag positioning gone');
  assert.ok(app.includes('scrollAnim.lastSet'),
    'scroll animation tracks external compensation');
  assert.ok(app.includes('performance.now() - drag.lastT > 80'),
    'stale inertia velocity guard');
  assert.ok(app.includes('img.style.height = `${h}px`'),
    'placeholder explicit recorded height (v2.7.2 virtualization)');
  console.log('frontend.test.js: v2.4.0 drag rescroll static checks passed');
}

// v2.4.0: per-book settings overrides (global default < book row).
{
  const bridgeText = readText(path.join(root, 'src/bridge.js'), 'utf8');
  assert.ok(bridgeText.includes('getBookSettings')
    && bridgeText.includes('saveBookSettings')
    && bridgeText.includes('clearBookSettings'), 'book settings bridge');
  assert.ok(!bridgeText.includes('getBookMode')
    && !bridgeText.includes('getBookEncoding'),
    'legacy per-book bridges unified away');
  for (const id of ['bookCoverAlone', 'bookSpreadOffset', 'bookTrimMargins',
    'bookTrimStrength', 'bookBrightness', 'bookContrast', 'bookGamma',
    'bookGrayscale', 'bookInvert', 'bookSettingsResetAll']) {
    assert.ok(html.includes(`id="${id}"`), `book override control ${id}`);
    assert.ok(html.indexOf(`id="${id}"`) > html.indexOf('id="readerMoreMenu"'),
      `${id} inside reader more menu`);
  }
  for (const group of ['mode', 'encoding', 'cover', 'trim', 'adjust']) {
    assert.ok(html.includes(`data-reset-group="${group}"`),
      `per-group reset ${group}`);
    assert.ok(html.includes(`data-override-dot="${group}"`),
      `override dot ${group}`);
  }
  assert.ok(app.includes('effectiveValue') && app.includes('clearAllBookOverrides'),
    'effective settings + reset-all wiring');
  assert.ok(css.includes('#readerMoreBtn.has-override'),
    'override indicator on more button');
  console.log('frontend.test.js: v2.4.0 book override static checks passed');
}

(async () => {
  const {
    libraryMetrics, virtualWindow, itemRowTop, rubberBandIndices,
    pageTops, currentPageAt, poolRange, bucketMaxDim, heightCorrectionDelta,
    thumbWindow, thumbCellLeft, webtoonSpacers,
  } = await import('../src/js/virtual.js');

  // --- virtual window invariants ---
  const metrics = libraryMetrics({ containerWidth: 1568, thumbSize: 170, mode: 'grid' });
  assert.strictEqual(metrics.cols, 8);
  for (const scrollTop of [0, 5000, 335670, 6700000]) {
    const win = virtualWindow({
      count: 20000, cols: metrics.cols, cellH: metrics.cellH,
      gap: metrics.gap, scrollTop, viewportH: 900, overscanPx: 700,
    });
    // Rendered cells bounded regardless of total count.
    assert.ok(win.end - win.start <= 96,
      `window bounded at ${scrollTop}: ${win.end - win.start}`);
    assert.ok(win.start >= 0 && win.end <= 20000 && win.start < win.end);
    // Spacer math preserves total scroll height exactly.
    const windowH = (win.endRow - win.startRow + 1) * metrics.cellH
      + (win.endRow - win.startRow) * metrics.gap;
    assert.ok(Math.abs(win.topPad + windowH + win.bottomPad
      - win.totalHeight) < 1e-6, 'spacers sum to total height');
    // Viewport rows are inside the window.
    const rel = Math.max(0, scrollTop - 16);
    const firstRow = Math.min(win.rows - 1, Math.floor(rel / metrics.rowPitch));
    assert.ok(win.startRow <= firstRow && firstRow <= win.endRow);
  }
  const midWin = virtualWindow({
    count: 20000, cols: metrics.cols, cellH: metrics.cellH, gap: metrics.gap,
    scrollTop: 100000, viewportH: 900, overscanPx: 700,
  });
  console.log(`virtualization: 20000 items -> ${midWin.end - midWin.start} cells `
    + `(grid, thumb 170, 1600x900)`);
  const listMetrics = libraryMetrics({ containerWidth: 1568, thumbSize: 170, mode: 'list' });
  const listWin = virtualWindow({
    count: 20000, cols: listMetrics.cols, cellH: listMetrics.cellH,
    gap: listMetrics.gap, scrollTop: 100000, viewportH: 900, overscanPx: 700,
  });
  assert.ok(listWin.end - listWin.start <= 40, 'list window bounded');
  console.log(`virtualization: 20000 items -> ${listWin.end - listWin.start} cells (list)`);
  assert.deepStrictEqual(
    virtualWindow({ count: 0, cols: 8, cellH: 300, gap: 16, scrollTop: 0, viewportH: 900 }).end,
    0);
  assert.strictEqual(itemRowTop(16, 8, 100), 216);

  // --- thumbnail drawer window (v2.7.2) ---
  for (const scrollLeft of [0, 80000, 799000]) {
    const win = thumbWindow({ count: 10000, scrollLeft, viewportW: 1600 });
    assert.ok(win.end - win.start <= 40,
      `drawer window bounded at ${scrollLeft}: ${win.end - win.start}`);
    assert.ok(win.start >= 0 && win.end <= 10000);
    // Visible cells are inside the window.
    const firstVisible = Math.max(0, Math.floor((scrollLeft - 12) / 80));
    assert.ok(win.start <= firstVisible && firstVisible < win.end);
  }
  assert.strictEqual(thumbWindow({ count: 0, scrollLeft: 0, viewportW: 1600 }).end, 0);
  assert.strictEqual(thumbCellLeft(0), 12);
  assert.strictEqual(thumbCellLeft(1), 92);
  const thumbTotal = thumbWindow({ count: 10000, scrollLeft: 0, viewportW: 1600 }).totalWidth;
  assert.strictEqual(thumbTotal, 24 + 10000 * 72 + 9999 * 8);

  // --- webtoon spacer math (v2.7.2) ---
  {
    const hs = Array.from({ length: 1000 }, () => 1000);
    const ts = pageTops(hs, 10);
    for (const [start, end] of [[0, 20], [100, 130], [980, 999]]) {
      const sp = webtoonSpacers({ tops: ts, heights: hs, start, end, gap: 10 });
      const windowH = ts[end] + hs[end] - ts[start];
      const gaps = (start > 0 ? 10 : 0) + (end < 999 ? 10 : 0);
      assert.strictEqual(sp.topPad + gaps + windowH + sp.bottomPad,
        sp.totalHeight, `spacers preserve total ${start}-${end}`);
    }
  }

  // --- pool range invariants ---
  const heights = Array.from({ length: 500 }, () => 1350);
  const tops = pageTops(heights, 0);
  assert.strictEqual(currentPageAt(tops, 1350 * 10 + 5), 10);
  assert.strictEqual(currentPageAt(tops, 0), 0);
  for (const scrollTop of [0, 13500, 337500, 673650]) {
    const current = currentPageAt(tops, scrollTop + 450);
    const range = poolRange({
      tops, heights, scrollTop, viewportH: 900, current,
    });
    assert.ok(range.loadStart >= range.keepStart
      && range.loadEnd <= range.keepEnd, 'load subset of keep');
    assert.ok(range.keepStart <= current && current <= range.keepEnd,
      'current page kept');
    assert.ok(range.keepEnd - range.keepStart + 1 <= 48, 'pool capped');
  }
  // Short pages: cap trims to maxKeep around current.
  const shortHeights = Array.from({ length: 1000 }, () => 100);
  const shortTops = pageTops(shortHeights, 0);
  const capped = poolRange({
    tops: shortTops, heights: shortHeights,
    scrollTop: 50000, viewportH: 900, current: 500,
  });
  assert.strictEqual(capped.keepEnd - capped.keepStart + 1, 48);
  assert.ok(capped.keepStart <= 500 && 500 <= capped.keepEnd);

  // --- height correction keeps the read position (v2.4.0 drag fix) ---
  {
    // Page entirely above the viewport grows by 120: scrollTop
    // follows by +120 so the content in view does not move.
    assert.strictEqual(heightCorrectionDelta({
      top: 0, oldH: 1000, newH: 1120, scrollTop: 5000,
    }), 120);
    // Shrinks (trim applied above): scrollTop follows down.
    assert.strictEqual(heightCorrectionDelta({
      top: 2000, oldH: 1000, newH: 880, scrollTop: 5000,
    }), -120);
    // Straddling the viewport top: no compensation.
    assert.strictEqual(heightCorrectionDelta({
      top: 4500, oldH: 1000, newH: 1120, scrollTop: 5000,
    }), 0);
    // Below the viewport: no compensation.
    assert.strictEqual(heightCorrectionDelta({
      top: 9000, oldH: 1000, newH: 1120, scrollTop: 5000,
    }), 0);
    // Sub-pixel noise ignored.
    assert.strictEqual(heightCorrectionDelta({
      top: 0, oldH: 1000, newH: 1000.3, scrollTop: 5000,
    }), 0);
    // Simulated drag: compensation lands mid-drag, then the drag
    // applies only its own delta — position must not snap back.
    let scrollTop = 5000;
    scrollTop += heightCorrectionDelta({
      top: 0, oldH: 1000, newH: 880, scrollTop,
    }); // 4880, content anchored
    const appliedDy = 300; const pendingDy = 340;
    scrollTop -= pendingDy - appliedDy; // incremental drag step
    assert.strictEqual(scrollTop, 4840,
      'drag delta applies on top of compensation, no snap-back');
  }

  // --- maxDim bucketing ---
  assert.strictEqual(bucketMaxDim(800), 1024);
  assert.strictEqual(bucketMaxDim(1024), 1024);
  assert.strictEqual(bucketMaxDim(1025), 1600);
  assert.strictEqual(bucketMaxDim(2000), 2048);
  assert.strictEqual(bucketMaxDim(99999), 2560);
  assert.strictEqual(bucketMaxDim(0), 1600);
  assert.strictEqual(bucketMaxDim(NaN), 1600);
  // Rubber band: geometry over the whole order, incl. unrendered.
  {
    const geo = { count: 100, cols: 4, colW: 100, cellH: 100, gap: 16 };
    // Band over first two rows, first two cols (padding 16).
    assert.deepStrictEqual(rubberBandIndices({
      ...geo, rect: { x1: 16, y1: 16, x2: 220, y2: 230 },
    }), [0, 1, 4, 5]);
    // Reversed drag corners normalize.
    assert.deepStrictEqual(rubberBandIndices({
      ...geo, rect: { x1: 220, y1: 230, x2: 16, y2: 16 },
    }), [0, 1, 4, 5]);
    // Deep band selects unrendered indices; tail clamps to count.
    const deep = rubberBandIndices({
      ...geo, rect: { x1: 0, y1: 16 + 24 * 116, x2: 9999, y2: 99999 },
    });
    assert.deepStrictEqual(deep, [96, 97, 98, 99]);
    assert.deepStrictEqual(rubberBandIndices({
      ...geo, count: 0, rect: { x1: 0, y1: 0, x2: 10, y2: 10 },
    }), []);
    // v2.1.1: a short partial-row drag selects only touched cells,
    // not whole rows above/below. Row 0 spans y 16..116, row 1
    // 132..232; a band y 60..150 x 130..260 touches cols 1-2 of
    // both rows only.
    assert.deepStrictEqual(rubberBandIndices({
      ...geo, rect: { x1: 130, y1: 60, x2: 260, y2: 150 },
    }), [1, 2, 5, 6]);
    // Band entirely inside one cell selects just that cell.
    assert.deepStrictEqual(rubberBandIndices({
      ...geo, rect: { x1: 140, y1: 40, x2: 180, y2: 80 },
    }), [1]);
    // Band in the horizontal gap between rows selects nothing.
    assert.deepStrictEqual(rubberBandIndices({
      ...geo, rect: { x1: 16, y1: 118, x2: 460, y2: 130 },
    }), []);
  }
  console.log('frontend.test.js: virtual/pool/bucket pure tests passed');

  // --- DOM-stub integration: real module graph in Node ---
  globalThis.ComicCore = require('../src/core.js');
  class FakeEl {
    constructor(tag = 'div') {
      this.tagName = tag.toUpperCase();
      this.children = [];
      this.dataset = {};
      this.style = { setProperty() {} };
      this._classes = new Set();
      this.classList = {
        add: (...c) => c.forEach((x) => this._classes.add(x)),
        remove: (...c) => c.forEach((x) => this._classes.delete(x)),
        toggle: (c, force) => {
          const on = force === undefined ? !this._classes.has(c) : !!force;
          if (on) this._classes.add(c); else this._classes.delete(c);
          return on;
        },
        contains: (c) => this._classes.has(c),
      };
      this.textContent = '';
      this.value = '';
      this.checked = false;
      this.disabled = false;
      this.isConnected = true;
      this.clientWidth = 1600;
      this.clientHeight = 900;
      this.scrollTop = 0;
      this.scrollLeft = 0;
      this.scrollHeight = 900;
      this.scrollWidth = 1600;
      this.offsetTop = 0;
      this.offsetHeight = 100;
      this.offsetWidth = 100;
      this._attrs = {};
      this._listeners = {};
      // Keep src property and attribute in sync like a real img.
      let srcValue = '';
      Object.defineProperty(this, 'src', {
        get: () => srcValue,
        set: (v) => {
          srcValue = v || '';
          if (srcValue) this._attrs.src = srcValue;
          else delete this._attrs.src;
        },
      });
      this.parentNode = null;
    }
    set className(v) { this._classes = new Set(String(v).split(/\s+/).filter(Boolean)); }
    get className() { return [...this._classes].join(' '); }
    appendChild(el) {
      if (el && el.parentNode) {
        const i = el.parentNode.children.indexOf(el);
        if (i >= 0) el.parentNode.children.splice(i, 1);
      }
      if (el && el._isFragment) {
        [...el.children].forEach((c) => this.appendChild(c));
        return el;
      }
      el.parentNode = this;
      this.children.push(el);
      return el;
    }
    append(...els) { els.forEach((e) => this.appendChild(e)); }
    insertBefore(el, ref) {
      el.parentNode = this;
      const i = ref ? this.children.indexOf(ref) : -1;
      if (i < 0) this.children.push(el); else this.children.splice(i, 0, el);
      return el;
    }
    replaceChildren(...els) {
      this.children = [];
      els.forEach((e) => this.appendChild(e));
    }
    remove() {
      if (this.parentNode) {
        const i = this.parentNode.children.indexOf(this);
        if (i >= 0) this.parentNode.children.splice(i, 1);
      }
      this.isConnected = false;
    }
    contains(el) {
      return el === this
        || this.children.some((c) => c.contains && c.contains(el));
    }
    addEventListener(type, fn) { (this._listeners[type] ||= []).push(fn); }
    removeEventListener() {}
    setAttribute(k, v) { this._attrs[k] = String(v); }
    getAttribute(k) { return k in this._attrs ? this._attrs[k] : null; }
    removeAttribute(k) { delete this._attrs[k]; if (k === 'src') this.src = ''; }
    querySelector(sel) {
      const cls = sel.replace('.', '');
      for (const child of this.children) {
        if (child._classes && child._classes.has(cls)) return child;
        const hit = child.querySelector && child.querySelector(sel);
        if (hit) return hit;
      }
      return null;
    }
    querySelectorAll() { return []; }
    closest() { return null; }
    matches() { return false; }
    focus() { document.activeElement = this; }
    blur() {}
    click() { (this._listeners.click || []).forEach((f) => f({ target: this })); }
    getBoundingClientRect() {
      return { top: 0, left: 0, width: 1600, height: 900, bottom: 900, right: 1600 };
    }
    setPointerCapture() {}
    scrollIntoView() {}
  }
  const byId = new Map();
  globalThis.document = {
    activeElement: null,
    title: '',
    body: new FakeEl('body'),
    documentElement: new FakeEl('html'),
    getElementById(id) {
      if (!byId.has(id)) {
        const el = new FakeEl();
        el.id = id;
        byId.set(id, el);
      }
      return byId.get(id);
    },
    createElement(tag) { return new FakeEl(tag); },
    createDocumentFragment() {
      const f = new FakeEl();
      f._isFragment = true;
      return f;
    },
    querySelector() { return null; },
    querySelectorAll() { return []; },
    _listeners: {},
    addEventListener(type, fn) { (this._listeners[type] ||= []).push(fn); },
    elementFromPoint() { return null; },
  };
  document.getElementById('settingsPanel').classList.add('hidden');
  document.getElementById('thumbDrawer').classList.add('hidden');
  document.getElementById('libraryView').classList.add('hidden');
  document.getElementById('readerView').classList.add('hidden');
  for (const id of ['helpOverlay', 'deleteOverlay', 'itemContextMenu',
    'selectionBar', 'loadingOverlay', 'passwordOverlay', 'toast',
    'tocOverlay', 'infoOverlay', 'nextPageHint', 'textStage']) {
    document.getElementById(id).classList.add('hidden');
  }
  const pageRequests = [];
  const deleteCalls = [];
  const bookSettingsSaves = [];
  let fullscreenToggles = 0;
  let deleteBehavior = null;
  const viewer = new Proxy({
    getInitialState: async () => ({ settings: { language: 'ko' }, initialTarget: null, appVersion: 'test' }),
    takePendingTarget: async () => null,
    setFilenameEncoding: async () => {},
    saveSettings: async (partial) => partial,
    planDelete: async (items) => ({
      ok: true, count: items.length,
      totalBytes: items.reduce((sum, i) => sum + (i.size || 0), 0),
      folderCount: items.filter((i) => i.kind === 'container' || i.kind === 'folder').length,
      folderFileCount: 0, folderBytes: 0, splitExtraCount: 0,
      deletableCount: items.length, skippedCount: 0, folderCapped: false,
      recycleUnavailableIds: items
        .filter((i) => String(i.path).startsWith('\\\\'))
        .map((i) => i.id),
      recycleUnavailableCount: items
        .filter((i) => String(i.path).startsWith('\\\\')).length,
    }),
    deleteItems: async (items, permanent) => {
      deleteCalls.push({ ids: items.map((i) => i.id), permanent });
      if (deleteBehavior) return deleteBehavior(items, permanent);
      return {
        results: items.map((i) => ({
          id: i.id, path: i.path, ok: true, errorKind: null,
        })),
      };
    },
    revealInExplorer: async () => true,
    toggleFullscreen: async () => { fullscreenToggles += 1; return true; },
    renameItems: async (pairs) => ({
      results: pairs.map(({ item, newName }) => ({
        ok: true,
        newPath: item.path.replace(/[^\\]+$/, newName),
      })),
    }),
    openBook: async (item) => ({
      item, pages: [{ name: 'p1.jpg' }, { name: 'p2.jpg' }], streaming: false,
    }),
    cancelCovers: async () => 0,
    getBookSettings: async () => null,
    saveBookSettings: async (key, data) => {
      bookSettingsSaves.push({ key, data });
    },
    clearBookSettings: async () => {},
    getPages: async (archivePath, requests) => {
      pageRequests.push(requests);
      return requests.map((r) => ({
        index: r.index,
        url: `asset://cache/p${r.index}-${r.maxDim || 'orig'}.jpg`,
      }));
    },
  }, {
    get(target, prop) {
      if (prop in target) return target[prop];
      if (String(prop).startsWith('on')) return () => {};
      return async () => null;
    },
  });
  globalThis.window = {
    viewer,
    devicePixelRatio: 2,
    innerWidth: 1600,
    innerHeight: 900,
    requestIdleCallback: (cb) => setTimeout(() => cb({ didTimeout: false }), 0),
    addEventListener() {},
  };
  globalThis.requestAnimationFrame = (cb) => setTimeout(() => cb(Date.now()), 0);
  globalThis.cancelAnimationFrame = (id) => clearTimeout(id);
  globalThis.requestIdleCallback = window.requestIdleCallback;
  globalThis.IntersectionObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
  globalThis.Image = class { decode() { return Promise.resolve(); } };
  const tick = () => new Promise((r) => setTimeout(r, 30));

  await import('../src/js/main.js');
  await tick();
  assert.strictEqual(document.getElementById('breadcrumb').textContent, '폴더 없음');

  const state = await import('../src/js/state.js');
  const library = await import('../src/js/library.js');
  const pages = await import('../src/js/pages.js');
  const webtoon = await import('../src/js/webtoon.js');

  // Smooth zoom: Ctrl+wheel-style anchored zoom eases the display
  // transform toward the target, keeping the anchor content fixed
  // (stage is 1600x900, center 800/450; anchor dx=400, zoom 1->2
  // must land at pan -400). applyZoom snaps instantly.
  const stageMod = await import('../src/js/stage.js');
  const savedUpgrade = state.hooks.upgradeVisiblePages;
  state.hooks.upgradeVisiblePages = null;
  state.setZoom(1); state.setPan({ x: 0, y: 0 }); state.setRotation(0);
  stageMod.applyZoom();
  const bookStageEl = document.getElementById('bookStage');
  assert.strictEqual(bookStageEl.style.transform, '', 'unzoomed: no transform');
  stageMod.setZoomLevel(2, { x: 1200, y: 450 });
  assert.strictEqual(state.zoom, 2, 'zoom target set immediately');
  assert.deepStrictEqual(state.pan, { x: -400, y: 0 }, 'anchor target pan');
  await tick();
  const mid = /translate\((-?[\d.]+)px, (-?[\d.]+)px\) scale\(([\d.]+)\)/
    .exec(bookStageEl.style.transform);
  assert.ok(mid, `mid-animation transform: ${bookStageEl.style.transform}`);
  const midScale = Number(mid[3]);
  assert.ok(midScale > 1 && midScale < 2, `easing, not jumped: ${midScale}`);
  assert.ok(Math.abs(Number(mid[1]) - (400 - 400 * midScale)) < 1,
    'anchor content fixed mid-animation');
  for (let i = 0; i < 40
      && !bookStageEl.style.transform.includes('scale(2)'); i += 1) {
    await tick();
  }
  assert.strictEqual(bookStageEl.style.transform,
    'translate(-400px, 0px) scale(2) rotate(0deg)', 'lands exactly on target');
  stageMod.setZoomLevel(3); // center anchor, then snap
  stageMod.applyZoom();
  assert.strictEqual(bookStageEl.style.transform,
    'translate(-600px, 0px) scale(3) rotate(0deg)', 'applyZoom snaps');
  stageMod.setZoomLevel(1, { x: 1200, y: 450 });
  for (let i = 0; i < 40 && bookStageEl.style.transform !== ''; i += 1) {
    await tick();
  }
  assert.strictEqual(bookStageEl.style.transform, '',
    'zoom out to 1 clears transform and pan');
  assert.deepStrictEqual(state.pan, { x: 0, y: 0 });
  state.hooks.upgradeVisiblePages = savedUpgrade;
  console.log('frontend.test.js: smooth zoom checks passed');

  // Hold-to-zoom: press-and-hold zooms to 2x at the cursor,
  // release restores; a drag before the hold cancels it; the
  // setting turns it off.
  {
    const stageWrapEl = document.getElementById('stageWrap');
    const fireStage = (type, x, y) => {
      for (const fn of stageWrapEl._listeners[type] || []) {
        fn({ button: 0, clientX: x, clientY: y, target: stageWrapEl });
      }
    };
    const fireDoc = (type, x, y) => {
      for (const fn of document._listeners[type] || []) {
        fn({ button: 0, clientX: x, clientY: y, target: stageWrapEl });
      }
    };
    const wait = (ms) => new Promise((r) => setTimeout(r, ms));
    const savedView = state.view;
    const savedReader = state.reader;
    const savedSettings = state.settings;
    state.setView('reader');
    state.setReaderState({ mode: 'book', page: 0, pages: [] });
    state.setSettings({ ...savedSettings, holdZoom: true, magnifier: false });
    state.setZoom(1); state.setPan({ x: 0, y: 0 }); stageMod.applyZoom();
    fireStage('pointerdown', 1200, 450);
    await wait(stageMod.HOLD_ZOOM_MS + 80);
    assert.strictEqual(state.zoom, stageMod.HOLD_ZOOM_LEVEL, 'hold zooms in');
    assert.deepStrictEqual(state.pan, { x: -400, y: 0 }, 'hold anchors on cursor');
    fireDoc('pointermove', 1100, 450); // pan while held
    assert.strictEqual(state.pan.x, -500, 'move pans while held');
    fireDoc('pointerup', 1100, 450);
    assert.strictEqual(state.zoom, 1, 'release restores zoom');
    assert.deepStrictEqual(state.pan, { x: 0, y: 0 }, 'release restores pan');
    // Drag before the hold fires: no zoom (window-drag/drag path).
    fireStage('pointerdown', 800, 450);
    fireDoc('pointermove', 900, 450);
    await wait(stageMod.HOLD_ZOOM_MS + 80);
    assert.strictEqual(state.zoom, 1, 'drag cancels hold zoom');
    fireDoc('pointerup', 900, 450);
    // Short press: no zoom, click-turn path untouched.
    fireStage('pointerdown', 1200, 450);
    fireDoc('pointerup', 1200, 450);
    await wait(stageMod.HOLD_ZOOM_MS + 80);
    assert.strictEqual(state.zoom, 1, 'short press does not zoom');
    // Setting off.
    state.setSettings({ ...savedSettings, holdZoom: false, magnifier: false });
    fireStage('pointerdown', 1200, 450);
    await wait(stageMod.HOLD_ZOOM_MS + 80);
    assert.strictEqual(state.zoom, 1, 'holdZoom off disables');
    fireDoc('pointerup', 1200, 450);
    state.setSettings(savedSettings);
    state.setView(savedView);
    state.setReaderState(savedReader);
    state.setZoom(1); state.setPan({ x: 0, y: 0 }); stageMod.applyZoom();
    console.log('frontend.test.js: hold zoom checks passed');
  }

  // Library virtualization: 5000 items, bounded DOM, window shifts.
  const items = Array.from({ length: 5000 }, (_, i) => ({
    id: `id${i}`, name: `책 ${i}`, fileName: `책 ${i}.zip`,
    path: `C:\\lib\\책 ${i}.zip`, kind: 'archive', ext: '.zip',
  }));
  state.setLibrary({ path: 'C:\\lib', items, scanning: false });
  library.renderLibrary({ resetScroll: true });
  const grid = document.getElementById('libraryGrid');
  const main = document.getElementById('libraryMain');
  assert.ok(grid.children.length > 0 && grid.children.length <= 96,
    `bounded cells: ${grid.children.length}`);
  assert.strictEqual(grid.children[0]._index, 0);
  main.scrollTop = 100000;
  (main._listeners.scroll || []).forEach((f) => f({}));
  await tick();
  assert.ok(grid.children.length <= 96, 'still bounded after scroll');
  assert.ok(grid.children[0]._index > 1000,
    `window shifted: first=${grid.children[0]._index}`);
  // Scroll/selection capture + restore lands back at the same place.
  const captured = library.captureLibraryState(items[2500].id);
  main.scrollTop = 0;
  library.renderLibrary({ restoreState: captured, finalRestore: true });
  assert.ok(Math.abs(main.scrollTop - 100000) < 400,
    `restore scrollTop ${main.scrollTop}`);
  console.log(`frontend.test.js: library DOM cells ${grid.children.length} `
    + 'for 5000 items');

  // Variant selection + maxDim request wiring.
  const bookPages = Array.from({ length: 500 }, (_, i) => ({
    name: `p${i}.jpg`, entry: `p${i}.jpg`, size: 1000,
  }));
  state.setReaderState({
    item: { name: 'book', path: 'C:\\book.zip' }, pages: bookPages,
    siblings: [], index: 0, parentPath: 'C:\\lib', page: 0,
    streaming: true, mode: 'book', sampleRatio: 1.5,
    passwordDeclined: false,
  });
  pages.initPageVariants(bookPages);
  state.settings.fit = 'screen';
  state.settings.magnifier = false;
  state.setZoom(1);
  assert.strictEqual(pages.desiredVariant().maxDim, 2560); // 1600x900 @2x
  state.settings.fit = 'original';
  assert.strictEqual(pages.desiredVariant().maxDim, null);
  state.settings.fit = 'screen';
  state.setZoom(2);
  assert.strictEqual(pages.desiredVariant().maxDim, null, 'zoom -> original');
  state.setZoom(1);
  state.settings.magnifier = true;
  assert.strictEqual(pages.desiredVariant().maxDim, null, 'magnifier -> original');
  state.settings.magnifier = false;
  // Very tall scroll pages: long-side cap would crush the width.
  state.reader.mode = 'webtoon';
  state.settings.webtoonWidth = 900;
  state.reader.sampleRatio = 10;
  assert.strictEqual(pages.desiredVariant().maxDim, null,
    'extreme ratio -> original');
  state.reader.sampleRatio = 1.5;
  assert.strictEqual(pages.desiredVariant().maxDim, 2560);
  state.reader.mode = 'book';
  await pages.ensurePages([0], true, pages.displayVariant(1000));
  assert.strictEqual(pageRequests.at(-1)[0].maxDim, 1024);
  await pages.ensurePages([1], true, pages.ORIGINAL_VARIANT);
  assert.ok(!('maxDim' in pageRequests.at(-1)[0]), 'original omits maxDim');

  // Slow removable media: extraction watchdog scales with size,
  // urgent batches are byte-bounded and start at the current page.
  assert.strictEqual(pages.pageExtractTimeoutMs(0), 300000);
  assert.ok(pages.pageExtractTimeoutMs(500 * 1024 * 1024) > 600000);
  assert.strictEqual(pages.pageExtractTimeoutMs(64 * 1024 * 1024 * 1024), 3600000);
  for (let i = 20; i < 30; i += 1) bookPages[i].size = 25 * 1024 * 1024;
  state.reader.page = 25;
  const reqBefore = pageRequests.length;
  await pages.ensurePages(
    [20, 21, 22, 23, 24, 25, 26, 27, 28, 29], true, pages.displayVariant(1000));
  const batches = pageRequests.slice(reqBefore);
  assert.ok(batches.length >= 3, `chunked into ${batches.length} calls`);
  assert.ok(batches[0].some((r) => r.index === 25),
    'current page in the first urgent batch');
  for (const batch of batches) {
    assert.ok(batch.length <= pages.MAX_PAGE_BATCH_PAGES);
    const bytes = batch.reduce((sum, r) => sum + (r.size || 0), 0);
    assert.ok(bytes <= pages.MAX_PAGE_BATCH_BYTES,
      `batch bytes bounded: ${bytes}`);
  }
  state.reader.page = 0;
  assert.ok(pages.pageSatisfies(bookPages[0], pages.displayVariant(1000)));
  assert.ok(!pages.pageSatisfies(bookPages[0], pages.ORIGINAL_VARIANT));

  // Frontier regression: reading catches up with an in-flight
  // prefetch batch. ensurePages for the already-queued visible
  // page must wait for that batch to settle (then report true so
  // the reader re-renders), not resolve immediately and leave
  // the loading placeholder up forever.
  {
    const origGetPages = window.viewer.getPages;
    const gates = [];
    const calls = [];
    window.viewer.getPages = (archivePath, requests) => {
      calls.push(requests.map((r) => r.index));
      return new Promise((resolve) => {
        gates.push(() => resolve(requests.map((r) => ({
          index: r.index,
          url: `asset://cache/p${r.index}-${r.maxDim || 'orig'}.jpg`,
        }))));
      });
    };
    try {
      const variant = pages.displayVariant(1000);
      const prefetch = pages.ensurePages([40, 41], false, variant);
      let urgentSettled = false;
      const urgent = pages.ensurePages([40], true, variant)
        .then((v) => { urgentSettled = true; return v; });
      await tick();
      assert.strictEqual(urgentSettled, false,
        'urgent ensure waits for in-flight prefetch');
      gates.shift()();
      assert.strictEqual(await prefetch, true);
      assert.strictEqual(await urgent, true,
        'waited-on work reports true for re-render');
      assert.ok(pages.pageBestUrl(bookPages[40]), 'frontier page landed');
      assert.strictEqual(
        await pages.ensurePages([40], true, variant), false,
        'satisfied page: nothing to wait for');
      // Queued prefetch promotion: the visible page jumps the queue.
      const active = pages.ensurePages([50], false, variant);
      const queuedA = pages.ensurePages([51], false, variant);
      const queuedB = pages.ensurePages([52], false, variant);
      const urgentB = pages.ensurePages([52], true, variant);
      await tick();
      gates.shift()(); // release [50]
      await active;
      await tick();
      assert.deepStrictEqual(calls.at(-1), [52],
        'promoted visible page extracted next');
      gates.shift()(); // release [52]
      await tick();
      gates.shift()(); // release [51]
      assert.strictEqual(await queuedA, true);
      assert.strictEqual(await queuedB, true);
      assert.strictEqual(await urgentB, true);
    } finally {
      window.viewer.getPages = origGetPages;
    }
    console.log('frontend.test.js: page frontier wait checks passed');
  }

  // Scroll pooling: only near-viewport pages keep src; far jump
  // releases the old region.
  state.reader.mode = 'webtoon';
  state.settings.webtoonWidth = 900;
  state.settings.webtoonGap = 0;
  webtoon.renderWebtoon();
  await tick();
  const stage = document.getElementById('webtoonStage');
  const pageNodes = () => stage.children.filter((el) => el.dataset.index !== undefined);
  const nodeAt = (i) => pageNodes().find((el) => Number(el.dataset.index) === i);
  const srcCount = () => pageNodes().filter((img) => img.src).length;
  assert.ok(srcCount() > 0 && srcCount() <= 48,
    `pooled src count ${srcCount()}`);
  assert.ok(pageNodes().length <= 48,
    `DOM nodes bounded: ${pageNodes().length} of 500 pages`);
  assert.ok(nodeAt(0) && nodeAt(0).src, 'first page loaded');
  state.reader.page = 250; // goToPage sets page before scrolling
  stage.scrollTop = 1350 * 250;
  webtoon.updateWebtoonPool();
  await tick();
  assert.ok(!nodeAt(0), 'far page node removed (DOM virtualized)');
  assert.ok(nodeAt(250) && nodeAt(250).src, 'jump target loaded');
  assert.ok(pageNodes().length <= 48, 'nodes still bounded after jump');
  assert.ok(srcCount() <= 48, `pool still capped ${srcCount()}`);
  // Spacers hold the full scroll height.
  const spacers = stage.children.filter((el) => el._classes.has('webtoon-spacer'));
  assert.strictEqual(spacers.length, 2, 'top+bottom spacers mid-book');
  console.log(`frontend.test.js: webtoon DOM nodes ${pageNodes().length}, `
    + `pooled src ${srcCount()} of 500 pages`);

  // Thumbnail drawer virtualization: 500 pages, bounded cells,
  // window follows scroll, scrollThumbIntoView materializes far cells.
  const thumbs = await import('../src/js/thumbs.js');
  const drawer = document.getElementById('thumbDrawer');
  drawer.classList.remove('hidden');
  thumbs.buildThumbs();
  const thumbCells = () => drawer.children[0].children
    .filter((el) => el._classes.has('thumb'));
  assert.ok(thumbCells().length > 0 && thumbCells().length <= 40,
    `drawer cells bounded: ${thumbCells().length} of 500`);
  thumbs.scrollThumbIntoView(400);
  assert.ok(thumbCells().some((el) => Number(el.dataset.index) === 400),
    'far thumb materialized on demand');
  assert.ok(thumbCells().length <= 40, 'drawer still bounded after jump');
  assert.ok(!thumbCells().some((el) => Number(el.dataset.index) === 0),
    'initial cells removed after jump');
  console.log(`frontend.test.js: drawer cells ${thumbCells().length} of 500 pages`);
  console.log('frontend.test.js: v1.4.0 integration tests passed');

  // --- v1.5.0 integration: rail, meta, basis/order, resume ---
  const railItems = [
    { id: 'r1', name: '[나작가] 가나다 1', fileName: '[나작가] 가나다 1.zip',
      path: 'C:\\lib\\a.zip', kind: 'archive', ext: '.zip',
      size: 3 * 1024 * 1024, mtime: Date.now() },
    { id: 'r2', name: '[가작가] 하하 1', fileName: '[가작가] 하하 1.zip',
      path: 'C:\\lib\\b.zip', kind: 'archive', ext: '.zip',
      size: 1024, mtime: Date.now() },
    { id: 'r3', name: 'Apple 1', fileName: 'Apple 1.zip',
      path: 'C:\\lib\\c.zip', kind: 'archive', ext: '.zip',
      size: 2048, mtime: Date.now() },
    ...Array.from({ length: 200 }, (_, i) => ({
      id: `rh${i}`, name: `가가 ${i + 2}`, fileName: `가가 ${i + 2}.zip`,
      path: `C:\\lib\\h${i}.zip`, kind: 'archive', ext: '.zip',
      size: 1024, mtime: Date.now(),
    })),
  ];
  state.settings.libraryBasis = 'title';
  state.settings.libraryOrder = 'asc';
  state.settings.libraryMetaInfo = true;
  state.setLibrary({ path: 'C:\\lib', items: railItems, scanning: false });
  state.setView('library');
  library.renderLibrary({ resetScroll: true });
  const rail = document.getElementById('indexRail');
  assert.ok(!rail.classList.contains('hidden'), 'rail visible in asc order');
  assert.strictEqual(rail.children.length, 41, 'rail groups # + 14 + 26');
  const railBtn = (g) => rail.children.find((b) => b.dataset.group === g);
  assert.ok(!railBtn('ㄱ').disabled && !railBtn('ㅎ').disabled
    && !railBtn('A').disabled, 'present groups enabled');
  assert.ok(railBtn('ㄴ').disabled, 'absent group disabled');
  assert.strictEqual(document.getElementById('searchInput').placeholder,
    '제목·분류 검색 (Ctrl+F)', 'search scope placeholder follows basis');
  // Meta line on the first cell.
  const firstMeta = grid.children[0].children[2].children[2].textContent;
  assert.ok(firstMeta.includes('ZIP') && firstMeta.includes('1.0KB'),
    `meta line: ${firstMeta}`);
  // Jump to ㅎ section scrolls down; A section is last.
  assert.ok(library.jumpToIndexGroup('ㅎ'));
  assert.ok(main.scrollTop > 0, `jump scrollTop ${main.scrollTop}`);
  assert.ok(library.jumpToIndexGroup('A'));
  const aScroll = main.scrollTop;
  assert.ok(aScroll >= 0);
  // Date order hides the rail.
  state.settings.libraryOrder = 'mtimeDesc';
  library.renderLibrary({ resetScroll: true });
  assert.ok(rail.classList.contains('hidden'), 'rail hidden in date order');
  state.settings.libraryOrder = 'asc';
  // Author basis: untagged front block, then 작가 sections.
  state.settings.libraryBasis = 'author';
  library.renderLibrary({ resetScroll: true });
  assert.strictEqual(document.getElementById('searchInput').placeholder,
    '분류·제목 검색 (Ctrl+F)');
  assert.ok(library.jumpToIndexGroup('ㄴ'), 'author ㄴ section exists');
  state.settings.libraryBasis = 'title';
  // Resume: save from reader state, banner shows in library, clear hides.
  state.settings.resumeEnabled = true;
  state.reader.page = 7;
  library.saveResumeNow();
  assert.ok(state.resumeSlot && state.resumeSlot.page === 7, 'slot saved');
  library.renderResumeBar();
  assert.ok(!state.els.resumeBar, 'no resume chip in bar');
  await library.clearResumeSlot();
  assert.ok(!state.resumeSlot, 'resume slot cleared');
  console.log('frontend.test.js: v1.5.0 integration tests passed');

  // v1.6.0: backend section map drives the rail while scanning —
  // groups beyond the loaded items are enabled and jumpable, with a
  // collecting state until the exact map lands.
  const partial = Array.from({ length: 10 }, (_, i) => ({
    id: `p${i}`, name: `가가 ${i}`, fileName: `가가 ${i}.zip`,
    path: `C:\\lib\\p${i}.zip`, kind: 'archive', ext: '.zip',
    size: 1024, mtime: Date.now(),
  }));
  state.settings.libraryBasis = 'title';
  state.settings.libraryOrder = 'asc';
  state.setLibrary({ path: 'C:\\lib', items: partial, scanning: true });
  library.renderLibrary({ resetScroll: true });
  library.applyBackendIndex({
    generation: state.scanGen, total: 5000,
    sections: [['ㄱ', 0], ['ㅎ', 4000], ['A', 4900]],
    complete: false, basis: 'title', order: 'asc', parseTags: true,
  });
  assert.ok(rail.classList.contains('collecting'), 'rail collecting state');
  assert.ok(!railBtn('ㅎ').disabled, 'unloaded section enabled from backend map');
  assert.ok(railBtn('ㄴ').disabled, 'absent section still disabled');
  assert.ok(library.jumpToIndexGroup('ㅎ'), 'jump to unloaded section');
  assert.ok(main.scrollTop > 100000,
    `jump uses whole-folder geometry: ${main.scrollTop}`);
  library.applyBackendIndex({
    generation: state.scanGen, total: 5000,
    sections: [['ㄱ', 0], ['ㅎ', 4000], ['A', 4900]],
    complete: true, basis: 'title', order: 'asc', parseTags: true,
  });
  assert.ok(!rail.classList.contains('collecting'), 'collecting cleared on exact map');
  // A late collecting map must not shake the confirmed one.
  library.applyBackendIndex({
    generation: state.scanGen, total: 10, sections: [['ㄱ', 0]],
    complete: false, basis: 'title', order: 'asc', parseTags: true,
  });
  assert.ok(!railBtn('ㅎ').disabled, 'confirmed map survives late collecting map');
  state.setLibrary({ path: 'C:\\lib', items: partial, scanning: false });
// v1.6.1: auto-update removed code-and-all; settings consolidation
// wiring from v1.6.0 stays. Nothing may reference the update
// channel (module, banner, setting, bridge commands) anymore.
{
  const read = (f) => readText(path.join(__dirname, '..', f), 'utf8');
  assert.ok(!fs.existsSync(path.join(__dirname, '..', 'src/js/update.js')),
    'update module deleted');
  // v2.8.3: GitHub-release auto-update returned (quiet check,
  // setting-gated, click-to-install). The old R2 channel stays gone.
  assert.ok(read('src/js/state.js').includes('autoUpdateCheck'),
    'update setting present');
  assert.ok(read('src/bridge.js').includes('check_update'),
    'update bridge present');
  const util = read('src/js/util.js');
  assert.ok(!util.includes('normalizeSort'), 'dead normalizeSort removed');
  console.log('frontend.test.js: v1.6.1 update-removal tests passed');
}
console.log('frontend.test.js: v1.6.0 backend index tests passed');

  // --- v2.0.0 ViewShelf integration: i18n, selection, delete, boundary ---
  const i18n = await import('../src/js/i18n.js');
  const deleteMod = await import('../src/js/delete.js');
  const renameMod = await import('../src/js/rename.js');
  const readerMod = await import('../src/js/reader.js');
  const settingsMod = await import('../src/js/settings.js');
  const keydown = (init) => {
    const e = {
      preventDefault() {}, stopPropagation() { this._stopped = true; }, ...init,
    };
    for (const f of document._listeners.keydown || []) {
      f(e);
      if (e._stopped) break;
    }
    return e;
  };
  // Dictionary parity + every html/t() key exists.
  const koKeys = new Set(Object.keys(i18n.dictionaries.ko));
  const enKeys = new Set(Object.keys(i18n.dictionaries.en));
  assert.deepStrictEqual([...koKeys].filter((k) => !enKeys.has(k)), [],
    'ko keys all in en');
  assert.deepStrictEqual([...enKeys].filter((k) => !koKeys.has(k)), [],
    'en keys all in ko');
  for (const m of html.matchAll(/data-i18n(?:-title|-aria|-placeholder)?="([^"]+)"/g)) {
    assert.ok(koKeys.has(m[1]), `html i18n key ${m[1]}`);
  }
  for (const file of moduleFiles) {
    if (file === 'i18n.js') continue;
    const text = readText(path.join(root, 'src/js', file), 'utf8');
    for (const m of text.matchAll(/\bt\('([^']+)'/g)) {
      assert.ok(koKeys.has(m[1]), `${file} t() key ${m[1]}`);
    }
  }
  i18n.setLanguage('en');
  assert.strictEqual(i18n.t('count.items', { n: 3 }), '3 items');
  assert.strictEqual(i18n.localeTag(), 'en-US');
  i18n.setLanguage('ko');
  assert.strictEqual(i18n.t('count.items', { n: 3 }), '3개');
  assert.strictEqual(i18n.currentLocale(), 'ko');
  console.log('frontend.test.js: v2.0.0 i18n dictionary tests passed');

  // Self-review: shortcut tables single-sourced + localized keys,
  // dead dictionary keys, static HTML defaults in sync with ko.
  {
    const shortcuts = await import('../src/js/shortcuts.js');
    // Every documented description/key label exists in both dicts.
    for (const [groupKey, entries] of shortcuts.SHORTCUT_GROUPS) {
      assert.ok(koKeys.has(groupKey), `shortcut group ${groupKey}`);
      for (const [descKey, keys, keysKey] of entries) {
        assert.ok(koKeys.has(descKey), `shortcut desc ${descKey}`);
        if (keysKey) assert.ok(koKeys.has(keysKey), `shortcut keys ${keysKey}`);
        else assert.ok(!/[\uac00-\ud7a3]/.test(keys),
          `literal keys carry no Korean: ${keys}`);
      }
    }
    const tableText = (id) => document.getElementById(id).children
      .map((row) => row.children.map((c) => c.textContent
        || (c.children[0] && c.children[0].textContent) || '').join('|'));
    i18n.setLanguage('ko');
    shortcuts.renderShortcutTables();
    assert.deepStrictEqual(tableText('settingsShortcutTable'),
      tableText('helpShortcutTable'), 'both shortcut tables identical');
    assert.ok(tableText('helpShortcutTable').some((r) => r.includes('Ctrl+,')),
      'Ctrl+, documented in rendered table');
    i18n.setLanguage('en');
    shortcuts.renderShortcutTables();
    for (const row of document.getElementById('helpShortcutTable').children) {
      const kbd = row.children[1] && row.children[1].children[0];
      if (kbd) assert.ok(!/[\uac00-\ud7a3]/.test(kbd.textContent),
        `en kbd has no Korean: ${kbd.textContent}`);
    }
    i18n.setLanguage('ko');
    shortcuts.renderShortcutTables();

    // Dead keys stay dead; every key is used somewhere (dynamic
    // prefixes error./delete.error./rename.* are built by template).
    for (const dead of ['settings.libraryMetaInfo', 'settings.direction',
      'settings.spread', 'settings.fit', 'settings.magnifier',
      'direction.ltr', 'direction.rtl', 'fit.screenShort',
      'fit.originalTitle', 'inline.applied']) {
      assert.ok(!koKeys.has(dead), `dead key ${dead} removed`);
    }
    const corpus = html + app;
    const dynamicPrefixes = ['error.', 'delete.error.', 'rename.status.',
      'rename.error.'];
    for (const key of koKeys) {
      if (dynamicPrefixes.some((pre) => key.startsWith(pre))) continue;
      assert.ok(corpus.includes(key), `dictionary key used: ${key}`);
    }
    // ko dictionary carries no leftover English sentences.
    assert.ok(!/[A-Za-z]{4,} [A-Za-z]{3,}/.test(
      i18n.dictionaries.ko['shortcut.indexDesc']
      + i18n.dictionaries.ko['shortcut.mouseBtnDesc']
      + i18n.dictionaries.ko['shortcut.deleteDesc']),
    'ko shortcut descriptions translated');

    // Static HTML defaults match the ko dictionary (no conversational
    // pre-init flash): text, title, aria-label, placeholder.
    const ko = i18n.dictionaries.ko;
    for (const m of html.matchAll(/data-i18n="([^"]+)"[^>]*>([^<]+)</g)) {
      assert.strictEqual(m[2], ko[m[1]], `static text sync ${m[1]}`);
    }
    for (const [attr, dataAttr] of [['title', 'title'],
      ['aria-label', 'aria'], ['placeholder', 'placeholder']]) {
      const re = new RegExp(
        `${attr}="([^"]*)"[^>]*data-i18n-${dataAttr}="([^"]+)"`, 'g');
      for (const m of html.matchAll(re)) {
        assert.strictEqual(m[1], ko[m[2]], `static ${attr} sync ${m[2]}`);
      }
    }

    // Duplicates filter: aria-pressed syncs from the setter itself,
    // so folder-open/start-screen resets cannot desync the button.
    const librarySort = await import('../src/js/library-sort.js');
    librarySort.setDuplicatesOnly(true);
    assert.strictEqual(
      document.getElementById('duplicatesOnlyBtn').getAttribute('aria-pressed'),
      'true');
    librarySort.setDuplicatesOnly(false);
    assert.strictEqual(
      document.getElementById('duplicatesOnlyBtn').getAttribute('aria-pressed'),
      'false');
    console.log('frontend.test.js: self-review integration checks passed');
  }

  // English UI: placeholder + rail hides Hangul initials.
  state.settings.language = 'en';
  settingsMod.applyLanguage();
  assert.strictEqual(document.getElementById('searchInput').placeholder,
    'Search titles and categories (Ctrl+F)');
  assert.ok(railBtn('ㄱ').classList.contains('hidden'),
    'en rail hides Hangul initials');
  assert.ok(!railBtn('A').classList.contains('hidden'), 'en rail shows A-Z');
  assert.strictEqual(document.title, 'ViewShelf');
  state.settings.language = 'ko';
  settingsMod.applyLanguage();
  assert.ok(!railBtn('ㄱ').classList.contains('hidden'), 'ko rail shows initials');
  assert.strictEqual(document.getElementById('searchInput').placeholder,
    '제목·분류 검색 (Ctrl+F)');

  // Multi-selection: Ctrl+click toggle, Shift+click range, Ctrl+A, Esc.
  const delItems = Array.from({ length: 5 }, (_, i) => ({
    id: `del${i + 1}`, name: `del ${i + 1}`, fileName: `del ${i + 1}.zip`,
    path: `C:\\lib\\del ${i + 1}.zip`, kind: 'archive', ext: '.zip',
    size: 1024, mtime: Date.now(),
  }));
  state.settings.libraryBasis = 'title';
  state.settings.libraryOrder = 'asc';
  state.setLibrary({ path: 'C:\\lib', items: [...delItems], scanning: false });
  state.setView('library');
  library.renderLibrary({ resetScroll: true });
  const clickCell = (index, init) => {
    const cell = grid.children[index];
    (cell._listeners.click || []).forEach((f) => f({
      preventDefault() {}, stopPropagation() {}, ...init,
    }));
  };
  clickCell(0, { ctrlKey: true });
  clickCell(2, { ctrlKey: true });
  assert.strictEqual(state.multiSelectedIds.size, 2, 'ctrl+click selects');
  assert.ok(grid.children[0].classList.contains('multi-selected'),
    'selected cell marked');
  assert.ok(!document.getElementById('selectionBar').classList.contains('hidden'),
    'selection bar shown');
  assert.strictEqual(document.getElementById('selectionCount').textContent,
    '2개 선택됨 · 2.0KB', 'selection bar shows count + total size');
  clickCell(4, { shiftKey: true });
  assert.strictEqual(state.multiSelectedIds.size, 4, 'shift+click range adds');
  deleteMod.clearSelection();
  keydown({ key: 'a', ctrlKey: true });
  assert.strictEqual(state.multiSelectedIds.size, 5, 'Ctrl+A selects all');
  keydown({ key: 'Escape' });
  assert.strictEqual(state.multiSelectedIds.size, 0, 'Esc clears selection');

  // Delete selection via confirmation popup (Enter confirms).
  clickCell(0, { ctrlKey: true });
  clickCell(1, { ctrlKey: true });
  let pending = deleteMod.requestDeleteSelection(false);
  await tick();
  assert.ok(!document.getElementById('deleteOverlay').classList.contains('hidden'),
    'delete popup shown');
  assert.strictEqual(document.getElementById('deleteTitle').textContent,
    '휴지통으로 이동?');
  keydown({ key: 'Enter' });
  assert.strictEqual(await pending, true, 'delete succeeded');
  assert.deepStrictEqual(deleteCalls.at(-1), { ids: ['del1', 'del2'], permanent: false });
  assert.strictEqual(state.library.items.length, 3, 'deleted items removed');
  assert.strictEqual(state.multiSelectedIds.size, 0, 'selection cleared after delete');

  // Failure keeps the item + selection, shows reason popup.
  deleteBehavior = (items) => ({
    results: items.map((i) => ({
      id: i.id, path: i.path, ok: false, errorKind: 'locked',
    })),
  });
  clickCell(0, { ctrlKey: true });
  pending = deleteMod.requestDeleteSelection(false);
  await tick();
  document.getElementById('deleteConfirmBtn').click();
  await tick();
  assert.strictEqual(document.getElementById('deleteTitle').textContent, '삭제 결과');
  const resultLines = document.getElementById('deleteMessage').children
    .map((c) => c.textContent).join('\n');
  assert.ok(resultLines.includes('다른 프로그램 사용 중'), 'failure reason shown');
  keydown({ key: 'Enter' });
  assert.strictEqual(await pending, false, 'delete failed');
  assert.strictEqual(state.library.items.length, 3, 'failed item stays');
  assert.strictEqual(state.multiSelectedIds.size, 1, 'failed item stays selected');
  deleteBehavior = null;
  deleteMod.clearSelection();

  // NAS/UNC item: FIRST popup already says permanent, one
  // approval deletes permanently (no double prompt).
  state.library.items[0].path = '\\\\nas\\books\\del 3.zip';
  clickCell(0, { ctrlKey: true });
  pending = deleteMod.requestDeleteSelection(false);
  await tick();
  assert.strictEqual(document.getElementById('deleteTitle').textContent,
    '영구 삭제?', 'NAS delete is permanent from the first popup');
  const nasLines = document.getElementById('deleteMessage').children
    .map((c) => c.textContent).join('\n');
  assert.ok(nasLines.includes('휴지통 사용 불가 — 영구 삭제'),
    'NAS popup explains permanent deletion up front');
  document.getElementById('deleteConfirmBtn').click();
  assert.strictEqual(await pending, true, 'NAS delete succeeded');
  assert.strictEqual(deleteCalls.at(-1).permanent, true,
    'NAS item deleted permanently after single approval');
  assert.strictEqual(state.library.items.length, 2);

  // Mixed selection: one popup distinguishes recycle vs
  // permanent counts, one approval, split execution.
  state.library.items[0].path = '\\\\nas\\books\\del 4.zip';
  clickCell(0, { ctrlKey: true });
  clickCell(1, { ctrlKey: true });
  pending = deleteMod.requestDeleteSelection(false);
  await tick();
  assert.strictEqual(document.getElementById('deleteTitle').textContent,
    '삭제?', 'mixed popup title');
  const mixedLines = document.getElementById('deleteMessage').children
    .map((c) => c.textContent).join('\n');
  assert.ok(mixedLines.includes('휴지통 1개 · 영구 삭제 1개'),
    'mixed popup shows both counts');
  document.getElementById('deleteConfirmBtn').click();
  assert.strictEqual(await pending, true, 'mixed delete succeeded');
  assert.deepStrictEqual(deleteCalls.slice(-2).map((c) => c.permanent),
    [false, true], 'mixed execution splits recycle/permanent');
  assert.strictEqual(state.library.items.length, 0);

  // Prediction miss (shell still reports recycle_unavailable):
  // failure notice only, never a second approval prompt.
  const missItems = [{
    id: 'miss1', name: 'miss', fileName: 'miss.zip',
    path: 'C:\\lib\\miss.zip', kind: 'archive', ext: '.zip',
    size: 1024, mtime: Date.now(),
  }];
  state.setLibrary({ path: 'C:\\lib', items: [...missItems], scanning: false });
  library.renderLibrary({ resetScroll: true });
  deleteBehavior = (items) => ({
    results: items.map((i) => ({
      id: i.id, path: i.path, ok: false, errorKind: 'recycle_unavailable',
    })),
  });
  clickCell(0, { ctrlKey: true });
  pending = deleteMod.requestDeleteSelection(false);
  await tick();
  assert.strictEqual(document.getElementById('deleteTitle').textContent,
    '휴지통으로 이동?');
  document.getElementById('deleteConfirmBtn').click();
  await tick();
  assert.strictEqual(document.getElementById('deleteTitle').textContent,
    '삭제 결과', 'prediction miss is a failure notice, not re-approval');
  keydown({ key: 'Enter' });
  assert.strictEqual(await pending, false, 'missed delete reported failed');
  assert.strictEqual(state.library.items.length, 1, 'failed item stays');
  deleteBehavior = null;
  deleteMod.clearSelection();
  // Restore a deletable item for the context-menu check below.
  state.setLibrary({ path: 'C:\\lib', items: [...delItems.slice(0, 1)],
    scanning: false });
  library.renderLibrary({ resetScroll: true });

  // Archive chapters delete the whole outer file (v2.8.5), so
  // they prompt like any deletable kind; cancelling deletes
  // nothing. (This used to toast "undeletable" and the await
  // here silently stopped the whole suite when it changed.)
  const deleteCallsBefore = deleteCalls.length;
  pending = deleteMod.requestDelete(
    [{ id: 'ch1', name: 'ch', kind: 'archive-chapter', path: 'C:\\lib\\a.zip' }],
    false, 'library');
  await tick();
  assert.ok(!document.getElementById('deleteOverlay').classList.contains('hidden'),
    'archive-chapter delete prompts for the outer file');
  document.getElementById('deleteCancelBtn').click();
  assert.strictEqual(await pending, false, 'cancelled chapter delete');
  assert.strictEqual(deleteCalls.length, deleteCallsBefore,
    'cancel deletes nothing');

  // Truly undeletable kinds toast instead of prompting.
  assert.strictEqual(await deleteMod.requestDelete(
    [{ id: 'self1', name: 'self', kind: 'folder-self', path: 'C:\\lib' }],
    false, 'library'), false);
  assert.ok(document.getElementById('toast').textContent.includes('삭제 불가'));

  // Context menu entries.
  library.renderLibrary({ resetScroll: true });
  deleteMod.openItemContextMenu(state.library.items[0], { clientX: 10, clientY: 10 });
  const menuLabels = document.getElementById('itemContextMenu').children
    .map((c) => c.textContent);
  assert.deepStrictEqual(menuLabels,
    ['열기', '이름 편집', '패턴 일괄 변경', '삭제', '영구 삭제', '썸네일 다시 만들기', '탐색기에서 위치 열기']);
  deleteMod.closeContextMenu();
  console.log('frontend.test.js: v2.0.0 selection/delete tests passed');

  // --- v2.1.0 selection mode / rubber band / shift+arrow ---
  {
    const items = Array.from({ length: 6 }, (_, i) => ({
      id: `sel${i + 1}`, name: `sel ${i + 1}`,
      fileName: `sel ${i + 1}.zip`, path: `C:\\lib\\sel ${i + 1}.zip`,
      kind: 'archive', ext: '.zip', size: 1024, mtime: Date.now(),
    }));
    state.setLibrary({ path: 'C:\\lib', items: [...items], scanning: false });
    state.setView('library');
    library.renderLibrary({ resetScroll: true });
    deleteMod.clearSelection();
    // Selection mode: plain click toggles, checkbox reflects it.
    deleteMod.setSelectionModeUi(true);
    assert.ok(document.body.classList.contains('selection-mode'));
    clickCell(0, {});
    assert.strictEqual(state.multiSelectedIds.size, 1,
      'selection-mode click toggles instead of opening');
    assert.strictEqual(state.view, 'library');
    const check = grid.children[0].querySelector('.select-check');
    assert.ok(check && check.checked, 'checkbox checked');
    clickCell(0, {});
    assert.strictEqual(state.multiSelectedIds.size, 0, 'click toggles off');
    deleteMod.setSelectionModeUi(false);
    // Rubber band over empty space selects by geometry.
    const mainEl = document.getElementById('libraryMain');
    const fire = (type, init) => {
      for (const f of mainEl._listeners[type] || []) {
        f({ button: 0, pointerId: 1, target: mainEl,
          preventDefault() {}, ...init });
      }
    };
    mainEl.scrollTop = 0;
    // First row starts below the floating bar (top offset 82).
    fire('pointerdown', { clientX: 16, clientY: 90 });
    fire('pointermove', { clientX: 400, clientY: 140 });
    assert.ok(state.multiSelectedIds.size >= 2,
      `band selects cells (${state.multiSelectedIds.size})`);
    fire('pointerup', { clientX: 400, clientY: 140 });
    const bandCount = state.multiSelectedIds.size;
    // Plain empty click clears.
    fire('pointerdown', { clientX: 1500, clientY: 850 });
    fire('pointerup', { clientX: 1500, clientY: 850 });
    assert.strictEqual(state.multiSelectedIds.size, 0,
      'empty click clears selection');
    assert.ok(bandCount >= 2);
    // Shift+arrow extends range from anchor.
    deleteMod.clearSelection();
    const cell0 = grid.children[0];
    cell0.closest = () => cell0;
    for (const f of grid._listeners.keydown || []) {
      f({ key: 'ArrowRight', shiftKey: true, target: cell0,
        preventDefault() {} });
    }
    assert.strictEqual(state.multiSelectedIds.size, 2,
      'shift+arrow extends selection');
    deleteMod.clearSelection();
    console.log('frontend.test.js: v2.1.0 selection UX tests passed');
  }

  // --- v2.1.0 Excel-style inline rename ---
  {
    const items = Array.from({ length: 4 }, (_, i) => ({
      id: `in${i + 1}`, name: `in ${i + 1}`,
      fileName: `in ${i + 1}.zip`, path: `C:\\lib\\in ${i + 1}.zip`,
      kind: 'archive', ext: '.zip', size: 1024, mtime: Date.now(),
    }));
    state.setLibrary({ path: 'C:\\lib', items: [...items], scanning: false });
    state.setView('library');
    library.renderLibrary({ resetScroll: true });
    deleteMod.clearSelection();
    // Click name -> inline input; type + Tab moves to next item.
    const nameEl = grid.children[0].querySelector('.name');
    for (const f of nameEl._listeners.click || []) {
      f({ preventDefault() {}, stopPropagation() {} });
    }
    let input = grid.children[0].querySelector('.inline-rename-input');
    assert.ok(input, 'inline input appears on name click');
    assert.strictEqual(input.value, 'in 1', 'stem only, ext protected');
    input.value = '새이름 1';
    for (const f of input._listeners.input || []) f({});
    assert.strictEqual(renameMod.pendingInlineCount(), 1);
    for (const f of input._listeners.keydown || []) {
      f({ key: 'Tab', preventDefault() {}, stopPropagation() {} });
    }
    input = grid.children[1].querySelector('.inline-rename-input');
    assert.ok(input, 'Tab moves editing to next item');
    assert.ok(grid.children[0].classList.contains('rename-changed'),
      'changed row highlighted');
    // Esc cancels the current cell only.
    input.value = '버릴이름';
    for (const f of input._listeners.input || []) f({});
    for (const f of input._listeners.keydown || []) {
      f({ key: 'Escape', preventDefault() {}, stopPropagation() {} });
    }
    assert.strictEqual(renameMod.pendingInlineCount(), 1,
      'Esc cancels current cell, keeps earlier edit');
    // Invalid name marks the cell immediately.
    renameMod.startInlineRename(state.library.items[1]);
    input = grid.children[1].querySelector('.inline-rename-input');
    input.value = '금지/문자';
    for (const f of input._listeners.input || []) f({});
    assert.ok(input.classList.contains('invalid'), 'invalid marked live');
    for (const f of input._listeners.keydown || []) {
      f({ key: 'Escape', preventDefault() {}, stopPropagation() {} });
    }
    // Paste fill over a multi-selection, in selection order.
    deleteMod.setSelectionIds(new Set(['in2', 'in3']));
    for (const f of document._listeners.paste || []) {
      f({ target: grid, preventDefault() {},
        clipboardData: { getData: () => '붙여넣기 2.zip\n붙여넣기 3\n' } });
    }
    assert.strictEqual(renameMod.pendingInlineCount(), 3,
      'paste fills selected rows');
    assert.ok(!document.getElementById('inlineRenameBar')
      .classList.contains('hidden'), 'inline bar shown');
    // Apply all at once, then one-level undo.
    document.getElementById('inlineRenameApplyBtn').click();
    await tick(); await tick();
    assert.strictEqual(renameMod.pendingInlineCount(), 0, 'applied');
    assert.ok(state.library.items.some((i) => i.fileName === '새이름 1.zip'));
    assert.ok(state.library.items.some((i) => i.fileName === '붙여넣기 2.zip'),
      'pasted extension stripped, original ext kept');
    assert.ok(!document.getElementById('undoToast')
      .classList.contains('hidden'), 'undo offered after apply');
    document.getElementById('undoBtn').click();
    await tick(); await tick();
    assert.ok(state.library.items.some((i) => i.fileName === 'in 1.zip'),
      'undo restores names');
    document.activeElement = null;
    console.log('frontend.test.js: v2.1.0 inline rename tests passed');
  }

  // --- v2.3.0 batch rename editable sheet ---
  {
    const items = Array.from({ length: 4 }, (_, i) => ({
      id: `sh${i + 1}`, name: `시트 ${i + 1}`,
      fileName: `시트 ${i + 1}.zip`, path: `C:\\lib\\시트 ${i + 1}.zip`,
      kind: 'archive', ext: '.zip', size: 1024, mtime: Date.now(),
    }));
    state.setLibrary({ path: 'C:\\lib', items: [...items], scanning: false });
    state.setView('library');
    library.renderLibrary({ resetScroll: true });
    renameMod.openRename(items);
    const sheet = document.getElementById('renameSheet');
    assert.strictEqual(sheet.children.length, 4, 'sheet rows built');
    const cell = (i) => sheet.children[i].querySelector('.rename-sheet-input');
    assert.ok(cell(0), 'new-name cell is an editable input');
    assert.strictEqual(cell(0).value, '시트 1', 'stem shown, ext protected');
    // Pattern fills the cells.
    const prefix = document.getElementById('renamePrefix');
    prefix.value = '[작가] ';
    for (const f of prefix._listeners.input || []) f({});
    assert.strictEqual(cell(0).value, '[작가] 시트 1', 'pattern fills cells');
    assert.ok(sheet.children[0].classList.contains('changed'),
      'changed row highlighted');
    // Hand-edit one cell; later pattern tweaks keep the manual cell.
    cell(1).value = '수동 이름';
    for (const f of cell(1)._listeners.input || []) f({});
    prefix.value = '[다른] ';
    for (const f of prefix._listeners.input || []) f({});
    assert.strictEqual(cell(1).value, '수동 이름',
      'manual cell survives pattern change');
    assert.strictEqual(cell(0).value, '[다른] 시트 1',
      'untouched cells refill from pattern');
    // Duplicate manual name marks the cell immediately.
    cell(2).value = '수동 이름';
    for (const f of cell(2)._listeners.input || []) f({});
    assert.ok(cell(2).classList.contains('invalid'),
      'duplicate marked in sheet');
    assert.ok(sheet.children[2].querySelector('.status').textContent.length > 0,
      'status text shown');
    // Tab / Enter move between cells.
    cell(0).focus();
    for (const f of cell(0)._listeners.keydown || []) {
      f({ key: 'Tab', preventDefault() {}, stopPropagation() {} });
    }
    assert.strictEqual(document.activeElement, cell(1), 'Tab moves down');
    for (const f of cell(1)._listeners.keydown || []) {
      f({ key: 'Enter', preventDefault() {}, stopPropagation() {} });
    }
    assert.strictEqual(document.activeElement, cell(2), 'Enter moves down');
    // Select rows 3-4 (click + shift-click), paste fills them.
    for (const f of cell(2)._listeners.click || []) f({});
    for (const f of cell(3)._listeners.click || []) f({ shiftKey: true });
    assert.ok(sheet.children[3].classList.contains('sheet-selected'),
      'shift-click range selects sheet rows');
    for (const f of cell(2)._listeners.paste || []) {
      f({ preventDefault() {},
        clipboardData: { getData: () => '붙인 셋.zip\n붙인 넷\n' } });
    }
    assert.strictEqual(cell(2).value, '붙인 셋', 'paste fills selected rows');
    assert.strictEqual(cell(3).value, '붙인 넷', 'paste fills in order');
    assert.ok(!cell(2).classList.contains('invalid'),
      'paste cleared the duplicate');
    // Apply: pattern + manual + pasted names all land, ext kept.
    document.getElementById('renameApplyBtn').click();
    await tick(); await tick();
    const names = state.library.items.map((i) => i.fileName);
    assert.ok(names.includes('[다른] 시트 1.zip'), 'pattern name applied');
    assert.ok(names.includes('수동 이름.zip'), 'manual name applied');
    assert.ok(names.includes('붙인 셋.zip') && names.includes('붙인 넷.zip'),
      'pasted names applied with ext protected');
    assert.ok(!document.getElementById('undoToast')
      .classList.contains('hidden'), 'undo offered after sheet apply');
    prefix.value = '';
    document.activeElement = null;
    console.log('frontend.test.js: v2.3.0 rename sheet tests passed');
  }

  // --- v2.3.0 search single-source: every path recomputes ---
  {
    const items = [
      { id: 's1', name: '[작가갑] 사과', fileName: '[작가갑] 사과.zip',
        path: 'C:\\lib\\[작가갑] 사과.zip', kind: 'archive', ext: '.zip',
        size: 1024, mtime: Date.now() },
      { id: 's2', name: '[작가을] 사과', fileName: '[작가을] 사과.zip',
        path: 'C:\\lib\\[작가을] 사과.zip', kind: 'archive', ext: '.zip',
        size: 1024, mtime: Date.now() },
      { id: 's3', name: '[작가을] 바나나', fileName: '[작가을] 바나나.zip',
        path: 'C:\\lib\\[작가을] 바나나.zip', kind: 'archive', ext: '.zip',
        size: 1024, mtime: Date.now() },
    ];
    state.settings.libraryBasis = 'title';
    state.settings.libraryOrder = 'asc';
    state.setLibrary({ path: 'C:\\lib', items: [...items], scanning: false });
    state.setView('library');
    library.setLibrarySearch('');
    assert.strictEqual(grid.children.length, 3, 'all shown initially');
    // Typing path: debounced, not per keystroke.
    const search = document.getElementById('searchInput');
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const fireSearch = (type, init = {}) => {
      for (const f of search._listeners[type] || []) f(init);
    };
    const settleSearch = () => sleep(library.SEARCH_DEBOUNCE_MS + 60);
    search.value = '사';
    fireSearch('input');
    search.value = '사과';
    fireSearch('input');
    assert.strictEqual(grid.children.length, 3,
      'typing does not filter synchronously');
    await settleSearch();
    assert.strictEqual(grid.children.length, 2, 'debounced typing filters');
    // A programmatic set cancels a pending typed query: the stale
    // timer must not re-apply it over the cleared state.
    search.value = '바나나';
    fireSearch('input');
    library.setLibrarySearch('');
    assert.strictEqual(grid.children.length, 3, 'programmatic clear immediate');
    await settleSearch();
    assert.strictEqual(grid.children.length, 3, 'stale debounce dropped');
    assert.strictEqual(search.value, '', 'query stays cleared');
    // IME composition: intermediate jamo never filters; the
    // committed syllable schedules one debounced pass.
    fireSearch('compositionstart');
    search.value = 'ㅅ';
    fireSearch('input', { isComposing: true });
    await settleSearch();
    assert.strictEqual(grid.children.length, 3,
      'composition does not filter');
    search.value = '사과';
    fireSearch('compositionend');
    assert.strictEqual(grid.children.length, 3,
      'compositionend still debounced');
    await settleSearch();
    assert.strictEqual(grid.children.length, 2, 'committed query filters');
    // Esc during composition belongs to the IME: query survives.
    document.activeElement = search;
    keydown({ key: 'Escape', isComposing: true });
    assert.strictEqual(search.value, '사과', 'IME Esc does not clear search');
    document.activeElement = null;
    // Enter flushes a pending typed query at once.
    search.value = '바나나';
    fireSearch('input');
    fireSearch('keydown', { key: 'Enter' });
    assert.strictEqual(grid.children.length, 1, 'Enter flushes search');
    // Query length cap (single source enforces it for every path).
    library.setLibrarySearch('가'.repeat(600));
    assert.strictEqual([...search.value].length, library.SEARCH_MAX_LENGTH,
      'search query capped');
    library.setLibrarySearch('사과');
    assert.strictEqual(grid.children.length, 2, 'back to 사과 results');
    // Tag chip click replaces the query and recomputes at once
    // (regression: pending restore used to overwrite the new query).
    const chip = grid.children[1].querySelector('.tag-chip');
    assert.ok(chip, 'tag chip present');
    for (const f of chip._listeners.click || []) {
      f({ stopPropagation() {} });
    }
    assert.strictEqual(search.value, '작가을', 'tag replaces query');
    assert.strictEqual(grid.children.length, 2,
      'tag results recomputed (사과+바나나 of 작가을)');
    // Clear path.
    library.setLibrarySearch('');
    assert.strictEqual(grid.children.length, 3, 'clear restores all');
    // Basis switch path keeps query, recomputes scope.
    library.setLibrarySearch('작가갑');
    assert.strictEqual(grid.children.length, 1, 'author query in title basis');
    library.setLibraryBasisOrder('filename', 'asc');
    assert.strictEqual(search.value, '작가갑', 'query kept across basis');
    assert.strictEqual(grid.children.length, 1,
      'results recomputed for filename basis');
    library.setLibraryBasisOrder('title', 'asc');
    library.setLibrarySearch('');
    document.activeElement = null;
    await tick(); // let async saveSettings settle before later tests
    console.log('frontend.test.js: v2.3.0 search tests passed');
  }

  // --- search matcher cache + input caps + override flush ---
  {
    const item = {
      id: 'cache1', name: '[작가갑] 사과', fileName: '[작가갑] 사과.zip',
      path: 'C:\\lib\\cache1.zip', kind: 'archive', ext: '.zip',
      tags: ['작가갑'], title: '사과', size: 1024, mtime: Date.now(),
    };
    state.setLibrary({ path: 'C:\\lib', items: [item], scanning: false });
    state.setView('library');
    library.setLibrarySearch('사과');
    assert.ok(library.matchesSearch(item), 'matcher hits before rename');
    // In-place rename mutation must not serve a stale haystack.
    item.name = '[작가을] 바나나';
    item.fileName = '[작가을] 바나나.zip';
    item.tags = ['작가을'];
    item.title = '바나나';
    assert.ok(!library.matchesSearch(item),
      'haystack cache invalidated by rename fields');
    library.setLibrarySearch('바나나');
    assert.ok(library.matchesSearch(item), 'matcher hits renamed item');
    library.setLibrarySearch('');
    // Background color: only plain hex reaches the CSS variable.
    assert.strictEqual(settingsMod.safeBackground('#a1B2c3'), '#a1B2c3');
    assert.strictEqual(settingsMod.safeBackground('url(https://x)'), '#111111');
    assert.strictEqual(settingsMod.safeBackground(''), '#111111');
    // Per-book override: switching books inside the debounce
    // window flushes the previous book's write instead of losing it.
    const bookSettings = await import('../src/js/book-settings.js');
    const bookA = { path: 'C:\\lib\\a.zip' };
    const bookB = { path: 'C:\\lib\\b.zip' };
    await bookSettings.loadBookOverrides(bookA);
    bookSettings.setBookOverride({ brightness: 150 });
    await bookSettings.loadBookOverrides(bookB);
    assert.ok(bookSettingsSaves.some(
      (s) => s.key === bookA.path && s.data.brightness === 150),
    'pending override flushed on book switch');
    console.log('frontend.test.js: search debounce/cache tests passed');
  }

  // --- v2.1.0 fullscreen exit paths ---
  {
    const before = fullscreenToggles;
    // F11 works even with focus in the search field.
    document.activeElement = document.getElementById('searchInput');
    document.activeElement.tagName = 'INPUT';
    keydown({ key: 'F11' });
    assert.strictEqual(fullscreenToggles, before + 1,
      'F11 toggles with field focus');
    keydown({ key: 'Enter', altKey: true });
    assert.strictEqual(fullscreenToggles, before + 2,
      'Alt+Enter toggles with field focus');
    // Esc in fullscreen exits fullscreen, not staged navigation.
    state.setIsFullscreen(true);
    document.activeElement = null;
    keydown({ key: 'Escape' });
    assert.strictEqual(fullscreenToggles, before + 3,
      'Esc exits fullscreen first');
    state.setIsFullscreen(false);
    console.log('frontend.test.js: v2.1.0 fullscreen tests passed');
  }

  // Reader: direction rule, boundary arm, explicit volume, delete book.
  const vols = [1, 2].map((n) => ({
    id: `vol${n}`, name: `vol ${n}`, fileName: `vol ${n}.zip`,
    path: `C:\\lib\\vol ${n}.zip`, kind: 'archive', ext: '.zip',
    size: 2048, mtime: Date.now(),
  }));
  state.setLibrary({ path: 'C:\\lib', items: [...vols], scanning: false });
  library.renderLibrary({ resetScroll: true });
  state.settings.autoNextVolume = true;
  state.settings.spread = false;
  state.settings.direction = 'rtl';
  await readerMod.openReaderBook(vols[0], vols, 0, 'C:\\lib', 0);
  assert.strictEqual(state.view, 'reader');
  assert.strictEqual(document.title, 'vol 1 - ViewShelf');
  assert.ok(document.getElementById('directionBtn').classList.contains('hidden'),
    'direction button hidden in single-page view');
  keydown({ key: 'ArrowRight' }); // single page: right = next even in rtl
  assert.strictEqual(state.reader.page, 1, 'single-page ArrowRight is next');
  keydown({ key: 'ArrowRight' }); // boundary: arm only
  await tick();
  assert.strictEqual(state.reader.item.id, 'vol1', 'first boundary press arms');
  assert.ok(document.getElementById('toast').textContent.includes('한 번 더'),
    'arm toast shown');
  keydown({ key: 'ArrowLeft' }); // opposite input disarms + moves back
  assert.strictEqual(state.reader.page, 0);
  readerMod.goToPage(1);
  keydown({ key: 'ArrowRight' });
  await tick();
  assert.strictEqual(state.reader.item.id, 'vol1', 're-armed, not moved yet');
  keydown({ key: 'ArrowRight' }); // second press moves
  await tick();
  assert.strictEqual(state.reader.item.id, 'vol2', 'second boundary press moves');
  assert.strictEqual(state.reader.page, 0);
  // Spread + rtl: ArrowRight is previous.
  state.settings.spread = true;
  readerMod.renderReader();
  assert.ok(!document.getElementById('directionBtn').classList.contains('hidden'),
    'direction button shown in spread');
  readerMod.goToPage(1);
  keydown({ key: 'ArrowRight' });
  assert.strictEqual(state.reader.page, 0, 'spread rtl ArrowRight is previous');
  state.settings.spread = false;
  readerMod.renderReader();
  // Explicit volume move is immediate.
  await readerMod.goVolume(-1);
  assert.strictEqual(state.reader.item.id, 'vol1', 'explicit volume move immediate');
  // Delete the book being read: next volume opens (v2.2.0).
  pending = deleteMod.requestDeleteReaderItem(false);
  await tick();
  assert.strictEqual(document.getElementById('deleteTitle').textContent,
    '휴지통으로 이동?');
  document.getElementById('deleteConfirmBtn').click();
  assert.strictEqual(await pending, true, 'reader delete succeeded');
  assert.strictEqual(state.view, 'reader', 'next volume opens after delete');
  assert.strictEqual(state.reader.item.id, 'vol2', 'next in order opened');
  assert.ok(!state.library.items.some((i) => i.id === 'vol1'),
    'deleted book gone from list');
  // Deleting the last volume returns to the library.
  pending = deleteMod.requestDeleteReaderItem(false);
  await tick();
  document.getElementById('deleteConfirmBtn').click();
  assert.strictEqual(await pending, true, 'last volume delete succeeded');
  assert.strictEqual(state.view, 'library', 'no next volume: back to list');
  assert.strictEqual(document.title, 'ViewShelf');
  console.log('frontend.test.js: v2.0.0 reader boundary/delete tests passed');

  // Page-loader timeout timers (300s race) would keep Node alive.
  process.exit(0);
})().catch((err) => {
  console.error(err);
  process.exit(1);
});


// v2.5.0 feedback batch static guards.
{
  // Scroll jump guards.
  assert.ok(css.includes('scrollbar-gutter: stable'), 'scrollbar gutter reserved');
  assert.ok(css.includes('overflow-anchor: none'), 'scroll anchoring off');
  assert.ok(app.includes('suppressFocusShift'), 'programmatic focus does not edge-shift');
  // Chunk coalescing.
  assert.ok(app.includes('flushPendingChunks'), 'scan chunks coalesced');
  // Meta off hides format label too.
  assert.ok(!app.includes(': kindLabel(item);'), 'kind label is meta-only');
  // Resume is a cover progress bar, not a bar chip (v2.6.0).
  assert.ok(!html.includes('id="resumeBar"'), 'resume chip removed');
  assert.ok(css.includes('.resume-progress'), 'resume progress style');
  // Rename dialog uses the window width.
  assert.ok(css.includes('width: min(1240px, 96vw)'), 'rename dialog wide');
  // Wheel pages proportionally, no 220ms lock discarding notches.
  assert.ok(app.includes('wheelPageSteps'), 'wheel accumulation wired');
  assert.ok(!app.includes('now - wheelLock < 220'), 'wheel lock removed');
  console.log('frontend.test.js: v2.5.0 static checks passed');
}

// v2.6.0 keep-list static guards.
{
  assert.ok(app.includes('resume-progress'), 'resume progress bar wired');
  assert.ok(app.includes('openFromStart') || app.includes('fromStart'), 'open from start');
  assert.ok(app.includes('libraryLoading'), 'library loading placeholder');
  assert.ok(!app.includes("addEventListener('dblclick'"), 'click zoom removed');
  assert.ok(app.includes('wheel_no_turn'), 'wheel no-turn meta log');
  assert.ok(app.includes('listArchiveEntries'), 'archive contents wiring');
  assert.ok(app.includes('alt-hints') && app.includes('data-shortcut'), 'alt shortcut hints');
  assert.ok(html.includes('id="readerRevealBtn"') && html.includes('id="archiveContentsBtn"'),
    'reader more-menu reveal/archive buttons');
  assert.ok(css.includes('.click-zone { position: absolute; top: 0; bottom: 0; width: 50%'),
    'half click zones');
  console.log('frontend.test.js: v2.6.0 static checks passed');
}

// v2.6.1 folder badge + category terminology + scan zero text.
{
  assert.ok(app.includes('kind-badge'), 'folder badge wired');
  assert.ok(css.includes('.kind-badge'), 'folder badge style');
  assert.ok(app.includes("querySelectorAll('.resume-progress, .kind-badge, .dup-badge, .mark-badge, .pair-badge, .raw-badge, .video-badge')"),
    'badge survives cover image');
  assert.ok(app.includes('scan.readingStart'), 'no 0-count scan text');
  assert.ok(!html.includes('태그') && !html.includes('작가 기준'),
    'category terminology in html');
  console.log('frontend.test.js: v2.6.1 static checks passed');
}

// v2.7.0 recent folders / drag-drop / duplicates static guards.
{
  assert.ok(html.includes('id="recentFolders"'), 'recent folders container');
  assert.ok(html.includes('id="setRecentEnabled"'), 'recent toggle in settings');
  assert.ok(app.includes('recordRecentFolder'), 'recent recording wired');
  assert.ok(app.includes('onDragDrop'), 'native drag-drop wired');
  assert.ok(html.includes('id="duplicatesOnlyBtn"'), 'duplicates filter button');
  assert.ok(app.includes('dup-badge'), 'duplicate badge wired');
  console.log('frontend.test.js: v2.7.0 static checks passed');
}

// Self-review pass guards (frontend): extraction timer, settings
// save race, glass blur, terminology, tooltips, Ctrl+, toggle.
{
  const pagesSrc = readText(path.join(root, 'src/js/pages.js'), 'utf8');
  assert.ok(pagesSrc.includes('finally(() => clearTimeout(timer))'),
    'extraction timeout timer cleared on settle');
  const utilSrc = readText(path.join(root, 'src/js/util.js'), 'utf8');
  assert.ok(utilSrc.includes('saveQueue = saveQueue.then(run, run)'),
    'settings saves serialized');
  assert.ok(!css.includes('backdrop-filter: var('),
    'no backdrop blur anywhere (solid translucent glass)');
  assert.ok(!/#libraryBar \{[^}]*backdrop-filter/.test(css),
    'library bar blur removed');
  for (const text of [html, app]) {
    assert.ok(!text.includes('아카이브'), '압축파일 terminology unified');
  }
  assert.ok(app.includes("'menu.reveal': '탐색기에서 위치 열기'")
    && app.includes("'reader.revealInExplorer': '탐색기에서 위치 열기'"),
  'reveal naming unified');
  assert.ok(app.includes('Local image collection viewer')
    && html.includes('로컬 이미지 컬렉션 뷰어'), 'tagline positioning unified');
  assert.ok(app.includes("'settings.advancedToggle': 'Details'"),
    'en Advanced tab vs Details summary separated');
  // Every static button carries a tooltip; the delete confirm
  // button's label is dynamic, so delete.js mirrors it to title.
  for (const m of html.matchAll(/<button[^>]*>/g)) {
    if (m[0].includes('id="deleteConfirmBtn"')) continue;
    assert.ok(m[0].includes('title='), `button has title: ${m[0].slice(0, 60)}`);
  }
  assert.ok(app.includes('confirmBtn.title = confirmLabel'),
    'delete confirm title mirrors label');
  const controlsSrc = readText(
    path.join(root, 'src/js/controls.js'), 'utf8');
  assert.ok(controlsSrc.includes(
    "if (els.settingsPanel.classList.contains('hidden')) openSettings();"),
  'Ctrl+, toggles settings');
  const bridgeSrc = readText(path.join(root, 'src/bridge.js'), 'utf8');
  assert.ok(bridgeSrc.includes('앱 초기화 실패 —'), 'bridge noun-form failure');
  assert.ok(!app.includes('menuText(') && !app.includes('tOr('),
    'dead i18n fallbacks removed');
  console.log('frontend.test.js: self-review static checks passed');
}

// v2.7.2 start screen: glass card, no duplicate open buttons,
// 보던 것 strip, rail hidden without a list, glass rail/bar.
{
  const resume = readText(path.join(root, 'src/js/resume.js'), 'utf8');
  const rail = readText(path.join(root, 'src/js/index-rail.js'), 'utf8');
  assert.ok(html.includes('start-card') && html.includes('id="startIcon"'),
    'start glass card with icon');
  assert.ok(!html.includes('emptyOpenBtn') && !html.includes('emptyOpenFileBtn'),
    'no duplicate open buttons on start screen');
  assert.ok(html.includes('EPUB·TXT·DOCX·HWPX'), 'formats in start hint');
  assert.ok(resume.includes('recent-strip') && resume.includes('recent-card-remove'),
    'continue-viewing cover strip with remove');
  assert.ok(rail.includes('hasLibraryPath'), 'rail requires an open list');
  assert.ok(css.includes('#libraryBody:has(> #indexRail:not(.hidden))'),
    'scrollbar clear of rail');
  console.log('frontend.test.js: v2.7.2 start screen checks passed');
}

// v2.7.3: 보던 것/최근 폴더 지우기·저장 끄기, 반투명 네비바,
// 스크롤 인덱스 레일은 스크롤바 왼편.
{
  const resume = readText(path.join(root, 'src/js/resume.js'), 'utf8');
  const recent = readText(path.join(root, 'src/js/recent.js'), 'utf8');
  const settings = readText(path.join(root, 'src/js/settings.js'), 'utf8');
  assert.ok(resume.includes("t('recent.clearAll')")
    && resume.includes("t('recent.disableSave')"),
    'continue-viewing clear-all + turn-off on start screen');
  assert.ok(recent.includes("t('recent.clearAll')")
    && recent.includes("t('recent.disableSave')"),
    'recent folders clear-all + turn-off on start screen');
  assert.ok(!/\.recent-card-remove \{[^}]*opacity: 0;/.test(css),
    'continue-viewing remove button always visible');
  assert.ok(settings.includes('disableResumeBody')
    && settings.includes('disableRecentBody'),
    'disabling saving confirms record deletion');
  assert.ok(/--glass: rgba\(\d+, \d+, \d+, 0\.7\d\)/.test(css),
    'nav bars translucent with contrast floor (v2.8.5)');
  assert.ok(/#indexRail \{\n  position: absolute; right: 26px;/.test(css),
    'index rail left of scrollbar');
  assert.ok(css.includes('padding-right: 62px'),
    'list pads clear of rail');
  console.log('frontend.test.js: v2.7.3 start-screen/glass/rail checks passed');
}

// Search debounce + frontend perf/security review guards.
{
  const controls = readText(
    path.join(root, 'src/js/controls.js'), 'utf8');
  const librarySrc = readText(
    path.join(root, 'src/js/library.js'), 'utf8');
  const sortSrc = readText(
    path.join(root, 'src/js/library-sort.js'), 'utf8');
  const readerSrc = readText(
    path.join(root, 'src/js/archive-contents.js'), 'utf8');
  // Typing debounced; programmatic paths stay immediate.
  assert.ok(controls.includes("setLibrarySearch(els.search.value, { typing: true })"),
    'typing path debounced');
  assert.ok(controls.includes("addEventListener('compositionstart'")
    && controls.includes("addEventListener('compositionend'"),
  'IME composition handled');
  assert.ok(controls.includes('e.isComposing || e.keyCode === 229'),
    'IME keys not treated as shortcuts');
  assert.ok(librarySrc.includes('cancelPendingLibrarySearch()'),
    'pending search cancellable by programmatic paths');
  // One matcher per filter pass + haystack cache.
  assert.ok(sortSrc.includes('export function searchMatcher()')
    && sortSrc.includes('new WeakMap()'), 'matcher ctx + haystack cache');
  assert.ok(librarySrc.includes('items.filter(searchMatcher())'),
    'chunk flush uses one matcher');
  // Archive-contents filter debounced with cached page maps.
  assert.ok(readerSrc.includes('archiveFilterTimer')
    && readerSrc.includes('archiveEntryPageMaps()'),
  'archive filter debounce + page-map cache');
  // Input length caps.
  for (const probe of ['id="searchInput" type="search" maxlength="512"',
    'id="settingsSearch" type="search" maxlength="128"',
    'id="renameSingleInput" type="text" maxlength="255"',
    'id="passwordInput" type="password" maxlength="4096"']) {
    assert.ok(html.includes(probe), `input cap ${probe}`);
  }
  assert.ok(app.includes('input.maxLength = 255'),
    'dynamic rename inputs capped');
  // Background setting cannot smuggle a CSS url() into --bg.
  assert.ok(app.includes('safeBackground(settings.background)'),
    'background color validated');
  console.log('frontend.test.js: search debounce/perf guards passed');
}

// v2.7.5: open button back to icon+열기; library bar floats over
// the scrolling list so glass translucency is actually visible
// (in-flow over the near-black body it read as opaque).
{
  const libBar = html.slice(html.indexOf('id="libraryBar"'),
    html.indexOf('id="libUpBtn"'));
  assert.ok(libBar.includes('📁 <span data-i18n="library.openShort">열기</span>'),
    'open button is folder icon + 열기');
  assert.ok(libBar.includes('data-i18n-aria="library.openMenuTitle"')
    && libBar.includes('data-i18n-title="library.openFolderTitle"'),
    'open button aria names the menu, folder item keeps folder title');
  assert.ok(/#libraryBar \{\n  position: absolute;/.test(css),
    'library bar overlays the list');
  assert.ok(css.includes('padding-top: calc(var(--library-bar-h) + 26px)'),
    'list reserves floating bar height');
  assert.ok(css.includes('background: var(--glass-sheen), var(--glass)'),
    'glass sheen on bars');
  const librarySrc = readText(
    path.join(root, 'src/js/library.js'), 'utf8');
  assert.ok(librarySrc.includes('syncLibraryBarHeight')
    && librarySrc.includes('topOffset: libTopOffset()'),
    'bar height measured, virtualization offset follows');
  const deleteSrc = readText(
    path.join(root, 'src/js/delete.js'), 'utf8');
  assert.ok(deleteSrc.includes('topOffset: libraryTopOffset()'),
    'rubber-band geometry uses floating-bar offset');
  console.log('frontend.test.js: v2.7.5 open label/floating glass bar checks passed');
}

// v2.7.5 settings overhaul: card groups, toggle switches, uniform
// controls, danger actions, default reset, tab keyboard nav.
{
  const settingsSrc = readText(
    path.join(root, 'src/js/settings.js'), 'utf8');
  assert.ok(css.includes('.settings-section {')
    && css.includes('border-radius: 14px'), 'settings card groups');
  assert.ok(css.includes('#settingsPanel input[type="checkbox"]')
    && css.includes('appearance: none'), 'toggle switches');
  assert.ok(css.includes('.setting-actions .danger-action'),
    'danger actions separated');
  assert.ok(html.includes('class="bar-btn danger-action"'),
    'clear/unregister buttons marked danger');
  assert.ok(settingsSrc.includes('refreshSettingDefaults')
    && settingsSrc.includes('SETTING_DEFAULTS')
    && settingsSrc.includes('setting-reset'),
    'default indication + per-row reset');
  assert.ok(settingsSrc.includes("e.key === 'ArrowRight'")
    && settingsSrc.includes('aria-selected'),
    'tab arrow navigation + aria');
  assert.ok(html.includes('data-i18n="group.readingDefault"')
    && html.includes('data-i18n="group.screenStart"')
    && html.includes('data-i18n="group.explorerDiag"'),
    'previously headless groups titled');
  console.log('frontend.test.js: v2.7.5 settings overhaul checks passed');
}

// v2.7.6: glass/background transparency settings, adaptive theme,
// transparent window, meta-txt info dialog.
{
  const settingsSrc = readText(
    path.join(root, 'src/js/settings.js'), 'utf8');
  const stateSrc = readText(
    path.join(root, 'src/js/state.js'), 'utf8');
  const readerSrc = readText(
    path.join(root, 'src/js/reader.js'), 'utf8');
  const conf = JSON.parse(readText(
    path.join(root, 'src-tauri/tauri.conf.json'), 'utf8'));
  assert.ok(html.includes('id="setGlassTransparency"')
    && html.includes('id="setBackgroundTransparency"'),
    'transparency sliders present');
  assert.ok(stateSrc.includes('glassTransparency: 45')
    && stateSrc.includes('backgroundTransparency: 0'),
    'transparency defaults');
  assert.ok(settingsSrc.includes('themeForBackground')
    && settingsSrc.includes('applyTheme'),
    'theme derived from background');
  assert.strictEqual(conf.app.windows[0].transparent, true,
    'transparent window for background transparency');
  assert.ok(css.includes('body.fullscreen { --bg-alpha: 1; }'),
    'fullscreen backdrop opaque');
  assert.ok(css.includes('rgba(var(--bg-rgb), var(--bg-alpha))'),
    'background alpha applied');
  assert.ok(html.includes('id="readerInfoBtn"')
    && html.includes('id="infoOverlay"'),
    'info button + dialog present');
  assert.ok(readerSrc.includes('infoTexts')
    && readerSrc.includes('text.textContent = info.text'),
    'info texts rendered as text only');
  console.log('frontend.test.js: v2.7.6 theme/transparency/info checks passed');
}

// v2.7.7: Buy Me a Coffee support button (start screen + About),
// opened in the external browser via a fixed-URL backend command.
{
  const bridgeSrc = readText(path.join(root, 'src/bridge.js'), 'utf8');
  const settingsSrc = readText(
    path.join(root, 'src/js/settings.js'), 'utf8');
  assert.strictEqual((html.match(/data-support-link/g) || []).length, 2,
    'support button on start screen and in About');
  assert.ok(html.includes('support-btn')
    && css.includes('.support-btn') && css.includes('#ffdd00'),
    'default-yellow support button');
  assert.ok(bridgeSrc.includes("['open_support_link']")
    && settingsSrc.includes('openSupportLink'),
    'support link opens via backend command');
  console.log('frontend.test.js: v2.7.7 support link checks passed');
}

// v2.8.0: RAW preview + culling + plugins.
{
  const bridgeSrc = readText(path.join(root, 'src/bridge.js'), 'utf8');
  for (const cmd of ['get_photo_marks', 'set_photo_mark', 'get_exif',
    'get_photo_image', 'plugin_status', 'download_plugin']) {
    assert.ok(bridgeSrc.includes(`['${cmd}'`), `bridge ${cmd}`);
  }
  assert.ok(html.includes('id="filterChips"'), 'filter chips row');
  assert.ok(html.includes('id="pluginNotice"'), 'plugin notice bar');
  assert.ok(html.includes('id="compareOverlay"'), 'compare overlay');
  assert.ok(html.includes('id="exifOverlay"')
    && html.includes('id="histogramCanvas"'), 'exif + histogram');
  assert.ok(css.includes('.mark-badge') && css.includes('#pluginNotice')
    && css.includes('.compare-grid'), 'culling styles');
  assert.ok(app.includes('rateCurrentPhoto')
    && app.includes('reader.photoBook'),
    'photo rating keys wired');
  assert.ok(app.includes("showPluginNotice('pdf'"),
    'pdf missing shows notice');
  assert.ok(app.includes('cullMatches'), 'culling filter in matcher');
  const workflow = readText(
    path.join(root, '.github/workflows/build.yml'), 'utf8');
  assert.ok(workflow.includes('viewshelf-plugin-*.zip')
    && workflow.includes('viewshelf-plugins.json'),
    'CI attaches plugin assets');
  assert.ok(workflow.includes("if: github.event_name != 'pull_request'"),
    'PRs run fast tests only, Windows build on main/tag/dispatch');
  console.log('frontend.test.js: v2.8.0 culling/plugin checks passed');
}

// v2.8.1: culling exposure + native download (no curl/console).
{
  assert.ok(html.includes('id="cullBar"') && html.includes('id="cullCompareBtn"'),
    'library culling bar with compare entry');
  assert.ok(html.includes('id="readerCullBar"') && html.includes('data-rate="5"')
    && html.includes('id="readerPickBtn"') && html.includes('id="readerRejectBtn"')
    && html.includes('id="rawStateBadge"') && html.includes('id="rawDevelopBtn"'),
    'reader rating bar + RAW state + develop entry');
  assert.ok(html.includes('data-cull-menu'), 'reader more-menu culling entries');
  assert.ok(css.includes('#readerCullBar') && css.includes('.cull-star')
    && css.includes('#cullBar'), 'culling exposure styles');
  const pluginRs = readText(
    path.join(root, 'src-tauri/src/library/plugin.rs'), 'utf8');
  assert.ok(!pluginRs.includes('curl'), 'no curl subprocess download');
  assert.ok(pluginRs.includes('ureq::Agent') && pluginRs.includes('https_only(true)'),
    'native https download');
  assert.ok(pluginRs.includes('plugin_release_missing'),
    'missing release asset reported distinctly');
  console.log('frontend.test.js: v2.8.1 exposure/download checks passed');
}
// v2.8.2: nested delete + library cursor coherence.
{
  const cursorJs = readText(path.join(root, 'src/js/library-cursor.js'), 'utf8');
  assert.ok(cursorJs.includes('ensureLibraryCursor')
    && cursorJs.includes('moveLibraryCursor')
    && cursorJs.includes('cursorFocusBlocked'), 'cursor module');
  const libraryJs = readText(path.join(root, 'src/js/library.js'), 'utf8');
  assert.ok((libraryJs.match(/ensureLibraryCursor\(/g) || []).length >= 4,
    'cursor ensured on render/scan/restore paths');
  assert.ok(libraryJs.includes('neighborId'), 'delete lands cursor on neighbour');
  const deleteRs = readText(path.join(root, 'src-tauri/src/delete.rs'), 'utf8');
  assert.ok(deleteRs.includes('"nested-archive"'), 'backend nested delete');
  console.log('frontend.test.js: v2.8.2 nested/cursor checks passed');
}

// v2.8.4: convert-replace, manual plugin placement, contrast,
// icon cull buttons, misclick-safe bars, notice lifetime, home.
{
  assert.ok(html.includes('id="libHomeBtn"'), 'home button next to open');
  assert.ok(app.includes('goStartScreen()'), 'home goes to start screen');
  assert.ok(html.includes('id="menuConvertBtn"'), 'convert in more menu');
  assert.ok(app.includes('runConvert') && app.includes('syncNoticeLifecycle'),
    'convert runner + notice lifecycle');
  assert.ok(!app.includes('showTrashOriginalNotice'),
    'no keep-original convert flow');
  assert.ok(css.includes('.cull-icon-btn')
    && css.includes('#readerCullBar::after'),
    'icon buttons + misclick halo');
  assert.ok(css.includes('var(--star-off)')
    && css.includes('var(--accent-strong)'),
    'theme-driven star/primary colors');
  const controlsJs = readText(path.join(root, 'src/js/controls.js'), 'utf8');
  assert.ok(controlsJs.includes('#readerCullBar, #pluginNotice'),
    'cull/notice bars blocked from page turn');
  const pluginRs = readText(
    path.join(root, 'src-tauri/src/library/plugin.rs'), 'utf8');
  assert.ok(pluginRs.includes('install_plugin_from_local_zip')
    && pluginRs.includes('find_plugin_dll'),
    'manual plugin placement discovery');
  assert.ok(pluginRs.includes('"replaced": true'),
    'convert replaces original');
  const resumeJs = readText(path.join(root, 'src/js/resume.js'), 'utf8');
  assert.ok(!resumeJs.includes('resume.status'),
    'settings shows resume count only, not the list');
  console.log('frontend.test.js: v2.8.4 checks passed');
}

// v2.8.5 self-review fixes.
{
  const read = (f) => readText(path.join(root, f), 'utf8');
  const cullingJs = read('src/js/culling.js');
  const noticeJs = read('src/js/plugin-notice.js');
  const readerJs = read('src/js/reader.js');
  const webtoonJs = read('src/js/webtoon.js');
  const deleteJs = read('src/js/delete.js');
  const controlsJs = read('src/js/controls.js');
  const libraryJs = read('src/js/library.js');
  const cursorJs = read('src/js/library-cursor.js');
  const menuJs = read('src/js/menu.js');
  const pluginRs = read('src-tauri/src/library/plugin.rs');
  const photoRs = read('src-tauri/src/library/photo.rs');
  // Convert: archive-only menu, confirm with non-image count,
  // backend refusal + ZIP64/duplicate guards, safe_join, fsync.
  assert.ok(noticeJs.includes("kind === 'archive'"), 'convert menu archive only');
  assert.ok(!noticeJs.includes("'nested-archive', 'archive-chapter', 'container'"),
    'convert menu hides virtual kinds');
  assert.ok(noticeJs.includes('convertPreview')
    && noticeJs.includes('confirmNonImage')
    && noticeJs.includes('confirmPassword'), 'convert confirmation');
  assert.ok(pluginRs.includes('convert_unsupported_kind')
    && pluginRs.includes('convert_duplicate_entries')
    && pluginRs.includes('CONVERT_MAX_ENTRIES')
    && pluginRs.includes('safe_join(&staging')
    && pluginRs.includes('create_new(true)')
    && pluginRs.includes('sync_all()'), 'convert backend guards');
  assert.ok(noticeJs.includes('stillHere'), 'convert completion owner check');
  assert.ok(noticeJs.includes('noticeBusy()'), 'notice priority');
  // XMP: label only on explicit flag change, -1 normalized.
  assert.ok(photoRs.includes('label_change')
    && photoRs.includes('xmp_read_failed'), 'xmp label/read rules');
  assert.ok(cullingJs.includes('normalizeMark')
    && cullingJs.includes('flag !== null'), 'mark normalization + flagChanged');
  // Page-change photo UI sync.
  assert.ok(readerJs.includes('syncPageUi();\n  syncReaderPhotoUi();'),
    'goToPage syncs photo UI');
  assert.ok(webtoonJs.includes('syncReaderPhotoUi()'),
    'webtoon scroll syncs photo UI');
  // PDF pending from resolveAndShow + clear paths.
  assert.ok(readerJs.includes('pendingPdfItem = { target }'),
    'resolveAndShow sets pending PDF');
  assert.ok(readerJs.includes('clearPendingPdf'), 'pending PDF clear');
  // Cull filter reset on entry, measured bar height.
  assert.ok(libraryJs.includes('resetCullFilter()'), 'filter reset on entry');
  assert.ok(cullingJs.includes('--cull-bar-h'), 'cull bar measured');
  assert.ok(css.includes('var(--cull-bar-h'), 'grid reserves cull bar');
  // Cursor: passive ensure does not focus/scroll.
  assert.ok(cursorJs.includes('if (!opts.focus'), 'cursor passive default');
  assert.ok(libraryJs.includes('ensureLibraryCursor({ focus: true })'),
    'explicit cursor focus paths');
  // Shortcuts: settings/help gate + hidden mode keys.
  assert.ok(controlsJs.includes('settingsOpen || helpOpen'),
    'behind-panel shortcuts blocked');
  assert.ok(controlsJs.includes('modeKeysHidden'), 'hidden mode keys blocked');
  // Update: timer recheck, guards, marker rollback.
  assert.ok(noticeJs.includes('settings.autoUpdateCheck !== false')
    && noticeJs.includes('if (updating'), 'update timer/guard');
  assert.ok(pluginRs.includes('UPDATE_RUNNING')
    && pluginRs.includes('update-pending')
    && pluginRs.includes('confirm_update_start'), 'update backend guard/marker');
  // Plugins: status without load, narrow search dirs.
  assert.ok(pluginRs.includes('Status query WITHOUT loading'),
    'plugin status no load');
  assert.ok(!pluginRs.includes('dirs.push(exe);'),
    'plugin search dirs narrowed');
  assert.ok(pluginRs.includes('restart_required'), 'plugin restart detail');
  // Delete: outer next, photo source target, danger focus.
  assert.ok(deleteJs.includes('outerAfterDelete'), 'chapter delete outer next');
  assert.ok(deleteJs.includes("kind: 'photo', path: page.source"),
    'photo delete from source');
  assert.ok(deleteJs.includes('danger && !result && !focusConfirm ? cancelBtn : confirmBtn')
    && deleteJs.includes('focusConfirm: true'),
    'delete confirm focused for Enter; other danger defaults to cancel');
  // RAW badge extension-gated.
  assert.ok(cullingJs.includes('isRawSource(page.source)')
    || noticeJs.includes('isRawSource'), 'raw badge gated');
  const cellJs = read('src/js/library-cell.js');
  assert.ok(cellJs.includes('isRawSource(item.path)'), 'cell raw badge gated');
  // Tab/inert/auto-hide exceptions.
  assert.ok(controlsJs.includes("'#readerTopBar button:not([disabled])"),
    'tab focuses first control');
  assert.ok(menuJs.includes('syncBarInert')
    && menuJs.includes('uiAutoHideBlocked'), 'inert + auto-hide exceptions');
  assert.ok(css.includes('body.ui-visible .floating-bar')
    && css.includes('visibility: hidden'), 'hidden bars visibility');
  // Single ring, selection wrap, settings panel opacity.
  assert.ok(css.includes('.lib-item:focus-visible')
    && css.includes('inset 0 0 0 2px var(--accent)'), 'single cursor ring');
  assert.ok(/#selectionBar \{[^}]*flex-wrap: wrap/.test(css),
    'selection bar wraps');
  assert.ok(css.includes('var(--glass-panel'), 'settings panel opaque glass');
  console.log('frontend.test.js: v2.8.5 checks passed');
}

// v2.8.6 compare clarity + overlay stack.
{
  const read = (f) => readText(path.join(root, f), 'utf8');
  const cullingJs = read('src/js/culling.js');
  const utilJs = read('src/js/util.js');
  const html = read('src/index.html');
  const css = read('src/styles.css');
  assert.ok(utilJs.includes('layoutOverlayStack')
    && utilJs.includes("'pluginNotice', 'readerCullBar', 'exifOverlay', 'toast'"),
    'bottom overlays stack without overlap');
  assert.ok(css.includes('#readerCullBar, #exifOverlay, #readerMark { position: fixed; }'),
    'stack elements share fixed coordinates');
  assert.ok(html.includes('id="cullCompareHint"')
    && html.includes('id="readerCompareBtn"'),
    'compare entry points labeled');
  assert.ok(cullingJs.includes('compareReady')
    && cullingJs.includes('comparePickHint'), 'compare selection state text');
  assert.ok(cullingJs.includes('compare-target')
    && cullingJs.includes('syncCompareActions')
    && cullingJs.includes("key === 'ArrowRight'"),
    'compare target + rating actions + arrow focus');
  assert.ok(cullingJs.includes('returnFocus'), 'compare close restores focus');
  console.log('frontend.test.js: v2.8.6 checks passed');
}
{
  const read = (f) => readText(path.join(root, f), 'utf8');
  const html = read('src/index.html');
  const folderMode = read('src/js/folder-mode.js');
  const libraryJs = read('src/js/library.js');
  assert.ok(html.includes('id="libFolderModeBtn"')
    && html.includes('id="readerFolderModeBtn"'),
    'folder mode toggle in both top bars');
  assert.ok(folderMode.includes('folderOpenModes')
    && folderMode.includes('toggleFolderMode'),
    'folder mode remembered per folder');
  assert.ok(libraryJs.includes('folderOpenMode(item.path)'),
    'folder open respects remembered mode');
  console.log('frontend.test.js: folder mode checks passed');
}
{
  const read = (f) => readText(path.join(root, f), 'utf8');
  assert.ok(read('src-tauri/src/core.rs').includes('is_video_name'), 'video kind');
  assert.ok(read('src-tauri/src/library/cover.rs').includes('IShellItemImageFactory'),
    'shell thumbnail first');
  assert.ok(read('src/js/library.js').includes('openVideo'), 'video opens default player');
  assert.ok(read('src/js/library-cell.js').includes('video-badge'), 'video badge/icon fallback');
  console.log('frontend.test.js: video checks passed');
}

// Release process guards (2026-12-27): workflow YAML must parse and
// the release body must come from docs/releases/<tag>.md, never from
// generate_release_notes (which overwrote hand-written notes).
{
  const { execFileSync } = require('child_process');
  const workflowPath = path.join(root, '.github/workflows/build.yml');
  const workflow = readText(workflowPath, 'utf8');
  assert.ok(!workflow.includes('generate_release_notes: true'),
    'release notes are not auto-generated over hand-written notes');
  assert.ok(workflow.includes('body_path: releases/notes.md')
    && workflow.includes('docs/releases/${GITHUB_REF_NAME}.md'),
    'release body comes from docs/releases/<tag>.md');
  assert.ok(workflow.includes('python3 scripts/release_check.py --ci'),
    'CI verifies every test group actually ran, not just exit 0');
  // Indentation sanity: no tabs, every indent a multiple of 2.
  for (const [i, line] of workflow.split('\n').entries()) {
    assert.ok(!line.includes('\t'), `workflow tab at line ${i + 1}`);
    const indent = line.match(/^ */)[0].length;
    if (line.trim()) assert.strictEqual(indent % 2, 0,
      `workflow odd indent at line ${i + 1}`);
  }
  // Real YAML parse when python3+pyyaml is available (local + CI
  // ubuntu both have python3; pyyaml absence skips, not fails).
  try {
    execFileSync('python3', ['-c',
      'import yaml,sys; yaml.safe_load(open(sys.argv[1]))', workflowPath],
      { stdio: 'pipe' });
  } catch (e) {
    const out = String(e.stderr || '');
    assert.ok(out.includes('No module named'),
      `workflow YAML must parse: ${out}`);
  }
  console.log('frontend.test.js: release process checks passed');

// v2.9.0 LibRaw guards: RAW plugin loads libraw.dll dynamically,
// the core treats it as the raw plugin's sibling dependency, and
// CI fetches/builds/packages it with the LGPL text.
{
  const rawPlugin = readText(path.join(root, 'plugins-src/raw/src/lib.rs'), 'utf8');
  assert.ok(rawPlugin.includes('libraw.dll')
    && rawPlugin.includes('libraw_open_wfile')
    && rawPlugin.includes('libraw_dcraw_make_mem_image'),
    'raw plugin develops through LibRaw (wide path for Korean names)');
  const corePlugin = readText(
    path.join(root, 'src-tauri/src/library/plugin.rs'), 'utf8');
  assert.ok(corePlugin.includes('plugin_dependency_name')
    && corePlugin.includes('"raw" => Some("libraw.dll")'),
    'core knows libraw.dll is the raw plugin dependency');
  const workflow = readText(
    path.join(root, '.github/workflows/build.yml'), 'utf8');
  assert.ok(workflow.includes('scripts/fetch_libraw.py')
    && workflow.includes('scripts/build_libraw.py'),
    'CI fetches and builds LibRaw');
  // Plugin DLLs are cached by source hash; unchanged plugins skip
  // fetch/build but packaging (and thus release assets) always runs.
  assert.ok(workflow.includes('id: plugin-cache')
    && workflow.includes("hashFiles('plugins-src/raw/src/**'")
    && workflow.includes("steps.plugin-cache.outputs.cache-hit != 'true'")
    && !workflow.includes('id: libraw-cache'),
    'plugin builds are cached by source hash');
  const packageStep = workflow.slice(
    workflow.indexOf('Package plugin zips'));
  assert.ok(!packageStep.slice(0, packageStep.indexOf('run:'))
    .includes('cache-hit'),
    'plugin packaging runs even on cache hit (assets every release)');
  const librawBuilder = readText(
    path.join(root, 'scripts/build_libraw.py'), 'utf8');
  assert.ok(librawBuilder.includes('find_vcvars')
    && librawBuilder.includes('vswhere')
    && librawBuilder.includes('mkstemp')
    && !librawBuilder.includes('["cmd", "/c", bat]'),
    'LibRaw build finds vcvars dynamically and runs it via a .bat '
    + 'file, not a re-quoted cmd /c string (v2.9.0 CI failure)');
  const packager = readText(
    path.join(root, 'scripts/package_plugins.py'), 'utf8');
  assert.ok(packager.includes('libraw.dll')
    && packager.includes('LICENSE-LibRaw.txt'),
    'raw plugin zip carries libraw.dll + LGPL text');
  // 202611 snapshot pin: Nikon HE/HE* + ZR exist only there.
  // Fetch and build must agree on the commit, and both build
  // paths must refuse a source tree without the HE decoder.
  const librawFetcher = readText(
    path.join(root, 'scripts/fetch_libraw.py'), 'utf8');
  const commit = '42f89c165763272a5482a254c446337f8048e0df';
  assert.ok(librawFetcher.includes(commit)
    && librawBuilder.includes(commit)
    && librawFetcher.includes('Snapshot202611')
    && librawFetcher.includes('nikonhe.cpp')
    && librawBuilder.includes('nikonhe.obj')
    && librawBuilder.includes('sony_arw6.cpp'),
    'LibRaw pinned to 202611 snapshot commit in fetch + build');
  assert.ok(rawPlugin.includes('libraw_adjust_to_raw_inset_crop')
    && rawPlugin.includes('raf_preview_range')
    && rawPlugin.includes('jpeg_dimensions')
    && !rawPlugin.includes('len > 8192'),
    'raw plugin crops to active area and validates fallback JPEGs');
  const pagesRs = readText(
    path.join(root, 'src-tauri/src/library/pages.rs'), 'utf8');
  assert.ok(pagesRs.includes('"plugin2"')
    && pagesRs.includes('jpeg_dimensions(&bytes)'),
    'core validates plugin output before caching, old cache orphaned');
  console.log('frontend.test.js: v2.9.0 LibRaw checks passed');
}
}

// v2.9.1: self-images item never reopens the same library
// (looked like a bare refresh); per-item thumbnail refresh.
{
  const libraryJs = readText(path.join(root, 'src/js/library.js'), 'utf8');
  const folderModeJs = readText(path.join(root, 'src/js/folder-mode.js'), 'utf8');
  assert.ok(libraryJs.includes('isSelfImagesItem(item, library.path)')
    && folderModeJs.includes("endsWith('#self')")
    && folderModeJs.includes('item.path === libraryPath'),
    'self-images item opens as collection, not library refresh');
  const deleteJs = readText(path.join(root, 'src/js/delete.js'), 'utf8');
  assert.ok(deleteJs.includes('menu.refreshThumb')
    && deleteJs.includes('refreshItemCover'),
    'context menu regenerates one thumbnail');
  const mainRs = readText(path.join(root, 'src-tauri/src/main.rs'), 'utf8');
  assert.ok(mainRs.includes('async fn refresh_cover')
    && mainRs.includes('cover_thumb_keys'),
    'backend drops only the item cover rows');
  console.log('frontend.test.js: v2.9.1 checks passed');
}

// v2.9.1 freeze: webtoon pool must not re-run on an
// already-queued page (microtask loop starved input/IPC).
{
  const pagesJs = readText(path.join(root, 'src/js/pages.js'), 'utf8');
  const webtoonJs = readText(path.join(root, 'src/js/webtoon.js'), 'utf8');
  assert.ok(pagesJs.includes('coveringTask')
    && pagesJs.includes('waits.push(covering.promise)'),
    'ensurePages waits for already-queued work (frontier freeze)');
  // Slow-media page loading: urgent batches never absorb
  // prefetch, watchdog scales with declared bytes.
  assert.ok(pagesJs.includes('batch[0].urgent && !next.urgent'),
    'urgent batch does not merge prefetch');
  assert.ok(pagesJs.includes('pageExtractTimeoutMs(totalBytes)'),
    'extraction watchdog is size-scaled');
  assert.ok(pagesJs.includes('unsupported_format'),
    'HEIF unsupported notice handled');
  assert.ok(webtoonJs.includes('.then((queued) =>')
    && webtoonJs.includes('if (queued &&'),
    'webtoon pool re-runs only after queued work settles');
  assert.ok(webtoonJs.includes('poolGen')
    && webtoonJs.includes('pool.gen === gen'),
    'stale webtoon render rAF cannot scroll a newer pool');
  console.log('frontend.test.js: v2.9.1 freeze checks passed');
}

// Open-button UX: one 열기 button, small menu naming both paths.
// The folder picker hides files by design, which read as "images
// cannot be opened" when the button went straight to it; the file
// picker filter also hid every image. Guard both fixes.
{
  const controls = readText(path.join(root, 'src/js/controls.js'), 'utf8');
  const bridge = readText(path.join(root, 'src/bridge.js'), 'utf8');
  const mainRs = readText(path.join(root, 'src-tauri/src/main.rs'), 'utf8');
  for (const id of ['libOpenMenu', 'libOpenFolderItem', 'libOpenFileItem']) {
    assert.ok(ids.includes(id), `open menu ${id}`);
  }
  assert.ok(html.includes('id="libOpenFolderBtn" class="bar-btn" aria-haspopup="true"'),
    'open button announces its menu');
  assert.ok(html.includes('data-i18n="library.openFile"')
    && html.includes('Ctrl+Shift+O') && html.includes('Ctrl+O'),
    'menu items name folder/file paths with shortcuts');
  assert.ok(controls.includes("setupBarMenu('libOpenFolderBtn', 'libOpenMenu')")
    && controls.includes("$('libOpenFolderItem').addEventListener('click', pickFolder)")
    && controls.includes("$('libOpenFileItem').addEventListener('click', pickFile)"),
    'open menu wiring');
  assert.ok(!controls.includes("$('libOpenFolderBtn').addEventListener('click', pickFolder)"),
    'open button no longer jumps straight to the folder picker');
  // Dialog titles explain what each picker shows (localized).
  assert.ok(controls.includes("openDialog('folder', t('dialog.openFolderTitle'))")
    && controls.includes("openDialog('file', t('dialog.openFileTitle'))"),
    'localized dialog titles passed');
  assert.ok(bridge.includes("['open_dialog', 'kind title']"),
    'bridge forwards dialog title');
  assert.ok(mainRs.includes('dialog.set_title(title)'),
    'backend applies dialog title');
  // File filter includes images, not just archives/books.
  assert.ok(mainRs.includes('const OPEN_FILE_EXTS')
    && mainRs.includes('"jpg", "jpeg", "png", "webp"')
    && mainRs.includes('.add_filter("ViewShelf", OPEN_FILE_EXTS)'),
    'file picker filter includes images');
  assert.ok(css.includes('#libOpenMenu { left: 0; right: auto; }'),
    'open menu aligned to left edge of bar');
  console.log('frontend.test.js: open menu/dialog checks passed');
}

// LUT preview: page-mode WebGL overlay, user .cube list, presets.
{
  const lutSrc = readText(path.join(root, 'src/js/lut.js'), 'utf8');
  const mainRs = readText(path.join(root, 'src-tauri/src/main.rs'), 'utf8');
  for (const id of ['lutEnabled', 'lutSelect', 'lutStrength',
    'lutStrengthVal', 'lutLoadBtn', 'lutRemoveBtn']) {
    assert.ok(ids.includes(id), `LUT control ${id}`);
  }
  assert.ok(html.includes('data-i18n="lut.scope"')
    && html.includes('페이지 넘김에만 적용, 원본 무변경'),
  'LUT scope stated in the menu (page mode only, originals unchanged)');
  assert.ok(lutSrc.includes("reader.mode === 'book'"),
    'LUT overlay is page-mode only');
  assert.ok(!lutSrc.includes('webtoonStage'),
    'scroll mode pays nothing for LUT');
  assert.ok(lutSrc.includes("getContext('webgl'") && lutSrc.includes('uStrength')
    && lutSrc.includes('sample3d') && lutSrc.includes('sample1d'),
  'WebGL 1D/3D LUT shader with strength blending');
  assert.ok(css.includes('#bookStage canvas.lut-overlay')
    && css.includes('pointer-events: none'),
  'overlay canvas never blocks page interaction');
  assert.ok(lutSrc.includes("openDialog('lut'") && lutSrc.includes('readLutFile')
    && lutSrc.includes('lutUserFiles') && lutSrc.includes('lutRemoveBtn'),
  'user .cube load/list/remove wiring');
  assert.ok(bridge.includes("['read_lut_file', 'path']"),
    'bridge forwards read_lut_file');
  assert.ok(mainRs.includes('fn read_lut_file_at')
    && mainRs.includes('LUT_FILE_MAX_BYTES')
    && mainRs.includes('add_filter("LUT", &["cube"])')
    && mainRs.includes('"lutUserFiles": []'),
  'backend bounds .cube reads and carries LUT defaults');
  assert.ok(app.includes('syncLutUi()'),
    'settings apply syncs the LUT menu');
  console.log('frontend.test.js: LUT preview checks passed');
}

// IPC contract: bridge COMMANDS table vs Rust #[tauri::command]
// signatures and the generate_handler! list. A rename on either
// side must fail here, not at runtime on Windows.
{
  const bridge = readText(path.join(root, 'src/bridge.js'));
  const table = new Map();
  for (const m of bridge.matchAll(
    /(\w+): \['([a-z_]+)'(?:, '([^']*)')?(?:, \w+)?\]/g)) {
    const args = (m[3] || '').replace(/^@/, '').split(' ').filter(Boolean)
      .map((tok) => tok.replace(/[!?]$/, ''));
    assert.ok(!table.has(m[2]), `duplicate bridge command ${m[2]}`);
    table.set(m[2], { method: m[1], args });
  }
  const camel = (s) => s.replace(/_(\w)/g, (_, c) => c.toUpperCase());
  const rust = new Map();
  const rsFiles = [];
  (function walk(dir) {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      if (e.isDirectory()) walk(path.join(dir, e.name));
      else if (e.name.endsWith('.rs')) rsFiles.push(path.join(dir, e.name));
    }
  })(path.join(root, 'src-tauri/src'));
  for (const file of rsFiles) {
    const src = readText(file);
    for (const m of src.matchAll(
      /#\[tauri::command\]\s*(?:pub )?(?:async )?fn (\w+)\(([\s\S]*?)\)\s*(?:->|\{)/g)) {
      // Split on top-level commas only: State<'_, AppState> has one.
      const parts = []; let depth = 0; let cur = '';
      for (const ch of m[2]) {
        if (ch === '<') depth += 1;
        if (ch === '>') depth -= 1;
        if (ch === ',' && depth === 0) { parts.push(cur); cur = ''; }
        else cur += ch;
      }
      parts.push(cur);
      const params = parts.map((s) => s.trim()).filter(Boolean)
        .filter((s) => !/:\s*(State|AppHandle|WebviewWindow)\b/.test(s))
        .map((s) => camel(s.split(':')[0].trim()));
      assert.ok(!rust.has(m[1]), `duplicate rust command ${m[1]}`);
      rust.set(m[1], params);
    }
  }
  assert.deepStrictEqual([...table.keys()].sort(), [...rust.keys()].sort(),
    'bridge commands == rust commands');
  for (const [cmd, params] of rust) {
    assert.deepStrictEqual(table.get(cmd).args, params,
      `bridge args for ${cmd}`);
  }
  const mainRs = readText(path.join(root, 'src-tauri/src/main.rs'));
  const handler = mainRs.match(/generate_handler!\[([\s\S]*?)\]/)[1]
    .split(',').map((s) => s.trim().split('::').pop()).filter(Boolean);
  assert.deepStrictEqual(handler.sort(), [...rust.keys()].sort(),
    'generate_handler == rust commands');
  // Every window.viewer.<method> the modules call exists in the
  // bridge, and every bridge method is actually called somewhere.
  const specials = [...bridge.matchAll(/\b(on\w+|startWindowDrag|getPathForFile):/g)]
    .map((m) => m[1]);
  const provided = new Set([...[...table.values()].map((v) => v.method),
    ...specials]);
  const used = new Set([...app.matchAll(/window\.viewer\.(\w+)/g)]
    .map((m) => m[1]));
  for (const method of used) {
    assert.ok(provided.has(method), `viewer.${method} provided by bridge`);
  }
  for (const method of provided) {
    assert.ok(used.has(method), `viewer.${method} used by a module`);
  }
  console.log('frontend.test.js: IPC contract checks passed');
}

// Bridge runtime behavior with a fake Tauri: payload shaping,
// coercions, result transforms, event wiring, frozen API surface.
(async () => {
  const vm = require('node:vm');
  const calls = [];
  const listeners = {};
  const replies = {
    get_pages: [{ index: 0, path: 'C:\\a.jpg' }, { index: 1, path: null, notice: 'x' }],
    get_cover: { url: 'C:\\c.jpg', quality: 'preview' },
    open_book: { pages: [{ path: 'C:\\p.jpg' }, { path: 'C:\\q.jpg', url: 'keep' }] },
    log_event: Promise.reject(new Error('nope')),
  };
  const fakeWindow = {
    __TAURI__: {
      core: {
        invoke: (cmd, payload) => {
          calls.push([cmd, payload]);
          return Promise.resolve(replies[cmd] ?? null);
        },
        convertFileSrc: (p) => `asset://${p}`,
      },
      event: { listen: (ch, cb) => { listeners[ch] = cb; } },
      webviewWindow: { getCurrentWebviewWindow: () => ({ onDragDropEvent() {} }) },
    },
  };
  vm.runInNewContext(readText(path.join(root, 'src/bridge.js')),
    { window: fakeWindow, navigator: { language: 'ko' }, document: {} });
  const v = fakeWindow.viewer;
  // vm-realm objects fail deepStrictEqual prototype checks.
  const eq = (actual, expected) => assert.deepStrictEqual(
    JSON.parse(JSON.stringify(actual)), expected);
  assert.ok(Object.isFrozen(v), 'viewer API frozen');
  await v.planDelete([{ id: 1 }], 1);
  eq(calls.at(-1),
    ['plan_delete', { items: [{ id: 1 }], pairDelete: true }]);
  await v.submitPassword('pw');
  eq(calls.at(-1), ['submit_password', { pw: 'pw' }]);
  const pages = await v.getPages('a.zip', [{ index: 0 }]);
  assert.deepStrictEqual(calls.at(-1)[1].nestedEntry, null);
  eq(pages, [
    { index: 0, url: 'asset://C:\\a.jpg', notice: null },
    { index: 1, url: null, notice: 'x' }]);
  await v.getPageThumb({ index: 3, extra: 'drop-me' });
  eq(calls.at(-1), ['get_page_thumb', {
    archivePath: null, nestedEntry: null, index: 3,
    entry: null, size: null, filePath: null }]);
  eq(await v.getCover({ id: 1 }, 2),
    { url: 'asset://C:\\c.jpg', quality: 'preview' });
  const book = await v.openBook({ id: 1 });
  assert.strictEqual(book.pages[0].url, 'asset://C:\\p.jpg');
  assert.strictEqual(book.pages[1].url, 'keep');
  await v.logEvent('stage kind=other'); // rejection swallowed
  let got = null;
  v.onScanDone((payload) => { got = payload; });
  listeners['scan-done']({ payload: { total: 5 } });
  eq(got, { total: 5 });
  console.log('frontend.test.js: bridge runtime checks passed');
})().catch((err) => { console.error(err); process.exit(1); });
