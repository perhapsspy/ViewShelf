'use strict';
const assert = require('node:assert');
const core = require('../src/core.js');
const {
  naturalCompare, parseNameTags, titleSortCompare, authorSortCompare,
} = core;

const lt = (a, b) => assert.ok(naturalCompare(a, b) < 0, `${a} < ${b}`);
const gt = (a, b) => assert.ok(naturalCompare(a, b) > 0, `${a} > ${b}`);

// Numbers, leading zeros, mixed text
lt('2화', '10화');
lt('page2', 'page10');
lt('001', '01'); lt('01', '1'); lt('009', '010'); lt('page007', 'page7');
lt('제 2 화', '제10화'); lt('제2화', '제 10 화');
lt('vol_2', 'vol-10');
lt('1권 2화', '1권 10화'); lt('2권 1화', '10권 1화');
lt('２화', '１０화'); // fullwidth digits
lt('가나다', 'abc'); gt('abc', '가나다'); // Hangul before Latin
lt('Apple2', 'apple10');
lt('2화', '가화');
assert.deepStrictEqual(
  ['제10화', '제2화', '제1화', '제 20 화', '제3화'].sort(naturalCompare),
  ['제1화', '제2화', '제3화', '제10화', '제 20 화'],
);

// Prefix tags
assert.deepStrictEqual(parseNameTags('[작가] 제목 01'), { tags: ['작가'], title: '제목 01' });
assert.deepStrictEqual(parseNameTags('(작가명) 제목'), { tags: ['작가명'], title: '제목' });
assert.deepStrictEqual(
  parseNameTags('[작가][장르] 제목 2'),
  { tags: ['작가', '장르'], title: '제목 2' },
);
assert.deepStrictEqual(parseNameTags('【작가】제목'), { tags: ['작가'], title: '제목' });
// Balanced brackets inside a tag, with or without a space before them.
assert.deepStrictEqual(
  parseNameTags('[xxx(yyx)] xxxx'),
  { tags: ['xxx(yyx)'], title: 'xxxx' },
);
assert.deepStrictEqual(
  parseNameTags('[xxx (yyy)] xxxx'),
  { tags: ['xxx (yyy)'], title: 'xxxx' },
);
assert.deepStrictEqual(
  parseNameTags('(xxx[yyy]) 제목'),
  { tags: ['xxx[yyy]'], title: '제목' },
);
assert.deepStrictEqual(
  parseNameTags('[xxx (yyy)][장르] 제목'),
  { tags: ['xxx (yyy)', '장르'], title: '제목' },
);
// Unbalanced/mismatched inner brackets, or no title after: not a tag.
assert.deepStrictEqual(
  parseNameTags('[xxx(yyy] 제목'),
  { tags: [], title: '[xxx(yyy] 제목' },
);
assert.deepStrictEqual(
  parseNameTags('[xxx (yyy)]'),
  { tags: [], title: '[xxx (yyy)]' },
);
assert.deepStrictEqual(parseNameTags('[작가]'), { tags: [], title: '[작가]' });
assert.deepStrictEqual(parseNameTags('제목 [부제]'), { tags: [], title: '제목 [부제]' });

// Tag-aware sorting
const item = (name) => ({ name });
assert.ok(titleSortCompare(item('[작가] 제목 2'), item('제목 10')) < 0);
assert.ok(titleSortCompare(item('[나작가] 가'), item('[가작가] 나')) < 0);
assert.ok(authorSortCompare(item('[나작가] 가'), item('[가작가] 나')) > 0);
assert.ok(authorSortCompare(item('[작가] 제목 2'), item('[작가] 제목 10')) < 0);
assert.deepStrictEqual(
  ['[작가] 제목 10', '제목 2', '[다른작가] 제목 1'].map(item)
    .sort(titleSortCompare).map((i) => i.name),
  ['[다른작가] 제목 1', '제목 2', '[작가] 제목 10'],
);

console.log('core.test.js: all passed');

// Sort options: filename (raw) vs title (tag-stripped) vs author; tag toggle off
const { fileNameSortCompare, itemDisplayName } = require('../src/core.js');
const named = (fileName) => ({ name: fileName.replace(/\.[^.]+$/, ''), fileName });
const files = ['[나작가] 가 10.zip', '[가작가] 나 2.zip', '다 1.zip'].map(named);
assert.deepStrictEqual(
  [...files].sort(fileNameSortCompare).map((i) => i.fileName),
  ['다 1.zip', '[가작가] 나 2.zip', '[나작가] 가 10.zip'],
);
assert.deepStrictEqual(
  [...files].sort((a, b) => titleSortCompare(a, b, true)).map((i) => i.fileName),
  ['[나작가] 가 10.zip', '[가작가] 나 2.zip', '다 1.zip'],
);
assert.deepStrictEqual(
  [...files].sort((a, b) => authorSortCompare(a, b, true)).map((i) => i.fileName),
  ['다 1.zip', '[가작가] 나 2.zip', '[나작가] 가 10.zip'],
);
// Tag parsing off: display + all sorts fall back to raw filename
assert.strictEqual(itemDisplayName(named('[작가] 제목.zip'), false), '[작가] 제목.zip');
assert.strictEqual(itemDisplayName(named('[작가] 제목.zip'), true), '제목');
assert.deepStrictEqual(
  [...files].sort((a, b) => authorSortCompare(a, b, false)).map((i) => i.fileName),
  [...files].sort(fileNameSortCompare).map((i) => i.fileName),
);
console.log('sort/tag option tests passed');

// --- v1.5.0: basis/order, index groups, meta formatting ---
assert.deepStrictEqual(core.basisOrderFromLegacySort('filenameDesc'),
  { basis: 'filename', order: 'desc' });
assert.deepStrictEqual(core.basisOrderFromLegacySort('author'),
  { basis: 'author', order: 'asc' });
assert.deepStrictEqual(core.basisOrderFromLegacySort('mtimeDesc'),
  { basis: 'title', order: 'mtimeDesc' });
assert.deepStrictEqual(core.basisOrderFromLegacySort('bogus'),
  { basis: 'title', order: 'asc' });
assert.strictEqual(core.normalizeBasis('bogus'), 'title');
assert.strictEqual(core.normalizeOrder('bogus'), 'asc');

const basisItems = [
  { name: '[나작가] 가나다 1', fileName: '[나작가] 가나다 1.zip', mtime: 300 },
  { name: '[가작가] 하하 1', fileName: '[가작가] 하하 1.zip', mtime: 100 },
  { name: 'Apple 1', fileName: 'Apple 1.zip', mtime: 200 },
  { name: '123 시작', fileName: '123 시작.zip', mtime: 400 },
];
const names = (arr) => arr.map((i) => i.name);
assert.deepStrictEqual(
  names([...basisItems].sort((a, b) => core.libraryCompare(a, b, 'title', 'asc'))),
  ['123 시작', '가나다 1', '하하 1', 'Apple 1'].map(
    (t) => basisItems.find((i) => i.name.includes(t)).name));
assert.deepStrictEqual(
  names([...basisItems].sort((a, b) => core.libraryCompare(a, b, 'author', 'asc'))),
  ['123 시작', 'Apple 1', '[가작가] 하하 1', '[나작가] 가나다 1']);
assert.deepStrictEqual(
  names([...basisItems].sort((a, b) => core.libraryCompare(a, b, 'title', 'desc'))),
  ['Apple 1', '[가작가] 하하 1', '[나작가] 가나다 1', '123 시작']);
assert.deepStrictEqual(
  names([...basisItems].sort((a, b) => core.libraryCompare(a, b, 'title', 'mtimeDesc'))),
  ['123 시작', '[나작가] 가나다 1', 'Apple 1', '[가작가] 하하 1']);

// Search scope follows basis.
assert.ok(core.searchHaystack(basisItems[0], 'author').includes('나작가'));
assert.ok(core.searchHaystack(basisItems[0], 'filename').includes('[나작가]'));
assert.ok(core.searchHaystack(basisItems[0], 'title').includes('가나다'));
assert.strictEqual(core.searchPlaceholder('filename'), '파일명 검색 (Ctrl+F)');
assert.strictEqual(core.searchPlaceholder('author'), '분류·제목 검색 (Ctrl+F)');
assert.strictEqual(core.searchPlaceholder('title', false), '파일명 검색 (Ctrl+F)');

// Index groups: initials, double-consonant folding, Latin, digits.
assert.strictEqual(core.indexGroupForKey('가나다'), 'ㄱ');
assert.strictEqual(core.indexGroupForKey('까치'), 'ㄱ');
assert.strictEqual(core.indexGroupForKey('힣'), 'ㅎ');
assert.strictEqual(core.indexGroupForKey('쌀'), 'ㅅ');
assert.strictEqual(core.indexGroupForKey('apple'), 'A');
assert.strictEqual(core.indexGroupForKey('Zebra'), 'Z');
assert.strictEqual(core.indexGroupForKey('123'), '#');
assert.strictEqual(core.indexGroupForKey(''), '#');
assert.strictEqual(core.indexGroupForKey('  나'), 'ㄴ');
const sortedByTitle = [...basisItems].sort(
  (a, b) => core.libraryCompare(a, b, 'title', 'asc'));
const sections = core.buildIndexSections(sortedByTitle, 'title');
assert.strictEqual(sections.get('#'), 0);
assert.strictEqual(sections.get('ㄱ'), 1);
assert.strictEqual(sections.get('ㅎ'), 2);
assert.strictEqual(sections.get('A'), 3);
assert.ok(!sections.has('ㄴ'));
// Author basis: untagged front block is '#', author sections follow.
const sortedByAuthor = [...basisItems].sort(
  (a, b) => core.libraryCompare(a, b, 'author', 'asc'));
const authorSections = core.buildIndexSections(sortedByAuthor, 'author');
assert.strictEqual(authorSections.get('#'), 0);
assert.strictEqual(authorSections.get('ㄱ'), 2);
assert.strictEqual(authorSections.get('ㄴ'), 3);
assert.deepStrictEqual(core.indexGroupOrder('desc')[0], 'Z');
assert.deepStrictEqual(core.indexGroupOrder('asc')[0], '#');

// Meta formatting.
assert.strictEqual(core.formatBytes(512), '512B');
assert.strictEqual(core.formatBytes(1536), '1.5KB');
assert.strictEqual(core.formatBytes(123 * 1024 * 1024), '123MB');
assert.strictEqual(core.formatBytes(-1), '');
assert.strictEqual(core.formatMtime(0), '');
assert.ok(/^\d{4}-\d{2}-\d{2}$/.test(core.formatMtime(Date.now())));
assert.strictEqual(
  core.itemMetaLabel({ kind: 'archive', ext: '.zip', size: 2 * 1024 * 1024, mtime: 0 }),
  'ZIP · 2.0MB');
assert.strictEqual(
  core.itemMetaLabel({ kind: 'archive', ext: '.cbz', size: null, mtime: 0 }, 42),
  'CBZ · 42페이지');
assert.strictEqual(
  core.itemMetaLabel({ kind: 'archive-chapter', pageCount: 12, mtime: 0 }),
  '챕터 · 12페이지');
assert.strictEqual(core.itemMetaLabel({ kind: 'container', mtime: 0 }), '폴더');
console.log('core.test.js: v1.5.0 basis/index/meta tests passed');

// --- v2.0.0 ViewShelf: locale labels, direction, boundary, delete ---
assert.strictEqual(core.searchPlaceholder('filename', true, 'en'),
  'Search filenames (Ctrl+F)');
assert.strictEqual(core.searchPlaceholder('author', true, 'en'),
  'Search categories and titles (Ctrl+F)');
assert.strictEqual(core.searchPlaceholder('title', true, 'en'),
  'Search titles and categories (Ctrl+F)');
assert.strictEqual(core.searchPlaceholder('title', true, 'ko'),
  '제목·분류 검색 (Ctrl+F)');
assert.strictEqual(
  core.itemMetaLabel({ kind: 'container', mtime: 0 }, null, 'en'), 'Folder');
assert.strictEqual(
  core.itemMetaLabel({ kind: 'archive', ext: '.cbz', size: null, mtime: 0 }, 1, 'en'),
  'CBZ · 1 page');
assert.strictEqual(
  core.itemMetaLabel({ kind: 'archive-chapter', pageCount: 12, mtime: 0 }, null, 'en'),
  'Chapter · 12 pages');
assert.ok(/^[A-Z][a-z]{2} \d{1,2}, \d{4}$/.test(core.formatMtime(Date.now(), 'en')),
  'en mtime format');
assert.strictEqual(core.formatBytes(1536, 'en'), '1.5KB');
const metaEn = core.metadataLabel(
  { series: 'S', title: 'T', writer: 'W', volume: '2', number: '3' }, 'en');
assert.strictEqual(metaEn.heading, 'S T Vol. 2 #3');
assert.ok(metaEn.detail.includes('Author: W'));
const metaKo = core.metadataLabel({ title: 'T', volume: '2' });
assert.strictEqual(metaKo.heading, 'T 2권');

// Index rail groups per locale.
assert.strictEqual(core.indexGroupsForLocale('ko').length, 41);
assert.deepStrictEqual(core.indexGroupsForLocale('en').slice(0, 3), ['#', 'A', 'B']);
assert.strictEqual(core.indexGroupsForLocale('en').length, 27);
assert.ok(!core.indexGroupsForLocale('en').includes('ㄱ'));
assert.strictEqual(core.indexGroupOrder('desc', 'en')[0], 'Z');
assert.strictEqual(core.indexGroupOrder('asc', 'en')[0], '#');

// Page-turn direction: single page ignores direction, spread applies it.
for (const direction of ['ltr', 'rtl']) {
  assert.strictEqual(core.turnDeltaForSide(1, { spread: false, direction }), 1);
  assert.strictEqual(core.turnDeltaForSide(-1, { spread: false, direction }), -1);
}
assert.strictEqual(core.turnDeltaForSide(1, { spread: true, direction: 'ltr' }), 1);
assert.strictEqual(core.turnDeltaForSide(-1, { spread: true, direction: 'ltr' }), -1);
assert.strictEqual(core.turnDeltaForSide(1, { spread: true, direction: 'rtl' }), -1);
assert.strictEqual(core.turnDeltaForSide(-1, { spread: true, direction: 'rtl' }), 1);

// Boundary arming.
const armOpts = { autoNext: true, hasTarget: true, now: 1000, timeoutMs: 3000 };
let b = core.boundaryAction(null, 1, armOpts);
assert.deepStrictEqual([b.action, b.armedDelta, b.toast], ['arm', 1, 'arm-next']);
b = core.boundaryAction(b, 1, { ...armOpts, now: 2000 });
assert.strictEqual(b.action, 'move');
b = core.boundaryAction({ armedDelta: 1, armedAt: 1000 }, 1,
  { ...armOpts, now: 5000 }); // expired arm re-arms
assert.strictEqual(b.action, 'arm');
b = core.boundaryAction({ armedDelta: 1, armedAt: 1000 }, -1,
  { ...armOpts, now: 1500 }); // opposite direction re-arms for prev
assert.deepStrictEqual([b.action, b.armedDelta, b.toast], ['arm', -1, 'arm-prev']);
b = core.boundaryAction(null, -1, armOpts);
assert.deepStrictEqual([b.action, b.toast], ['arm', 'arm-prev']);
b = core.boundaryAction(null, 1, { autoNext: false, hasTarget: true, now: 0 });
assert.deepStrictEqual([b.action, b.toast], ['stay', 'last']);
b = core.boundaryAction(null, -1, { autoNext: false, hasTarget: true, now: 0 });
assert.deepStrictEqual([b.action, b.toast], ['stay', 'first']);
b = core.boundaryAction(null, 1, { autoNext: true, hasTarget: false, now: 0 });
assert.deepStrictEqual([b.action, b.toast], ['stay', 'no-next']);
b = core.boundaryAction(null, -1, { autoNext: true, hasTarget: false, now: 0 });
assert.deepStrictEqual([b.action, b.toast], ['stay', 'no-prev']);

// Multi-select range in displayed order.
const rangeItems = ['a', 'b', 'c', 'd', 'e'].map((id) => ({ id }));
assert.deepStrictEqual(core.selectionRangeIds(rangeItems, 'b', 'd'), ['b', 'c', 'd']);
assert.deepStrictEqual(core.selectionRangeIds(rangeItems, 'd', 'b'), ['b', 'c', 'd']);
assert.deepStrictEqual(core.selectionRangeIds(rangeItems, 'gone', 'c'), ['c']);
assert.deepStrictEqual(core.selectionRangeIds(rangeItems, 'b', 'gone'), []);

// Delete model: kinds, single/multi, plan details, danger.
assert.ok(core.isDeletableKind('archive') && core.isDeletableKind('folder')
  && core.isDeletableKind('container'));
assert.ok(core.isDeletableKind('archive-chapter'));
assert.ok(!core.isRenamableKind('archive-chapter'));
/* Nested-archive deletes the outer file; rename must not. */
assert.ok(core.isDeletableKind('nested-archive'));
assert.ok(!core.isRenamableKind('nested-archive')
  && core.isRenamableKind('archive'));
const nestedDel = core.deleteConfirmModel({
  items: [{ name: '안쪽', fileName: '안쪽.zip', kind: 'nested-archive',
    path: 'C:\\책\\이미지콜렉션.zip', size: 2048 }],
  plan: { ok: true, count: 1, totalBytes: 2048, deletableCount: 1 },
  permanent: false, locale: 'ko',
});
assert.strictEqual(nestedDel.lines[0].params.name, '이미지콜렉션.zip');
assert.ok(nestedDel.lines.some((l) => l.key === 'delete.line.nestedOuter'));
const single = core.deleteConfirmModel({
  items: [{ name: '책 1', fileName: '책 1.zip', kind: 'archive', size: 2048 }],
  plan: { ok: true, count: 1, totalBytes: 2048, splitExtraCount: 2 },
  permanent: false, locale: 'ko',
});
assert.strictEqual(single.titleKey, 'delete.title.recycle');
assert.strictEqual(single.confirmKey, 'delete.confirm.recycle');
assert.strictEqual(single.danger, false);
assert.deepStrictEqual(single.lines.map((l) => l.key),
  ['delete.line.single', 'delete.line.split', 'delete.line.recycleNote']);
assert.strictEqual(single.lines[0].params.name, '책 1.zip');
assert.strictEqual(single.lines[1].params.count, 2);
const multi = core.deleteConfirmModel({
  items: [{ name: 'a', kind: 'archive' }, { name: 'b', kind: 'container' }],
  plan: {
    ok: true, count: 2, totalBytes: 1048576, folderCount: 1,
    folderFileCount: 30, folderBytes: 524288, skippedCount: 1,
    folderCapped: true,
  },
  permanent: true, locale: 'en',
});
assert.strictEqual(multi.titleKey, 'delete.title.permanent');
assert.strictEqual(multi.danger, true);
assert.deepStrictEqual(multi.lines.map((l) => l.key), [
  'delete.line.count', 'delete.line.folders', 'delete.line.folderCapped',
  'delete.line.skipped', 'delete.line.permanentWarning',
]);
assert.strictEqual(multi.lines[1].params.folderFileCount, 30);
// Recycle-bin prediction: all bin-less (NAS) reads as permanent
// in the FIRST popup; mixed shows both counts; one approval.
const nasOnly = core.deleteConfirmModel({
  items: [{ name: 'nas책', fileName: 'nas책.zip', kind: 'archive', size: 1024 }],
  plan: { ok: true, count: 1, totalBytes: 1024, deletableCount: 1,
    recycleUnavailableCount: 1, recycleUnavailableIds: ['x'] },
  permanent: false, locale: 'ko',
});
assert.strictEqual(nasOnly.titleKey, 'delete.title.permanent');
assert.strictEqual(nasOnly.confirmKey, 'delete.confirm.permanent');
assert.strictEqual(nasOnly.danger, true);
assert.deepStrictEqual(nasOnly.lines.map((l) => l.key),
  ['delete.line.single', 'delete.line.recycleUnavailableNote',
   'delete.line.permanentWarning']);
assert.strictEqual(nasOnly.permanentCount, 1);
assert.strictEqual(nasOnly.recyclableCount, 0);
const mixed = core.deleteConfirmModel({
  items: [{ name: 'a', kind: 'archive' }, { name: 'b', kind: 'archive' },
    { name: 'c', kind: 'archive' }],
  plan: { ok: true, count: 3, totalBytes: 3072, deletableCount: 3,
    recycleUnavailableCount: 1, recycleUnavailableIds: ['c'] },
  permanent: false, locale: 'ko',
});
assert.strictEqual(mixed.titleKey, 'delete.title.mixed');
assert.strictEqual(mixed.confirmKey, 'delete.confirm.mixed');
assert.strictEqual(mixed.danger, true);
assert.deepStrictEqual(mixed.lines.map((l) => l.key),
  ['delete.line.count', 'delete.line.mixed', 'delete.line.permanentWarning']);
assert.deepStrictEqual(mixed.lines[1].params,
  { recycleCount: 2, permanentCount: 1 });
// v2.1.0 paste fill + selection size + inline rename preview.
assert.deepStrictEqual(core.pasteNames('가\r\n나\n다\n\n'),
  ['가', '나', '다']);
assert.deepStrictEqual(core.pasteNames('  앞뒤 공백  \n\n중간빈줄'),
  ['앞뒤 공백', '', '중간빈줄']);
assert.deepStrictEqual(core.pasteNames(''), []);
assert.deepStrictEqual(
  core.selectionSize([{ size: 100 }, { size: null }, { size: 50 }]),
  { bytes: 150, unknown: 1 });
{
  const items = [
    { id: 'a', kind: 'archive', fileName: '책1.zip' },
    { id: 'b', kind: 'archive', fileName: '책2.zip' },
    { id: 'c', kind: 'archive', fileName: '책3.zip' },
    { id: 'd', kind: 'archive', fileName: '책4.zip' },
  ];
  const rows = core.renamePreview(items, {
    namesById: {
      a: '새이름.zip', b: '새이름.zip',
      c: '기존.zip', d: '금지/문자.zip',
    },
  }, [...items.map((i) => ({ id: i.id, name: i.fileName })),
    { id: 'z', name: '기존.zip' }]);
  assert.deepStrictEqual(rows.map((r) => r.status),
    ['duplicate', 'duplicate', 'conflict', 'invalid'],
    'inline rows mark duplicate/conflict/invalid');
  const okRows = core.renamePreview(items.slice(0, 2), {
    namesById: { a: '하나.zip', b: '둘.zip' },
  }, items.map((i) => ({ id: i.id, name: i.fileName })));
  assert.deepStrictEqual(okRows.map((r) => r.status), ['ok', 'ok']);
}
const noPlan = core.deleteConfirmModel({
  items: [{ name: 'x', kind: 'archive', size: 1024 }],
  plan: null, permanent: false, locale: 'en',
});
assert.strictEqual(noPlan.totalBytes, 1024);
/* Volume navigation order must match library display order for
   every basis/order, whatever order siblings arrived in. */
const volItems = [
  { id: 'c', kind: 'archive', name: '[김작가] 다람쥐 2권', fileName: '[김작가] 다람쥐 2권.zip', mtime: 300 },
  { id: 'a', kind: 'archive', name: '[박작가] 가나다 10권', fileName: '[박작가] 가나다 10권.zip', mtime: 100 },
  { id: 'b', kind: 'archive', name: '[김작가] 가나다 2권', fileName: '[김작가] 가나다 2권.zip', mtime: 200 },
  { id: 'dir', kind: 'container', name: '폴더', fileName: '폴더', mtime: 400 },
];
for (const basis of ['filename', 'title', 'author']) {
  for (const order of ['asc', 'desc', 'mtimeDesc', 'mtimeAsc']) {
    const displayed = volItems.filter((i) => i.kind !== 'container')
      .sort((x, y) => core.libraryCompare(x, y, basis, order, true))
      .map((i) => i.id);
    // Siblings arrive shuffled (backend filename order simulation).
    const shuffled = [volItems[2], volItems[3], volItems[0], volItems[1]];
    const { siblings, index } = core.orderSiblings(shuffled, 'b', basis, order, true);
    assert.deepStrictEqual(siblings.map((i) => i.id), displayed,
      `volume order matches list: ${basis}/${order}`);
    assert.strictEqual(siblings[index].id, 'b', `index recomputed: ${basis}/${order}`);
  }
}
// Author basis groups by tag; title basis ignores it — the orders differ.
assert.deepStrictEqual(
  core.orderSiblings(volItems, 'a', 'author', 'asc', true).siblings.map((i) => i.id),
  ['b', 'c', 'a']);
assert.deepStrictEqual(
  core.orderSiblings(volItems, 'a', 'title', 'asc', true).siblings.map((i) => i.id),
  ['b', 'a', 'c']);
/* Staged Escape priority. */
const esc = core.escapeAction;
assert.strictEqual(esc({ view: 'reader' }), 'back-to-list');
assert.strictEqual(esc({ view: 'reader', thumbDrawerOpen: true }), 'close-thumbs');
assert.strictEqual(esc({ view: 'library', hasParent: true }), 'up-folder');
assert.strictEqual(esc({ view: 'library', virtualArchive: true, hasParent: true }), 'up-chapter');
assert.strictEqual(esc({ view: 'library' }), 'none'); // top level: no exit
assert.strictEqual(esc({ view: 'library', searchValue: '제목', hasParent: true }), 'clear-search');
assert.strictEqual(esc({ view: 'library', searchValue: '', hasParent: true }), 'up-folder');
assert.strictEqual(esc({ view: 'library', multiSelection: true, hasParent: true }), 'clear-selection');
assert.strictEqual(esc({ view: 'library', searchValue: 'x', multiSelection: true, hasParent: true }), 'clear-search');
// Popups/settings beat every navigation stage.
assert.strictEqual(esc({ view: 'reader', settingsOpen: true }), 'close-settings');
assert.strictEqual(esc({ view: 'library', helpOpen: true, hasParent: true }), 'close-help');
assert.strictEqual(esc({ view: 'library', deletePromptOpen: true, settingsOpen: true }), 'close-delete');
assert.strictEqual(esc({ view: 'reader', passwordPromptOpen: true, settingsOpen: true }), 'close-password');
assert.strictEqual(esc({ view: 'library', contextMenuOpen: true, searchValue: 'x' }), 'close-context-menu');
assert.strictEqual(esc({ view: 'reader', loadingOpen: true }), 'cancel-loading');
// Fullscreen exit beats staged navigation, modals still close first.
assert.strictEqual(esc({ view: 'reader', isFullscreen: true }), 'exit-fullscreen');
assert.strictEqual(esc({ view: 'library', isFullscreen: true, hasParent: true,
  searchValue: 'x', multiSelection: true }), 'exit-fullscreen');
assert.strictEqual(esc({ view: 'reader', isFullscreen: true,
  settingsOpen: true }), 'close-settings');
assert.strictEqual(esc({ view: 'reader', isFullscreen: true,
  deletePromptOpen: true }), 'close-delete');
/* Rename model: pattern, tag unify, preview conflicts. */
assert.deepStrictEqual(core.splitFileName('[작가] 책.part1.rar', 'archive'),
  { stem: '[작가] 책', ext: '.part1.rar' });
assert.deepStrictEqual(core.splitFileName('책.tar.gz', 'archive'),
  { stem: '책', ext: '.tar.gz' });
assert.deepStrictEqual(core.splitFileName('폴더.이름', 'container'),
  { stem: '폴더.이름', ext: '' });
assert.strictEqual(core.validateFileName('정상 이름.zip'), null);
assert.strictEqual(core.validateFileName('나쁜/이름.zip'), 'forbidden');
assert.strictEqual(core.validateFileName('CON.zip'), 'reserved');
assert.strictEqual(core.unifyTagFormat('(김작가) 제목', 'bracket'), '[김작가] 제목');
assert.strictEqual(core.unifyTagFormat('[김작가][장르] 제목', 'paren'), '(김작가) (장르) 제목');
assert.strictEqual(core.unifyTagFormat('【김작가】 제목', 'none'), '제목');
assert.strictEqual(core.unifyTagFormat('태그없음', 'bracket'), '태그없음');
assert.strictEqual(
  core.applyRenamePattern('(김작가) 옛제목 1권.zip', 'archive',
    { tagFormat: 'bracket', find: '옛제목', replace: '새제목' }),
  '[김작가] 새제목 1권.zip');
assert.strictEqual(
  core.applyRenamePattern('책.zip', 'archive',
    { prefix: '[작가] ', numbering: true, numberStart: 3, numberPad: 3 }, 1),
  '[작가] 책 004.zip');
assert.strictEqual(
  core.applyRenamePattern('책.zip', 'archive',
    { numbering: true, numberStart: 1, numberPad: 2, numberPosition: 'prefix' }, 0),
  '01 책.zip');
// Extension protected by default; includeExt edits it.
assert.strictEqual(
  core.applyRenamePattern('책.zip', 'archive', { find: 'zip', replace: 'cbz' }),
  '책.zip');
assert.strictEqual(
  core.applyRenamePattern('책.zip', 'archive',
    { find: 'zip', replace: 'cbz', includeExt: true }),
  '책.cbz');
const renameItems = [
  { id: '1', kind: 'archive', fileName: '가.zip', name: '가' },
  { id: '2', kind: 'archive', fileName: '나.zip', name: '나' },
  { id: '3', kind: 'archive', fileName: '다.zip', name: '다' },
];
const existing = [...renameItems, { id: '9', name: '라.zip' }];
// 가->라 conflicts with existing non-batch item; 나/다 -> 마 duplicates.
let rows = core.renamePreview(renameItems,
  { find: '가', replace: '라' }, existing);
assert.strictEqual(rows[0].status, 'conflict');
rows = core.renamePreview(renameItems.slice(1),
  { find: '나', replace: '마' }, existing);
assert.strictEqual(rows[0].status, 'ok');
rows = core.renamePreview(renameItems,
  { prefix: '', find: 'zip', replace: 'zip', includeExt: true }, existing);
assert.ok(rows.every((r) => r.status === 'unchanged'));
// Targeting a batch item that stays put conflicts; a true swap
// (both move) is exercised in the backend rename tests.
rows = core.renamePreview(renameItems.slice(0, 2),
  { find: '가', replace: '나' }, existing);
assert.strictEqual(rows[0].status, 'conflict');
assert.strictEqual(rows[1].status, 'unchanged');
// Invalid + unsupported rows excluded.
rows = core.renamePreview(
  [{ id: 'x', kind: 'archive', fileName: '가.zip', name: '가' }],
  { singleName: '나쁜/이름.zip' }, existing);
assert.strictEqual(rows[0].status, 'invalid');
rows = core.renamePreview(
  [{ id: 'y', kind: 'archive-chapter', fileName: '1화', name: '1화' }],
  { prefix: 'x' }, []);
assert.strictEqual(rows[0].status, 'invalid');
console.log('core.test.js: v2.0.0 ViewShelf tests passed');


// Per-book overrides: book row wins, absent field = global default,
// group reset returns only that group to defaults.
{
  const {
    resolveBookSettings, bookOverrideGroupsActive, withoutBookOverrideGroup,
  } = core;
  const global = {
    coverAlone: true, spreadOffset: false, trimMargins: false,
    trimStrength: 24, brightness: 100, contrast: 100, gamma: 100,
    grayscale: false, invert: false, webtoonWidth: 900,
  };
  const overrides = { coverAlone: false, trimMargins: true, brightness: 130, mode: 'webtoon' };
  const eff = resolveBookSettings(global, overrides);
  assert.strictEqual(eff.coverAlone, false, 'override wins');
  assert.strictEqual(eff.trimMargins, true, 'override wins');
  assert.strictEqual(eff.brightness, 130, 'override wins');
  assert.strictEqual(eff.spreadOffset, false, 'absent field keeps global');
  assert.strictEqual(eff.gamma, 100, 'absent field keeps global');
  assert.strictEqual(eff.webtoonWidth, 900, 'global-only field untouched');
  assert.strictEqual(global.coverAlone, true, 'global object not mutated');
  const active = bookOverrideGroupsActive(overrides);
  assert.deepStrictEqual(active, {
    mode: true, encoding: false, cover: true, trim: true, adjust: true, text: false,
  });
  const afterReset = withoutBookOverrideGroup(overrides, 'cover');
  assert.strictEqual(afterReset.coverAlone, undefined, 'group reset drops fields');
  assert.strictEqual(afterReset.trimMargins, true, 'other groups stay');
  assert.strictEqual(
    resolveBookSettings(global, afterReset).coverAlone, true,
    'reset group returns to global default');
  assert.deepStrictEqual(
    bookOverrideGroupsActive({}), {
      mode: false, encoding: false, cover: false, trim: false, adjust: false, text: false,
    }, 'no overrides = no dots');
  console.log('core.test.js: book override checks passed');
}

// v2.5.0 wheel page accumulation.
{
  const { wheelPageSteps } = core;
  assert.deepStrictEqual(wheelPageSteps(0, 120), { steps: 1, rest: 0 }, 'one notch one page');
  assert.deepStrictEqual(wheelPageSteps(0, 600), { steps: 5, rest: 0 }, 'fast spin many pages');
  assert.deepStrictEqual(wheelPageSteps(0, 5000), { steps: 5, rest: 4400 }, 'per-event cap');
  assert.deepStrictEqual(wheelPageSteps(60, 60), { steps: 1, rest: 0 }, 'touchpad trickle accumulates');
  assert.deepStrictEqual(wheelPageSteps(0, 30), { steps: 0, rest: 30 }, 'small delta waits');
  assert.deepStrictEqual(wheelPageSteps(90, -120), { steps: -1, rest: 0 }, 'direction change drops leftover');
  assert.deepStrictEqual(wheelPageSteps(0, -360), { steps: -3, rest: 0 }, 'reverse spin');
  console.log('core.test.js: wheel page steps passed');
}

// v2.7.0 duplicate detection: size + normalized stem.
{
  const items = [
    { id: 'a', fileName: '책 1.zip', size: 100 },
    { id: 'b', fileName: '책 1 (1).zip', size: 100 },
    { id: 'c', fileName: '책 1 - 복사본.zip', size: 100 },
    { id: 'd', fileName: '책 2.zip', size: 100 },
    { id: 'e', fileName: '책 1.zip', size: 200 },
    { id: 'f', fileName: '폴더', size: null },
  ];
  const groups = core.duplicateGroups(items);
  assert.strictEqual(groups.size, 3);
  assert.strictEqual(groups.get('a').count, 3);
  assert.strictEqual(groups.get('a').keepId, 'a');
  assert.strictEqual(groups.get('b').keepId, 'a');
  assert.ok(!groups.has('d') && !groups.has('e') && !groups.has('f'));
  // Chapters excluded: slice size is not a file size.
  const chapters = core.duplicateGroups([
    { id: 'ch1', fileName: '책 1.zip', size: 100, kind: 'archive-chapter' },
    { id: 'ch2', fileName: '책 1 (1).zip', size: 100, kind: 'archive-chapter' },
    { id: 'ar1', fileName: '책 1.zip', size: 100, kind: 'archive' },
  ]);
  assert.strictEqual(chapters.size, 0, 'chapters never group');
  // keepId follows the order given (display order from the caller).
  const reversed = core.duplicateGroups([...items].reverse());
  assert.strictEqual(reversed.get('a').keepId, 'c',
    'keepId is first in caller order');
  console.log('core.test.js: duplicate groups passed');
}

// v2.7.0: Esc at a drive/UNC root goes to the start screen; text
// books are deletable/renamable like archives.
{
  assert.strictEqual(core.escapeAction({ view: 'library', atRoot: true }), 'up-start');
  assert.strictEqual(core.escapeAction({ view: 'library' }), 'none');
  assert.strictEqual(core.escapeAction({ view: 'library', atRoot: true, searchValue: 'x' }), 'clear-search');
  assert.ok(core.isDeletableKind('text'));
  console.log('core.test.js: escape root + text kind passed');
}

// v2.7.6 adaptive background theme + transparency.
{
  const { themeForBackground, parseHexColor, contrastRatio } = core;
  const dark = themeForBackground('#111111', 45, 0);
  assert.strictEqual(dark.light, false);
  assert.strictEqual(dark.vars['--text'], '#f0f0f0');
  assert.strictEqual(dark.vars['--glass'], 'rgba(34, 38, 50, 0.720)'); // v2.8.5 alpha floor
  assert.strictEqual(dark.vars['--bg-alpha'], '1.000');
  const light = themeForBackground('#f5f5f0', 45, 0);
  assert.strictEqual(light.light, true);
  assert.strictEqual(light.vars['--text'], '#17191f');
  // Primary and dim text keep >= 4.5:1 on any picked background,
  // including mid-tones where the room is smallest.
  for (const bg of ['#111111', '#f5f5f0', '#777777', '#8a6d3b', '#2e5e4e', '#c0c8d8']) {
    const theme = themeForBackground(bg, 45, 0);
    const bgRgb = parseHexColor(bg);
    assert.ok(contrastRatio(bgRgb, parseHexColor(theme.vars['--text'])) >= 4.5,
      `text contrast on ${bg}`);
    assert.ok(contrastRatio(bgRgb, parseHexColor(theme.vars['--dim'])) >= 4.5,
      `dim contrast on ${bg}: ${theme.vars['--dim']}`);
  }
  // Transparency sliders clamp; glass strong stays more opaque.
  const ghost = themeForBackground('#111111', 80, 80);
  assert.strictEqual(ghost.vars['--glass'], 'rgba(34, 38, 50, 0.720)'); // floor beats slider
  assert.strictEqual(ghost.vars['--bg-alpha'], '0.200');
  const solid = themeForBackground('#111111', 0, 0);
  assert.strictEqual(solid.vars['--glass'], 'rgba(34, 38, 50, 1.000)');
  const clamped = themeForBackground('not-a-color', 999, -5);
  assert.strictEqual(clamped.vars['--bg-rgb'], '17, 17, 17');
  assert.strictEqual(clamped.vars['--glass'], 'rgba(34, 38, 50, 0.720)');
  assert.strictEqual(clamped.vars['--bg-alpha'], '1.000');
  // v2.8.4: primary button + star colors keep contrast on
  // light and dark glass alike.
  for (const theme of [dark, light]) {
    assert.ok(contrastRatio(parseHexColor('#ffffff'),
      parseHexColor(theme.vars['--accent-strong'])) >= 4.5,
      'white on accent-strong >= 4.5');
    assert.ok(theme.vars['--star-off'] && theme.vars['--star-on'],
      'star colors themed');
  }
  assert.ok(contrastRatio(parseHexColor(light.vars['--star-on']),
    parseHexColor('#ffffff')) >= 3, 'light star-on visible on white');
  console.log('core.test.js: adaptive theme checks passed');
}

// v2.8.5 glass contrast floors + semantic theme vars.
{
  const { themeForBackground, parseHexColor, contrastRatio } = core;
  for (const bg of ['#111111', '#ffffff']) {
    const theme = themeForBackground(bg, 80, 0);
    const glass = /rgba\((\d+), (\d+), (\d+), ([\d.]+)\)/
      .exec(theme.vars['--glass']);
    assert.ok(Number(glass[4]) >= 0.72, 'glass alpha floor');
    const panel = /rgba\((\d+), (\d+), (\d+), ([\d.]+)\)/
      .exec(theme.vars['--glass-panel']);
    assert.ok(Number(panel[4]) >= 0.97, 'settings panel near-opaque');
    for (const key of ['--danger', '--warn', '--badge-bg',
      '--pick-text', '--reject-text', '--raw-badge-bg']) {
      assert.ok(theme.vars[key], `${key} themed`);
    }
    // Dark glass composited over a white page: light text holds.
    if (!theme.light) {
      const a = Number(glass[4]);
      const comp = { r: Math.round(34 * a + 255 * (1 - a)),
        g: Math.round(38 * a + 255 * (1 - a)),
        b: Math.round(50 * a + 255 * (1 - a)) };
      assert.ok(contrastRatio(comp, parseHexColor(theme.vars['--text'])) >= 4.5,
        'text contrast on glass over white page');
    }
  }
  console.log('core.test.js: v2.8.5 glass checks passed');
}

// --- LUT preview: .cube parsing, presets, CPU apply ---
{
  const identity2 = [
    '# comment', 'TITLE "Identity"', 'LUT_3D_SIZE 2',
    '0 0 0', '1 0 0', '0 1 0', '1 1 0',
    '0 0 1', '1 0 1', '0 1 1', '1 1 1',
  ].join('\n');
  const lut = core.parseCubeLut(identity2);
  assert.strictEqual(lut.type, '3d');
  assert.strictEqual(lut.size, 2);
  assert.strictEqual(lut.title, 'Identity');
  assert.deepStrictEqual(
    core.applyLutRgb(lut, [0.25, 0.5, 0.75]).map((v) => Math.round(v * 100)),
    [25, 50, 75], 'identity LUT round-trips (red fastest order)');
  // Strength blends toward the original.
  const invert = core.parseCubeLut(identity2.replace(
    '0 0 0\n1 0 0', '1 1 1\n0 1 1'));
  const half = core.applyLutRgb(invert, [0, 0, 0], 0.5);
  assert.ok(Math.abs(half[0] - 0.5) < 1e-6, 'strength 0.5 blends halfway');
  assert.deepStrictEqual(core.applyLutRgb(invert, [0.2, 0.3, 0.4], 0),
    [0.2, 0.3, 0.4], 'strength 0 is the original');

  // 1D only, per channel.
  const lut1d = core.parseCubeLut(
    'LUT_1D_SIZE 2\n0 0.5 1\n1 0.5 0\n');
  assert.strictEqual(lut1d.type, '1d');
  assert.deepStrictEqual(
    core.applyLutRgb(lut1d, [0.25, 0.9, 0.25]).map((v) => Math.round(v * 100)),
    [25, 50, 75], '1D LUT maps channels independently');

  // 1D shaper + 3D: shaper rows come first.
  const shaped = core.parseCubeLut([
    'LUT_1D_SIZE 2', 'LUT_3D_SIZE 2',
    '1 0 0', '0 1 1', // shaper: invert-ish endpoints
    '0 0 0', '1 0 0', '0 1 0', '1 1 0',
    '0 0 1', '1 0 1', '0 1 1', '1 1 1',
  ].join('\n'));
  assert.strictEqual(shaped.shaper.size, 2);
  assert.deepStrictEqual(
    core.applyLutRgb(shaped, [0, 0, 0]).map((v) => Math.round(v * 100)),
    [100, 0, 0], 'shaper applies before the 3D table');

  // DOMAIN_MIN/MAX remaps the input range.
  const domained = core.parseCubeLut([
    'LUT_3D_SIZE 2', 'DOMAIN_MIN 0.25 0.25 0.25', 'DOMAIN_MAX 0.75 0.75 0.75',
    '0 0 0', '1 0 0', '0 1 0', '1 1 0',
    '0 0 1', '1 0 1', '0 1 1', '1 1 1',
  ].join('\n'));
  assert.deepStrictEqual(
    core.applyLutRgb(domained, [0.5, 0.25, 0.75]).map((v) => Math.round(v * 100)),
    [50, 0, 100], 'domain normalization');
  const ranged = core.parseCubeLut(
    'LUT_1D_SIZE 2\nLUT_1D_INPUT_RANGE 0 2\n0 0 0\n1 1 1\n');
  assert.deepStrictEqual(ranged.domainMax, [2, 2, 2], 'input range keyword');

  // Malformed input fails loudly, never silently half-applies.
  for (const bad of ['', 'hello', 'LUT_3D_SIZE 2\n0 0 0\n',
    'LUT_3D_SIZE 2\n0 0 x\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1',
    'LUT_3D_SIZE 2\nDOMAIN_MIN 1 1 1\nDOMAIN_MAX 0 0 0\n'
      + '0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1']) {
    assert.throws(() => core.parseCubeLut(bad), /LUT_PARSE/, `rejects: ${bad.slice(0, 24)}`);
  }
  assert.throws(() => core.parseCubeLut('LUT_3D_SIZE 128\n'), /LUT_TOO_LARGE/);
  assert.throws(() => core.parseCubeLut('LUT_1D_SIZE 999999\n'), /LUT_TOO_LARGE/);

  // Built-in presets: broad families, generic ids, sane tables.
  assert.ok(core.LUT_PRESET_IDS.length >= 8
    && core.LUT_PRESET_IDS.length <= 12, '8-12 presets');
  for (const family of ['film-', 'cinema-', 'vintage', 'mono', 'warm',
    'cool', 'contrast-high', 'contrast-low']) {
    assert.ok(core.LUT_PRESET_IDS.some((id) => id.startsWith(family)),
      `preset family ${family}`);
  }
  const tables = new Map();
  for (const id of core.LUT_PRESET_IDS) {
    const table = core.lutPresetData(id);
    tables.set(id, table);
    assert.strictEqual(table.size, 33);
    assert.strictEqual(table.data.length, 33 ** 3 * 3);
    for (const v of table.data) assert.ok(v >= 0 && v <= 1, `${id} in range`);
    // Black/white stay near the ends (no inverted or crushed preset).
    const black = core.applyLutRgb(table, [0, 0, 0]);
    const white = core.applyLutRgb(table, [1, 1, 1]);
    assert.ok(Math.max(...black) < 0.16, `${id} black stays dark`);
    assert.ok(Math.min(...white) > 0.84, `${id} white stays bright`);
  }
  // Pairwise distinct: no two presets are the same look renamed.
  const ids = [...tables.keys()];
  for (let i = 0; i < ids.length; i += 1) {
    for (let j = i + 1; j < ids.length; j += 1) {
      const a = tables.get(ids[i]).data;
      const b = tables.get(ids[j]).data;
      let diff = 0;
      for (let k = 0; k < a.length; k += 97) diff += Math.abs(a[k] - b[k]);
      assert.ok(diff > 0.5, `${ids[i]} vs ${ids[j]} distinct`);
    }
  }
  const gray = [0.5, 0.5, 0.5];
  const warm = core.applyLutRgb(tables.get('warm'), gray);
  const cool = core.applyLutRgb(tables.get('cool'), gray);
  assert.ok(warm[0] > warm[2], 'warm shifts gray toward red');
  assert.ok(cool[2] > cool[0], 'cool shifts gray toward blue');
  const mono = core.applyLutRgb(tables.get('mono'), [0.8, 0.3, 0.1]);
  assert.ok(Math.abs(mono[0] - mono[1]) < 1e-6
    && Math.abs(mono[1] - mono[2]) < 1e-6, 'mono is neutral');
  const hi = core.applyLutRgb(tables.get('contrast-high'), [0.25, 0.25, 0.25])[0];
  const lo = core.applyLutRgb(tables.get('contrast-low'), [0.25, 0.25, 0.25])[0];
  assert.ok(hi < 0.25 && lo > 0.25, 'contrast presets push opposite ways');
  const tealShadow = core.applyLutRgb(
    tables.get('cinema-teal-orange'), [0.1, 0.1, 0.1]);
  assert.ok(tealShadow[2] > tealShadow[0], 'teal shadows');
  const orangeHi = core.applyLutRgb(
    tables.get('cinema-teal-orange'), [0.9, 0.9, 0.9]);
  assert.ok(orangeHi[0] > orangeHi[2], 'warm highlights');
  assert.throws(() => core.lutPresetData('nope'), /LUT_PARSE/);

  // Persisted-state sanitizing + file labels (Korean paths too).
  assert.strictEqual(core.lutFileName('C:\\LUTs\\따뜻함.cube'), '따뜻함');
  assert.strictEqual(core.lutFileName('/home/u/Film.CUBE'), 'Film');
  const norm = core.normalizeLutState({
    lutEnabled: true, lutSelected: 'file:C:\\a\\내LUT.cube',
    lutStrength: 250, lutUserFiles: ['C:\\a\\내LUT.cube', 'c:\\A\\내lut.CUBE', 42, ''],
  });
  assert.strictEqual(norm.lutStrength, 100);
  assert.strictEqual(norm.lutUserFiles.length, 1, 'case-insensitive dedupe');
  assert.strictEqual(norm.lutEnabled, true);
  assert.deepStrictEqual(core.normalizeLutState({
    lutEnabled: true, lutSelected: 'preset:bogus', lutStrength: 'x',
  }), {
    lutEnabled: false, lutSelected: '', lutStrength: 100, lutUserFiles: [],
  });
  const kept = core.normalizeLutState({
    lutSelected: 'file:D:\\luts\\x.cube', lutUserFiles: [],
  });
  assert.deepStrictEqual(kept.lutUserFiles, ['D:\\luts\\x.cube'],
    'selected file remembered in the list');
  console.log('core.test.js: LUT checks passed');
}
