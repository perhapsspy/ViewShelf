'use strict';
/* Pure logic mirrored from src-tauri/src/core.rs: natural ordering and
   leading bracket-tag parsing. Loaded before the ES modules; also
   require()-able from Node tests. ViewShelf v2.0.0 adds locale-aware
   labels (default 'ko' keeps legacy callers/tests stable), page-turn
   direction rules, volume-boundary arming, multi-select ranges, and
   the delete-confirmation model. */

function digitValue(ch) {
  const code = ch.codePointAt(0);
  if (code >= 0x30 && code <= 0x39) return code - 0x30;
  if (code >= 0xff10 && code <= 0xff19) return code - 0xff10; // fullwidth
  return null;
}

function naturalChunks(s) {
  const chunks = [];
  let current = '';
  let currentIsDigit = null;
  for (const ch of String(s)) {
    const d = digitValue(ch);
    const isDigit = d !== null;
    if (currentIsDigit === isDigit) {
      current += isDigit ? String(d) : ch;
    } else {
      if (currentIsDigit !== null) {
        chunks.push({ num: currentIsDigit, text: current });
      }
      currentIsDigit = isDigit;
      current = isDigit ? String(d) : ch;
    }
  }
  if (currentIsDigit !== null) chunks.push({ num: currentIsDigit, text: current });
  return chunks;
}

function charRank(ch) {
  const code = ch.codePointAt(0);
  if ((code >= 0x1100 && code <= 0x11ff) || (code >= 0x3130 && code <= 0x318f)
      || (code >= 0xac00 && code <= 0xd7a3)) return 0; // Hangul first (ko locale)
  if ((code >= 0x41 && code <= 0x5a) || (code >= 0x61 && code <= 0x7a)) return 1;
  return 2;
}

function compareStrChunk(a, b) {
  const filtered = (s) => [...s].filter((c) => !/\s/.test(c) && !'_-·~.'.includes(c));
  const fa = filtered(a);
  const fb = filtered(b);
  for (let i = 0; i < Math.min(fa.length, fb.length); i += 1) {
    const rank = charRank(fa[i]) - charRank(fb[i]);
    if (rank !== 0) return rank;
    const la = fa[i].toLowerCase();
    const lb = fb[i].toLowerCase();
    if (la !== lb) return la < lb ? -1 : 1;
  }
  return fa.length - fb.length;
}

/* Natural sort: "2화" < "10화", "제 2 화" < "제10화", "001" < "01" < "1",
   Hangul before Latin, case-insensitive with stable tie-break. */
function naturalCompare(a, b) {
  const ca = naturalChunks(a);
  const cb = naturalChunks(b);
  for (let i = 0; i < Math.min(ca.length, cb.length); i += 1) {
    const x = ca[i];
    const y = cb[i];
    if (x.num && y.num) {
      const xt = x.text.replace(/^0+/, '');
      const yt = y.text.replace(/^0+/, '');
      if (xt.length !== yt.length) return xt.length - yt.length;
      if (xt !== yt) return xt < yt ? -1 : 1;
      if (x.text.length !== y.text.length) return y.text.length - x.text.length;
    } else if (!x.num && !y.num) {
      const ord = compareStrChunk(x.text, y.text);
      if (ord !== 0) return ord;
    } else {
      return x.num ? -1 : 1;
    }
  }
  if (ca.length !== cb.length) return ca.length - cb.length;
  return a < b ? -1 : a > b ? 1 : 0;
}

/* "[작가][장르] 제목" -> { tags: ["작가", "장르"], title: "제목" }.
   Only counts when a non-empty title follows the brackets.
   Brackets inside a tag are fine when balanced: "[xxx(yyx)] 제목"
   and "[xxx (yyy)] 제목" both tag "xxx(yyx)" / "xxx (yyy)".
   Unbalanced or mismatched brackets ("[xxx(yyy] 제목") are not a tag. */
const TAG_BRACKETS = { '[': ']', '(': ')', '【': '】' };
function tagGroupEnd(rest) {
  const close = TAG_BRACKETS[rest[0]];
  if (!close) return -1;
  const stack = [close];
  for (let i = 1; i < rest.length; i += 1) {
    const ch = rest[i];
    if (TAG_BRACKETS[ch]) {
      stack.push(TAG_BRACKETS[ch]);
    } else if (ch === ']' || ch === ')' || ch === '】') {
      if (stack.pop() !== ch) return -1;
      if (!stack.length) return i;
    }
  }
  return -1;
}
function parseNameTags(name) {
  const tags = [];
  let rest = String(name).trim();
  for (;;) {
    const end = tagGroupEnd(rest);
    if (end < 0) break;
    const inner = rest.slice(1, end).trim();
    const after = rest.slice(end + 1).trimStart();
    if (!inner || !after) break;
    tags.push(inner);
    rest = after;
  }
  return tags.length ? { tags, title: rest } : { tags: [], title: String(name).trim() };
}

function itemTags(item, parseTags = true) {
  if (!parseTags) return [];
  if (item && Array.isArray(item.tags) && item.tags.length) return item.tags;
  return parseNameTags((item && item.name) || '').tags;
}
function itemTitle(item, parseTags = true) {
  if (!parseTags) return (item && (item.fileName || item.name)) || '';
  if (item && item.title) return item.title;
  return parseNameTags((item && item.name) || '').title;
}
function itemDisplayName(item, parseTags = true) {
  return parseTags ? itemTitle(item, true) : ((item && (item.fileName || item.name)) || '');
}

/* Raw filename order (tags included, exactly as on disk). */
function fileNameSortCompare(a, b) {
  return naturalCompare(a.fileName || a.name || '', b.fileName || b.name || '')
    || naturalCompare(a.name || '', b.name || '');
}
/* Title order: tags excluded, then tags, then filename. With tag
   parsing off this degenerates to filename order. */
function titleSortCompare(a, b, parseTags = true) {
  if (!parseTags) return fileNameSortCompare(a, b);
  return naturalCompare(itemTitle(a), itemTitle(b))
    || naturalCompare(itemTags(a).join(' '), itemTags(b).join(' '))
    || fileNameSortCompare(a, b);
}
/* Author grouping: tags first, then title (same author -> title order).
   Items without tags sort by title among themselves at the front. */
function authorSortCompare(a, b, parseTags = true) {
  if (!parseTags) return fileNameSortCompare(a, b);
  return naturalCompare(itemTags(a).join(' '), itemTags(b).join(' '))
    || naturalCompare(itemTitle(a), itemTitle(b))
    || fileNameSortCompare(a, b);
}

/* ---------- library view basis / order / index / meta ---------- */

/* The library has two independent axes (v1.5.0):
   - basis: what an item is keyed by — 'filename' | 'title' | 'author'.
     Sorting, the A-Z/초성 index, and the search scope all follow it.
   - order: 'asc' | 'desc' (by basis) | 'mtimeDesc' | 'mtimeAsc'.
   Author-tag *display* (parseNameTags) is a third, independent
   option: with it off, title/author basis degenerates to filename
   keying (there are no parsed tags to key by), which the UI states
   via the search placeholder. */
const LIBRARY_BASES = ['filename', 'title', 'author'];
const LIBRARY_ORDERS = ['asc', 'desc', 'mtimeDesc', 'mtimeAsc'];
function normalizeBasis(v) {
  return LIBRARY_BASES.includes(v) ? v : 'title';
}
function normalizeOrder(v) {
  return LIBRARY_ORDERS.includes(v) ? v : 'asc';
}
/* Pre-v1.5.0 single librarySort value -> {basis, order}. Unknown or
   missing values fall back to the defaults (takeover, not error). */
function basisOrderFromLegacySort(sort) {
  switch (sort) {
    case 'filename': return { basis: 'filename', order: 'asc' };
    case 'filenameDesc': return { basis: 'filename', order: 'desc' };
    case 'title': return { basis: 'title', order: 'asc' };
    case 'titleDesc': return { basis: 'title', order: 'desc' };
    case 'author': return { basis: 'author', order: 'asc' };
    case 'mtimeDesc': return { basis: 'title', order: 'mtimeDesc' };
    case 'mtimeAsc': return { basis: 'title', order: 'mtimeAsc' };
    case 'name': return { basis: 'title', order: 'asc' };
    case 'nameDesc': return { basis: 'title', order: 'desc' };
    default: return { basis: 'title', order: 'asc' };
  }
}
/* The string an item is keyed/sorted/indexed by under a basis. */
function itemBasisKey(item, basis, parseTags = true) {
  if (basis === 'filename' || !parseTags) {
    return (item && (item.fileName || item.name)) || '';
  }
  if (basis === 'author') {
    const tags = itemTags(item, true);
    // Untagged items sort as one front block (authorSortCompare keys
    // them by empty tag string), so their index group is '#' too —
    // keying them by title would scatter the author sections.
    return tags.length ? tags.join(' ') : '';
  }
  return itemTitle(item, true);
}
function basisCompare(a, b, basis, parseTags = true) {
  if (basis === 'filename' || !parseTags) return fileNameSortCompare(a, b);
  if (basis === 'author') return authorSortCompare(a, b, true);
  return titleSortCompare(a, b, true);
}
function libraryCompare(a, b, basis, order, parseTags = true) {
  if (order === 'mtimeDesc') {
    return ((b && b.mtime) || 0) - ((a && a.mtime) || 0)
      || basisCompare(a, b, basis, parseTags);
  }
  if (order === 'mtimeAsc') {
    return ((a && a.mtime) || 0) - ((b && b.mtime) || 0)
      || basisCompare(a, b, basis, parseTags);
  }
  const cmp = basisCompare(a, b, basis, parseTags);
  return order === 'desc' ? -cmp : cmp;
}
/* Volume navigation ([ ], boundary auto-move) must follow the same
   basis + order the library list shows. Siblings can arrive in
   backend filename order (Explorer open) or stale order (folder view
   changed since), so every reader entry re-sorts them here and
   recomputes the current index. Containers are not volumes. */
function orderSiblings(items, currentId, basis, order, parseTags = true) {
  const siblings = [...(items || [])]
    .filter((i) => i && i.kind !== 'container')
    .sort((a, b) => libraryCompare(a, b, basis, order, parseTags));
  let index = siblings.findIndex((i) => i.id === currentId);
  if (index < 0) index = 0;
  return { siblings, index };
}
/* Search scope follows the basis, and the placeholder says so. */
function searchHaystack(item, basis, parseTags = true) {
  const meta = (item && item.metadata) || {};
  const clean = (v) => (v === null || v === undefined ? '' : String(v));
  if (basis === 'filename' || !parseTags) {
    return [item && item.fileName, item && item.name].map(clean).join(' ').toLowerCase();
  }
  if (basis === 'author') {
    return [...itemTags(item, true), clean(meta.writer), itemTitle(item, true)]
      .join(' ').toLowerCase();
  }
  return [itemTitle(item, true), ...itemTags(item, true),
    clean(meta.title), clean(meta.series)].join(' ').toLowerCase();
}
function searchPlaceholder(basis, parseTags = true, locale = 'ko') {
  if (locale === 'en') {
    if (basis === 'filename' || !parseTags) return 'Search filenames (Ctrl+F)';
    if (basis === 'author') return 'Search categories and titles (Ctrl+F)';
    return 'Search titles and categories (Ctrl+F)';
  }
  if (basis === 'filename' || !parseTags) return '파일명 검색 (Ctrl+F)';
  if (basis === 'author') return '분류·제목 검색 (Ctrl+F)';
  return '제목·분류 검색 (Ctrl+F)';
}

/* Quick-jump index groups. Hangul initials fold double consonants
   into their base (ㄲ->ㄱ, ㄸ->ㄷ, ㅃ->ㅂ, ㅆ->ㅅ, ㅉ->ㅈ), matching
   Korean contact-list convention. Rail order follows the sort:
   digits/symbols (#) and Hangul come before Latin in natural order. */
const HANGUL_INITIALS = ['ㄱ', 'ㄴ', 'ㄷ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅅ', 'ㅇ', 'ㅈ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ'];
const HANGUL_INITIAL_FOLD = [0, 0, 1, 2, 2, 3, 4, 5, 5, 6, 6, 7, 8, 8, 9, 10, 11, 12, 13];
const INDEX_GROUPS = ['#', ...HANGUL_INITIALS,
  ...'ABCDEFGHIJKLMNOPQRSTUVWXYZ'];
function indexGroupForKey(key) {
  const s = String(key || '').trimStart();
  if (!s) return '#';
  const ch = [...s][0];
  const code = ch.codePointAt(0);
  if (code >= 0xac00 && code <= 0xd7a3) {
    const initial = Math.floor((code - 0xac00) / 588);
    return HANGUL_INITIALS[HANGUL_INITIAL_FOLD[initial]];
  }
  // Compatibility jamo typed as-is (ㄱ U+3131 ... ㅎ U+314E).
  const jamo = 'ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ'.indexOf(ch);
  if (jamo >= 0) return HANGUL_INITIALS[HANGUL_INITIAL_FOLD[jamo]];
  if ((code >= 0x41 && code <= 0x5a) || (code >= 0x61 && code <= 0x7a)) {
    return ch.toUpperCase();
  }
  return '#';
}
/* group -> first item index in displayed order. Only meaningful
   when items are sorted by basis (asc/desc): groups are contiguous
   then. Date orders scatter groups, so the rail hides there. */
function buildIndexSections(items, basis, parseTags = true) {
  const sections = new Map();
  (items || []).forEach((item, i) => {
    const group = indexGroupForKey(itemBasisKey(item, basis, parseTags));
    if (!sections.has(group)) sections.set(group, i);
  });
  return sections;
}
/* Rail groups per UI locale: Korean shows Hangul initials, English
   only # + A-Z (Hangul sections still exist in the backend map, the
   English rail just does not offer jumps it cannot label). */
function indexGroupsForLocale(locale = 'ko') {
  return locale === 'en'
    ? ['#', ...'ABCDEFGHIJKLMNOPQRSTUVWXYZ']
    : [...INDEX_GROUPS];
}
function indexGroupOrder(order, locale = 'ko') {
  const groups = indexGroupsForLocale(locale);
  return order === 'desc' ? groups.reverse() : groups;
}

/* ---------- item meta formatting ---------- */
function localeTagOf(locale) { return locale === 'en' ? 'en-US' : 'ko-KR'; }
function formatBytes(bytes, locale = 'ko') {
  const n = Number(bytes);
  if (!Number.isFinite(n) || n < 0) return '';
  if (n < 1024) return `${Math.round(n)}B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let value = n / 1024;
  let unit = units[0];
  for (let i = 1; i < units.length && value >= 1024; i += 1) {
    value /= 1024;
    unit = units[i];
  }
  const digits = value >= 100 ? 0 : 1;
  const text = new Intl.NumberFormat(localeTagOf(locale), {
    minimumFractionDigits: digits, maximumFractionDigits: digits,
  }).format(value);
  return `${text}${unit}`;
}
function formatMtime(ms, locale = 'ko') {
  const n = Number(ms);
  if (!Number.isFinite(n) || n <= 0) return '';
  const d = new Date(n);
  if (Number.isNaN(d.getTime())) return '';
  if (locale === 'en') {
    return new Intl.DateTimeFormat('en-US', {
      year: 'numeric', month: 'short', day: 'numeric',
    }).format(d);
  }
  const pad = (v) => String(v).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}
/* One-line meta under a library cell: format · size · date · pages.
   Page count only when already known (chapter items, or a book
   opened this session) — never a reason to open an archive. */
function itemMetaLabel(item, knownPageCount = null, locale = 'ko') {
  if (!item) return '';
  const en = locale === 'en';
  const parts = [];
  if (item.kind === 'container') parts.push(en ? 'Folder' : '폴더');
  else if (item.kind === 'folder') parts.push(en ? 'Image folder' : '이미지 폴더');
  else if (item.kind === 'nested-archive') parts.push(en ? 'Nested archive' : '중첩 압축파일');
  else if (item.kind === 'archive-chapter') parts.push(en ? 'Chapter' : '챕터');
  else if (item.kind === 'photo') {
    parts.push(String(item.ext || '').replace('.', '').toUpperCase()
      + (item.pairedJpeg ? '+JPG' : ''));
  } else if (item.ext) parts.push(String(item.ext).replace('.', '').toUpperCase());
  if (item.size !== null && item.size !== undefined) {
    const size = formatBytes(item.size, locale);
    if (size) parts.push(size);
  }
  const date = formatMtime(item.mtime, locale);
  if (date) parts.push(date);
  const pages = item.pageCount || knownPageCount;
  if (pages) {
    const count = new Intl.NumberFormat(localeTagOf(locale)).format(pages);
    parts.push(en ? `${count} ${pages === 1 ? 'page' : 'pages'}` : `${count}페이지`);
  }
  return parts.join(' · ');
}

/* ---------- reader view logic (v1.0.5 features) ---------- */

/* Which pages are on screen in book mode.
   coverAlone: page 0 shown single, pairing starts at 1.
   spreadOffset: pairing shifted by one more page (표지 오프셋) — with
   coverAlone off this also leaves page 0 single; with it on, pages 0
   and 1 are each single and pairing starts at 2. Pages before the
   pairing offset are always shown one at a time. */
function visiblePages(page, count, opts = {}) {
  if (count <= 0) return [];
  const p = Math.min(Math.max(page, 0), count - 1);
  if (!opts.spread) return [p];
  const offset = (opts.coverAlone ? 1 : 0) + (opts.spreadOffset ? 1 : 0);
  if (p < offset) return [p];
  const start = offset + Math.floor((p - offset) / 2) * 2;
  return start + 1 < count ? [start, start + 1] : [start];
}

/* Per-book settings overrides (v2.4.0): global settings are the
   defaults; a book row holds only changed fields and wins over the
   global value. Removing a field (or the whole row) returns that
   aspect to the global default. Groups drive the reader menu's
   per-group reset buttons and override dots. */
const BOOK_OVERRIDE_GROUPS = {
  mode: ['mode'],
  encoding: ['encoding'],
  cover: ['coverAlone', 'spreadOffset'],
  trim: ['trimMargins', 'trimStrength'],
  adjust: ['brightness', 'contrast', 'gamma', 'grayscale', 'invert'],
  text: ['textFontSize', 'textLineHeight', 'textMargin', 'textTheme'],
};
const BOOK_OVERRIDE_KEYS = Object.values(BOOK_OVERRIDE_GROUPS).flat();
function resolveBookSettings(globalSettings = {}, overrides = {}) {
  const out = { ...globalSettings };
  for (const key of BOOK_OVERRIDE_KEYS) {
    if (overrides && overrides[key] !== undefined && overrides[key] !== null) {
      out[key] = overrides[key];
    }
  }
  return out;
}
function bookOverrideGroupsActive(overrides = {}) {
  const active = {};
  for (const [group, keys] of Object.entries(BOOK_OVERRIDE_GROUPS)) {
    active[group] = keys.some((k) => overrides
      && overrides[k] !== undefined && overrides[k] !== null);
  }
  return active;
}
function withoutBookOverrideGroup(overrides = {}, group) {
  const out = { ...(overrides || {}) };
  for (const key of BOOK_OVERRIDE_GROUPS[group] || []) delete out[key];
  return out;
}

/* Backend password errors are strings prefixed PASSWORD_REQUIRED /
   PASSWORD_WRONG (open_book, resolve_target, get_pages). */
function passwordErrorKind(err) {
  const msg = String((err && err.message) || err || '');
  if (msg.startsWith('PASSWORD_WRONG')) return 'wrong';
  if (msg.startsWith('PASSWORD_REQUIRED')) return 'required';
  return null;
}

/* ComicInfo metadata {title,series,writer,number,volume} -> display
   heading + tooltip detail. Empty/absent metadata -> null. */
function metadataLabel(metadata, locale = 'ko') {
  if (!metadata || typeof metadata !== 'object') return null;
  const clean = (v) => (v === null || v === undefined ? '' : String(v).trim());
  const title = clean(metadata.title);
  const series = clean(metadata.series);
  const writer = clean(metadata.writer);
  const number = clean(metadata.number);
  const volume = clean(metadata.volume);
  if (!title && !series && !writer && !number && !volume) return null;
  const head = [];
  if (series && series !== title) head.push(series);
  if (title) head.push(title);
  const en = locale === 'en';
  if (volume) head.push(en ? `Vol. ${volume}` : `${volume}권`);
  if (number) head.push(`#${number}`);
  const detail = [
    series && `${en ? 'Series' : '시리즈'}: ${series}`,
    title && `${en ? 'Title' : '제목'}: ${title}`,
    writer && `${en ? 'Author' : '작가'}: ${writer}`,
    volume && `${en ? 'Volume' : '권'}: ${volume}`,
    number && `${en ? 'Chapter/Issue' : '화/호'}: ${number}`,
  ].filter(Boolean).join('\n');
  return { heading: head.join(' '), writer, detail };
}

/* Image correction settings (100 = neutral) -> CSS filter value.
   Gamma goes through the SVG #gammaFilter (feComponentTransfer);
   returns 'none' when everything is neutral so no filter cost is paid. */
function imageFilterCss(s = {}) {
  const num = (v, dflt) => (Number.isFinite(Number(v)) && v !== null && v !== undefined && v !== '' ? Number(v) : dflt);
  const brightness = num(s.brightness, 100);
  const contrast = num(s.contrast, 100);
  const gamma = num(s.gamma, 100);
  const parts = [];
  if (gamma !== 100) parts.push('url(#gammaFilter)');
  if (brightness !== 100) parts.push(`brightness(${brightness}%)`);
  if (contrast !== 100) parts.push(`contrast(${contrast}%)`);
  if (s.grayscale) parts.push('grayscale(100%)');
  if (s.invert) parts.push('invert(100%)');
  return parts.length ? parts.join(' ') : 'none';
}

/* feFunc tableValues for gamma correction: out = in^(100/gamma), so a
   gamma above 100 brightens midtones. 17 samples is plenty. */
function gammaTableValues(gammaPercent) {
  const gamma = Number(gammaPercent) > 0 ? Number(gammaPercent) : 100;
  const exponent = 100 / gamma;
  const values = [];
  for (let i = 0; i <= 16; i += 1) values.push(Math.pow(i / 16, exponent).toFixed(4));
  return values.join(' ');
}

/* ---------- LUT preview (.cube + procedural presets) ----------
   Pure logic: parse .cube text (1D, 3D, or 1D shaper + 3D),
   generate the built-in preset LUTs from color transforms (no
   bundled files, no trademarked film-stock names), and apply a
   LUT to one RGB triple on the CPU (tests + oversize resampling;
   the viewer itself renders through a WebGL shader in lut.js).
   Preview only: nothing here ever writes back to an image file.
   3D data order follows the .cube spec: red fastest, then green,
   then blue — index ((b*size)+g)*size+r. */
const LUT_MAX_3D_SIZE = 64; // 64^3 atlas is 4096x64; larger is studio/HDR gear
const LUT_MAX_1D_SIZE = 65536;
const lutClamp01 = (v) => Math.min(1, Math.max(0, Number(v) || 0));
const lutLerp = (a, b, t) => a + (b - a) * t;

function parseCubeLut(text) {
  if (typeof text !== 'string' || !text.trim()) {
    throw new Error('LUT_PARSE: empty');
  }
  if (text.length > 32 * 1024 * 1024) throw new Error('LUT_TOO_LARGE: text');
  let title = '';
  let size1 = 0;
  let size3 = 0;
  let domainMin = [0, 0, 0];
  let domainMax = [1, 1, 1];
  const nums = []; // flat data rows, 3 numbers each
  const parseNums = (rest, count) => {
    const parts = rest.trim().split(/\s+/).slice(0, count).map(Number);
    if (parts.length < count || parts.some((v) => !Number.isFinite(v))) {
      throw new Error('LUT_PARSE: bad keyword values');
    }
    return parts;
  };
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith('#')) continue;
    const kw = line.match(/^([A-Za-z_][A-Za-z0-9_]*)\b\s*(.*)$/);
    if (kw) {
      const key = kw[1].toUpperCase();
      const rest = kw[2].replace(/#.*$/, '');
      if (key === 'TITLE') {
        const m = kw[2].match(/"([^"]*)"/);
        title = m ? m[1].trim().slice(0, 120) : rest.trim().slice(0, 120);
      } else if (key === 'LUT_1D_SIZE') {
        size1 = Math.round(parseNums(rest, 1)[0]);
      } else if (key === 'LUT_3D_SIZE') {
        size3 = Math.round(parseNums(rest, 1)[0]);
      } else if (key === 'DOMAIN_MIN') {
        domainMin = parseNums(rest, 3);
      } else if (key === 'DOMAIN_MAX') {
        domainMax = parseNums(rest, 3);
      } else if (key === 'LUT_1D_INPUT_RANGE' || key === 'LUT_3D_INPUT_RANGE') {
        const [lo, hi] = parseNums(rest, 2);
        domainMin = [lo, lo, lo];
        domainMax = [hi, hi, hi];
      }
      // Unknown keywords are ignored (forward compatibility).
      continue;
    }
    const row = parseNums(line.replace(/#.*$/, ''), 3);
    nums.push(row[0], row[1], row[2]);
    if (nums.length > (LUT_MAX_3D_SIZE ** 3 + LUT_MAX_1D_SIZE) * 3) {
      throw new Error('LUT_TOO_LARGE: data');
    }
  }
  if (size1 && (size1 < 2 || size1 > LUT_MAX_1D_SIZE)) {
    throw new Error('LUT_TOO_LARGE: 1d size');
  }
  if (size3 && (size3 < 2 || size3 > LUT_MAX_3D_SIZE)) {
    throw new Error('LUT_TOO_LARGE: 3d size');
  }
  if (!size1 && !size3) throw new Error('LUT_PARSE: no LUT size');
  if (domainMax.some((v, i) => !(v > domainMin[i]))) {
    throw new Error('LUT_PARSE: bad domain');
  }
  const expected = (size1 || 0) + (size3 ? size3 ** 3 : 0);
  if (nums.length !== expected * 3) {
    throw new Error(`LUT_PARSE: expected ${expected} rows, got ${nums.length / 3}`);
  }
  const all = Float32Array.from(nums);
  if (!size3) {
    return { type: '1d', size: size1, data: all, shaper: null, domainMin, domainMax, title };
  }
  // With both sizes present the 1D shaper rows come first.
  const shaper = size1
    ? { size: size1, data: all.slice(0, size1 * 3) } : null;
  return {
    type: '3d', size: size3, data: all.slice(size1 * 3),
    shaper, domainMin, domainMax, title,
  };
}

function lutSample1d(data, size, rgb) {
  return rgb.map((v, ch) => {
    const x = lutClamp01(v) * (size - 1);
    const i = Math.min(size - 2, Math.floor(x));
    const f = x - i;
    return lutLerp(data[i * 3 + ch], data[(i + 1) * 3 + ch], f);
  });
}
function lutSample3d(data, size, rgb) {
  const pos = rgb.map((v) => lutClamp01(v) * (size - 1));
  const lo = pos.map((v) => Math.min(size - 2, Math.floor(v)));
  const frac = pos.map((v, i) => v - lo[i]);
  const at = (r, g, b, ch) => data[(((b * size) + g) * size + r) * 3 + ch];
  const out = [0, 0, 0];
  for (let ch = 0; ch < 3; ch += 1) {
    const c00 = lutLerp(at(lo[0], lo[1], lo[2], ch), at(lo[0] + 1, lo[1], lo[2], ch), frac[0]);
    const c10 = lutLerp(at(lo[0], lo[1] + 1, lo[2], ch), at(lo[0] + 1, lo[1] + 1, lo[2], ch), frac[0]);
    const c01 = lutLerp(at(lo[0], lo[1], lo[2] + 1, ch), at(lo[0] + 1, lo[1], lo[2] + 1, ch), frac[0]);
    const c11 = lutLerp(at(lo[0], lo[1] + 1, lo[2] + 1, ch), at(lo[0] + 1, lo[1] + 1, lo[2] + 1, ch), frac[0]);
    out[ch] = lutLerp(lutLerp(c00, c10, frac[1]), lutLerp(c01, c11, frac[1]), frac[2]);
  }
  return out;
}
/* Apply a parsed LUT to [r,g,b] (0..1), blended by strength 0..1.
   Domain normalization first, then the 1D shaper (if any), then
   the 3D table. Output is clamped for display. */
function applyLutRgb(lut, rgb, strength = 1) {
  const src = [0, 1, 2].map((i) => lutClamp01(rgb && rgb[i]));
  if (!lut || !lut.data) return src;
  const norm = src.map((v, i) => lutClamp01(
    (v - lut.domainMin[i]) / (lut.domainMax[i] - lut.domainMin[i])));
  let graded;
  if (lut.type === '1d') {
    graded = lutSample1d(lut.data, lut.size, norm);
  } else {
    const shaped = lut.shaper
      ? lutSample1d(lut.shaper.data, lut.shaper.size, norm) : norm;
    graded = lutSample3d(lut.data, lut.size, shaped);
  }
  const t = lutClamp01(strength);
  return src.map((v, i) => lutClamp01(lutLerp(v, graded[i], t)));
}

/* Built-in presets: small color transforms baked into a 33^3
   table at runtime. Generic names only — "film" here means the
   broad negative/slide-film look (soft highlight roll-off, lifted
   blacks, muted or vivid saturation), not any maker's stock. */
const lutLuma = ([r, g, b]) => 0.2126 * r + 0.7152 * g + 0.0722 * b;
const lutSaturate = (rgb, amount) => {
  const l = lutLuma(rgb);
  return rgb.map((v) => l + (v - l) * amount);
};
const lutSCurve = (rgb, strength) => rgb.map((v) => {
  const x = lutClamp01(v);
  return lutLerp(x, x * x * (3 - 2 * x), strength);
});
const lutLiftGain = (rgb, lift, gain) => rgb.map((v) => lift + v * (gain - lift));
const lutGains = (rgb, gains) => rgb.map((v, i) => v * gains[i]);
const lutSplitTone = (rgb, shadow, highlight, amount) => {
  const l = lutClamp01(lutLuma(rgb));
  const sw = (1 - l) * (1 - l) * amount;
  const hw = l * l * amount;
  return rgb.map((v, i) => v + (shadow[i] - 0.5) * sw + (highlight[i] - 0.5) * hw);
};
const lutSepia = (rgb, amount) => {
  const [r, g, b] = rgb;
  const sepia = [
    0.393 * r + 0.769 * g + 0.189 * b,
    0.349 * r + 0.686 * g + 0.168 * b,
    0.272 * r + 0.534 * g + 0.131 * b,
  ];
  return rgb.map((v, i) => lutLerp(v, sepia[i], amount));
};
const LUT_PRESET_TRANSFORMS = {
  // Film family: soft negative, vivid slide, faded print.
  'film-soft': (rgb) => lutSplitTone(
    lutLiftGain(lutSCurve(lutSaturate(rgb, 0.92), 0.18), 0.03, 0.98),
    [0.42, 0.5, 0.48], [0.56, 0.52, 0.44], 0.22),
  'film-vivid': (rgb) => lutGains(
    lutLiftGain(lutSCurve(lutSaturate(rgb, 1.3), 0.34), 0.004, 1.0),
    [1.03, 1.02, 0.97]),
  'film-faded': (rgb) => lutSplitTone(
    lutLiftGain(lutSCurve(lutSaturate(rgb, 0.72), -0.14), 0.09, 0.92),
    [0.48, 0.5, 0.44], [0.57, 0.52, 0.42], 0.26),
  // Cinema family: teal shadows / warm highlights, cool noir.
  'cinema-teal-orange': (rgb) => lutSplitTone(
    lutLiftGain(lutSCurve(lutSaturate(rgb, 1.12), 0.3), 0.01, 0.99),
    [0.1, 0.45, 0.55], [0.95, 0.62, 0.35], 0.34),
  'cinema-noir': (rgb) => lutSplitTone(
    lutLiftGain(lutSCurve(lutSaturate(rgb, 0.24), 0.46), 0.0, 1.02),
    [0.36, 0.44, 0.58], [0.52, 0.52, 0.5], 0.2),
  vintage: (rgb) => lutLiftGain(
    lutSCurve(lutSepia(lutSaturate(rgb, 0.82), 0.42), -0.05), 0.07, 0.94),
  mono: (rgb) => {
    const l = lutLuma(rgb);
    return lutSCurve([l, l, l], 0.22);
  },
  'mono-soft': (rgb) => {
    const l = lutLuma(rgb);
    return lutLiftGain(lutSCurve([l, l, l], -0.1), 0.06, 0.96);
  },
  warm: (rgb) => lutGains(lutSaturate(rgb, 1.06), [1.08, 1.01, 0.9])
    .map((v, i) => v + [0.015, 0.004, -0.012][i]),
  cool: (rgb) => lutGains(lutSaturate(rgb, 1.04), [0.9, 0.99, 1.09])
    .map((v, i) => v + [-0.012, 0.002, 0.016][i]),
  'contrast-high': (rgb) => lutSCurve(lutSaturate(rgb, 1.1), 0.56),
  'contrast-low': (rgb) => lutLiftGain(
    lutSCurve(lutSaturate(rgb, 0.85), -0.24), 0.08, 0.92),
};
const LUT_PRESET_IDS = Object.keys(LUT_PRESET_TRANSFORMS);
function lutPresetData(id, size = 33) {
  const transform = LUT_PRESET_TRANSFORMS[id];
  if (!transform) throw new Error(`LUT_PARSE: unknown preset ${id}`);
  const n = Math.min(64, Math.max(2, Math.round(size) || 33));
  const data = new Float32Array(n * n * n * 3);
  let i = 0;
  for (let b = 0; b < n; b += 1) {
    for (let g = 0; g < n; g += 1) {
      for (let r = 0; r < n; r += 1) {
        const out = transform([r / (n - 1), g / (n - 1), b / (n - 1)]);
        data[i] = lutClamp01(out[0]);
        data[i + 1] = lutClamp01(out[1]);
        data[i + 2] = lutClamp01(out[2]);
        i += 3;
      }
    }
  }
  return {
    type: '3d', size: n, data, shaper: null,
    domainMin: [0, 0, 0], domainMax: [1, 1, 1], title: id,
  };
}
/* Display label for a user .cube path: basename without extension. */
function lutFileName(path) {
  const base = String(path || '').split(/[\\/]+/).filter(Boolean).pop() || '';
  return base.replace(/\.cube$/i, '') || base;
}
/* Sanitize the persisted LUT state (settings payloads are
   user-editable files): known preset ids only, user files capped
   and deduped (Windows paths compare case-insensitively), a
   selected file stays in the list so it survives restart. */
function normalizeLutState(s = {}) {
  const files = [];
  const seen = new Set();
  const addFile = (p) => {
    if (typeof p !== 'string' || !p || p.length > 4096) return;
    const key = p.toLowerCase();
    if (seen.has(key) || files.length >= 32) return;
    seen.add(key);
    files.push(p);
  };
  if (Array.isArray(s.lutUserFiles)) s.lutUserFiles.forEach(addFile);
  let selected = typeof s.lutSelected === 'string' ? s.lutSelected : '';
  if (selected.startsWith('preset:')) {
    if (!LUT_PRESET_IDS.includes(selected.slice(7))) selected = '';
  } else if (selected.startsWith('file:')) {
    const path = selected.slice(5);
    if (!path || path.length > 4096) selected = '';
    else if (!seen.has(path.toLowerCase())) {
      files.unshift(path);
      if (files.length > 32) files.length = 32;
    }
  } else {
    selected = '';
  }
  const strengthRaw = Number(s.lutStrength);
  return {
    lutEnabled: !!s.lutEnabled && !!selected,
    lutSelected: selected,
    lutStrength: Number.isFinite(strengthRaw)
      ? Math.min(100, Math.max(0, Math.round(strengthRaw))) : 100,
    lutUserFiles: files,
  };
}

/* Margin-trim analysis on raw RGBA pixels (downscaled copy).
   A row/column counts as margin when (almost) every pixel is near-white
   or near-black; strength 0..100 widens the tolerance and the speckle
   allowance. Returns inset fractions {left,top,right,bottom} for
   clip-path, or null when there is nothing safe to trim (full-bleed,
   colored margins, near-blank page, would cut too much). */
function trimBounds(data, width, height, strength = 50) {
  if (!data || width < 8 || height < 8) return null;
  const s = Math.min(100, Math.max(0, Number(strength) || 0));
  const tol = 4 + s * 0.44; // 4..48 per channel
  const speckle = 0.001 + (s / 100) * 0.01; // allowed non-margin fraction
  const px = (x, y) => (y * width + x) * 4;
  const isWhite = (i) => data[i + 3] < 128
    || (data[i] >= 255 - tol && data[i + 1] >= 255 - tol && data[i + 2] >= 255 - tol);
  const isBlack = (i) => data[i + 3] >= 128
    && data[i] <= tol && data[i + 1] <= tol && data[i + 2] <= tol;
  // A line is margin if one polarity (white or black) covers it.
  const rowIsMargin = (y) => {
    let white = 0; let black = 0;
    for (let x = 0; x < width; x += 1) {
      const i = px(x, y);
      if (isWhite(i)) white += 1;
      else if (isBlack(i)) black += 1;
    }
    return Math.max(white, black) / width >= 1 - speckle;
  };
  const colIsMargin = (x) => {
    let white = 0; let black = 0;
    for (let y = 0; y < height; y += 1) {
      const i = px(x, y);
      if (isWhite(i)) white += 1;
      else if (isBlack(i)) black += 1;
    }
    return Math.max(white, black) / height >= 1 - speckle;
  };
  const maxTrimY = Math.floor(height * 0.45);
  const maxTrimX = Math.floor(width * 0.45);
  let top = 0;
  while (top < maxTrimY && rowIsMargin(top)) top += 1;
  let bottom = 0;
  while (bottom < maxTrimY && rowIsMargin(height - 1 - bottom)) bottom += 1;
  let left = 0;
  while (left < maxTrimX && colIsMargin(left)) left += 1;
  let right = 0;
  while (right < maxTrimX && colIsMargin(width - 1 - right)) right += 1;
  // Refuse when the remaining content would be a sliver (blank/odd page).
  if (height - top - bottom < height * 0.2 || width - left - right < width * 0.2) return null;
  // Back off one analysis pixel so anti-aliased content edges survive.
  top = Math.max(0, top - 1); bottom = Math.max(0, bottom - 1);
  left = Math.max(0, left - 1); right = Math.max(0, right - 1);
  const bounds = {
    left: left / width, top: top / height,
    right: right / width, bottom: bottom / height,
  };
  if (bounds.left < 0.004 && bounds.right < 0.004
      && bounds.top < 0.004 && bounds.bottom < 0.004) return null;
  return bounds;
}

/* ---------- page-turn direction + volume boundary (v2.0.0) ---------- */

/* Which way a left/right input turns. Single-page view always follows
   the input side (ArrowRight / right click = next); the reading
   direction only applies to the two-page spread, where rtl flips it. */
function turnDeltaForSide(side, opts = {}) {
  const s = side < 0 ? -1 : 1;
  if (opts.spread && opts.direction === 'rtl') return -s;
  return s;
}

/* Volume-boundary confirmation: with autoNext on, the first boundary
   input only arms (toast), a second same-direction input within the
   timeout moves. Opposite input re-arms for the new direction (the
   caller disarms on any page move, so this only matters for
   single-page volumes where both boundaries coincide). With autoNext
   off, or no sibling volume, stay put with the matching toast key. */
function boundaryAction(state, delta, opts = {}) {
  const now = opts.now !== undefined ? opts.now : Date.now();
  const timeoutMs = opts.timeoutMs !== undefined ? opts.timeoutMs : 3000;
  const d = delta < 0 ? -1 : 1;
  if (!opts.autoNext) {
    return { action: 'stay', armedDelta: 0, armedAt: 0,
      toast: d > 0 ? 'last' : 'first' };
  }
  if (!opts.hasTarget) {
    return { action: 'stay', armedDelta: 0, armedAt: 0,
      toast: d > 0 ? 'no-next' : 'no-prev' };
  }
  const armed = state && state.armedDelta === d
    && now - (state.armedAt || 0) <= timeoutMs;
  if (armed) {
    return { action: 'move', armedDelta: 0, armedAt: 0, toast: null };
  }
  return { action: 'arm', armedDelta: d, armedAt: now,
    toast: d > 0 ? 'arm-next' : 'arm-prev' };
}

/* Staged Escape: popups/settings close first, then search clears,
   then selection clears, then reader -> list -> parent folder ->
   (chapter list -> parent book list -> folder parent). At the top
   level Escape does nothing (never exits the app). Pure priority
   table so the order is unit-tested, not just wired. */
function escapeAction(s = {}) {
  if (s.deletePromptOpen) return 'close-delete';
  if (s.passwordPromptOpen) return 'close-password';
  if (s.contextMenuOpen) return 'close-context-menu';
  if (s.loadingOpen) return 'cancel-loading';
  if (s.helpOpen) return 'close-help';
  if (s.settingsOpen) return 'close-settings';
  // Fullscreen exit outranks staged navigation: Esc in fullscreen
  // always lands back in a window first (modals above still close
  // first, so a popup never strands the user either).
  if (s.isFullscreen) return 'exit-fullscreen';
  if (s.view === 'reader') {
    if (s.thumbDrawerOpen) return 'close-thumbs';
    return 'back-to-list';
  }
  if (s.view === 'library') {
    if (s.searchValue) return 'clear-search';
    if (s.multiSelection) return 'clear-selection';
    if (s.virtualArchive) return 'up-chapter';
    if (s.hasParent) return 'up-folder';
    // Drive/UNC root: one more Esc lands on the start screen
    // (recent folders) instead of doing nothing.
    if (s.atRoot) return 'up-start';
    return 'none';
  }
  return 'none';
}

/* ---------- multi-select + delete model (v2.0.0) ---------- */

/* Ids between anchor and target (inclusive) in displayed order.
   A missing anchor (list changed under the selection) degrades to
   just the target, like a fresh click. */
function selectionRangeIds(items, anchorId, targetId) {
  const ids = (items || []).map((i) => i && i.id);
  const a = ids.indexOf(anchorId);
  const b = ids.indexOf(targetId);
  if (b < 0) return [];
  if (a < 0) return [targetId];
  const [lo, hi] = a <= b ? [a, b] : [b, a];
  return ids.slice(lo, hi + 1);
}

/* nested-archive deletes the OUTER file (its path is the real
   file); rename stays excluded — renaming would silently rename
   the outer file, not the chapter inside it. */
const DELETABLE_KINDS = ['archive', 'folder', 'container', 'text', 'unsupported', 'photo', 'pdf', 'video', 'nested-archive', 'archive-chapter'];
function isDeletableKind(kind) { return DELETABLE_KINDS.includes(kind); }
function isRenamableKind(kind) { return kind !== 'nested-archive' && kind !== 'archive-chapter' && isDeletableKind(kind); }
function deleteDisplayName(item) {
  if (!item) return '';
  if ((item.kind === 'nested-archive' || item.kind === 'archive-chapter') && item.path) {
    return String(item.path).split(/[\\/]/).filter(Boolean).pop() || item.fileName || item.name || '';
  }
  return item.fileName || item.name || '';
}

/* Assemble the delete confirmation as i18n keys + params (the UI maps
   them through t()). plan is the backend plan_delete summary; when it
   is missing, fall back to the items' own sizes so the popup still
   says something true. */
function deleteConfirmModel(input = {}) {
  const items = input.items || [];
  const plan = input.plan || null;
  const permanent = !!input.permanent;
  const locale = input.locale || 'ko';
  const count = plan && Number.isFinite(plan.count) ? plan.count : items.length;
  const totalBytes = plan && Number.isFinite(plan.totalBytes)
    ? plan.totalBytes
    : items.reduce((sum, i) => sum + (Number(i && i.size) || 0), 0);
  const lines = [];
  if (items.length === 1) {
    const name = deleteDisplayName(items[0]);
    const size = formatBytes(totalBytes, locale);
    lines.push(size
      ? { key: 'delete.line.single', params: { name, size } }
      : { key: 'delete.line.singleNoSize', params: { name } });
  } else {
    const size = formatBytes(totalBytes, locale);
    lines.push(size
      ? { key: 'delete.line.count', params: { count, size } }
      : { key: 'delete.line.countNoSize', params: { count } });
  }
  if (items.some((i) => i && (i.kind === 'nested-archive' || i.kind === 'archive-chapter'))) {
    lines.push({ key: 'delete.line.nestedOuter', params: {} });
  }
  if (plan && plan.splitExtraCount > 0) {
    lines.push({ key: 'delete.line.split',
      params: { count: plan.splitExtraCount } });
  }
  if (plan && plan.folderCount > 0) {
    lines.push({ key: 'delete.line.folders', params: {
      folderCount: plan.folderCount,
      folderFileCount: plan.folderFileCount || 0,
      size: formatBytes(plan.folderBytes || 0, locale) || '0B',
    } });
    if (plan.folderCapped) lines.push({ key: 'delete.line.folderCapped', params: {} });
  }
  if (plan && plan.skippedCount > 0) {
    lines.push({ key: 'delete.line.skipped',
      params: { count: plan.skippedCount } });
  }
  /* Recycle-bin availability is predicted by the plan (NAS/UNC,
     network or removable volumes, over-long paths) so the FIRST
     popup already states what will happen: all-unavailable reads
     as a permanent delete, a mixed selection shows both counts,
     and one approval covers the whole thing. */
  const deletable = plan && Number.isFinite(plan.deletableCount)
    ? plan.deletableCount : items.length;
  const unavailable = permanent ? 0 : Math.min(deletable,
    Math.max(0, (plan && plan.recycleUnavailableCount) || 0));
  const recyclable = Math.max(0, deletable - unavailable);
  let titleKey = 'delete.title.recycle';
  let confirmKey = 'delete.confirm.recycle';
  let danger = false;
  if (permanent) {
    titleKey = 'delete.title.permanent';
    confirmKey = 'delete.confirm.permanent';
    danger = true;
    lines.push({ key: 'delete.line.permanentWarning', params: {} });
  } else if (unavailable > 0 && recyclable === 0) {
    titleKey = 'delete.title.permanent';
    confirmKey = 'delete.confirm.permanent';
    danger = true;
    lines.push({ key: 'delete.line.recycleUnavailableNote', params: {} });
    lines.push({ key: 'delete.line.permanentWarning', params: {} });
  } else if (unavailable > 0) {
    titleKey = 'delete.title.mixed';
    confirmKey = 'delete.confirm.mixed';
    danger = true;
    lines.push({ key: 'delete.line.mixed', params: {
      recycleCount: recyclable, permanentCount: unavailable,
    } });
    lines.push({ key: 'delete.line.permanentWarning', params: {} });
  } else {
    lines.push({ key: 'delete.line.recycleNote', params: {} });
  }
  return {
    titleKey,
    lines,
    confirmKey,
    danger,
    count,
    totalBytes,
    recyclableCount: permanent ? 0 : recyclable,
    permanentCount: permanent ? deletable : unavailable,
  };
}

/* Clipboard text -> one name per line (Excel-style paste fill).
   CRLF tolerated, trailing blank lines dropped, each line trimmed;
   inner blank lines stay (they surface as invalid rows). */
function pasteNames(text) {
  const lines = String(text || '').split(/\r\n|\r|\n/)
    .map((line) => line.trim());
  while (lines.length && lines[lines.length - 1] === '') lines.pop();
  return lines;
}
/* Total known size of a selection (folders may report no size). */
function selectionSize(items) {
  let bytes = 0;
  let unknown = 0;
  for (const item of items || []) {
    if (Number.isFinite(item && item.size)) bytes += item.size;
    else unknown += 1;
  }
  return { bytes, unknown };
}

/* ---------- rename model (v2.0.0) ---------- */

/* Split a filename into stem + extension. Compound archive
   extensions (.tar.gz) and split suffixes (.part1.rar, .7z.001)
   stay with the extension so pattern edits never break them.
   Folders have no extension: the whole name is the stem. */
function splitFileName(name, kind) {
  const s = String(name || '');
  if (kind === 'folder' || kind === 'container') return { stem: s, ext: '' };
  const lower = s.toLowerCase();
  for (const compound of ['.tar.gz', '.tar.xz', '.tar.bz2', '.tar.zst']) {
    if (lower.endsWith(compound) && s.length > compound.length) {
      return { stem: s.slice(0, -compound.length), ext: s.slice(-compound.length) };
    }
  }
  const part = s.match(/^(.*?)(\.part\d+\.[^.]+)$/i);
  if (part && part[1]) return { stem: part[1], ext: part[2] };
  const numeric = s.match(/^(.*?)(\.[^.]{2,4}\.\d{3})$/);
  if (numeric && numeric[1]) return { stem: numeric[1], ext: numeric[2] };
  const dot = s.lastIndexOf('.');
  if (dot > 0) return { stem: s.slice(0, dot), ext: s.slice(dot) };
  return { stem: s, ext: '' };
}

/* Windows filename rules (mirrors backend validate_new_name). */
function validateFileName(name) {
  const s = String(name || '');
  if (!s || [...s].length > 255) return 'empty';
  if (s.endsWith('.') || s.endsWith(' ')) return 'trailing';
  if ([...s].some((c) => c.codePointAt(0) < 0x20 || '<>:"/\\|?*'.includes(c))) {
    return 'forbidden';
  }
  const stem = s.split('.')[0].toUpperCase();
  if (/^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])$/.test(stem)) return 'reserved';
  return null;
}

/* Unify leading author-tag brackets: format 'bracket' [작가],
   'paren' (작가), 'corner' 【작가】, 'none' strips the tags. */
function unifyTagFormat(stem, format) {
  if (!format || format === 'keep') return stem;
  const { tags, title } = parseNameTags(stem);
  if (!tags.length) return stem;
  if (format === 'none') return title;
  const wrap = { bracket: ['[', ']'], paren: ['(', ')'], corner: ['【', '】'] }[format];
  if (!wrap) return stem;
  return `${tags.map((t) => `${wrap[0]}${t}${wrap[1]}`).join(' ')} ${title}`;
}

/* One pattern application. Order: tag unify -> find/replace ->
   prefix/suffix -> numbering. Operates on the stem unless
   includeExt, in which case the whole filename is edited and the
   extension can change. */
function applyRenamePattern(fileName, kind, opts = {}, index = 0) {
  const { stem, ext } = splitFileName(fileName, kind);
  let body = opts.includeExt ? String(fileName || '') : stem;
  if (!opts.includeExt) body = unifyTagFormat(body, opts.tagFormat);
  if (opts.find) body = body.split(opts.find).join(opts.replace || '');
  if (opts.prefix) body = opts.prefix + body;
  if (opts.suffix) body = body + opts.suffix;
  if (opts.numbering) {
    const start = Number.isFinite(opts.numberStart) ? opts.numberStart : 1;
    const pad = Math.min(10, Math.max(0, opts.numberPad || 0));
    const num = String(start + index).padStart(pad, '0');
    body = opts.numberPosition === 'prefix' ? `${num} ${body}` : `${body} ${num}`;
  }
  return opts.includeExt ? body : body + ext;
}

/* Preview rows for a batch: existingNames = every name currently in
   the folder (for conflict detection). Statuses: ok, unchanged,
   invalid, conflict (name taken by a non-batch item), duplicate
   (two batch rows aim at the same new name). Only ok rows apply. */
function renamePreview(items, opts = {}, existingNames = []) {
  const batchIds = new Set((items || []).map((i) => i.id));
  const taken = new Map();
  for (const entry of existingNames || []) {
    const name = typeof entry === 'string' ? entry : entry.name;
    const id = typeof entry === 'string' ? null : entry.id;
    if (name && !(id && batchIds.has(id))) taken.set(name.toLowerCase(), name);
  }
  const rows = (items || []).map((item, index) => {
    const oldName = item.fileName || item.name || '';
    const newName = opts.namesById && opts.namesById[item.id] !== undefined
      ? opts.namesById[item.id]
      : opts.singleName !== undefined && items.length === 1
        ? opts.singleName
        : applyRenamePattern(oldName, item.kind, opts, index);
    let status = 'ok';
    let reason = null;
    if (!isRenamableKind(item.kind)) { status = 'invalid'; reason = 'unsupported'; }
    else if (newName === oldName) status = 'unchanged';
    else if (validateFileName(newName)) {
      status = 'invalid';
      reason = validateFileName(newName);
    } else if (taken.has(newName.toLowerCase())) status = 'conflict';
    return { id: item.id, item, oldName, newName, status, reason };
  });
  // A batch item that stays put still owns its name.
  const staying = new Set(rows
    .filter((r) => r.status === 'unchanged')
    .map((r) => r.oldName.toLowerCase()));
  for (const row of rows) {
    if (row.status === 'ok' && staying.has(row.newName.toLowerCase())) {
      row.status = 'conflict';
    }
  }
  const targets = new Map();
  for (const row of rows) {
    if (row.status !== 'ok') continue;
    const key = row.newName.toLowerCase();
    targets.set(key, (targets.get(key) || 0) + 1);
  }
  for (const row of rows) {
    if (row.status === 'ok' && targets.get(row.newName.toLowerCase()) > 1) {
      row.status = 'duplicate';
    }
  }
  return rows;
}

/* Page-mode wheel accumulation (v2.5.0): one notch (~120px) is
   one page turn; a fast spin delivers many notches and must turn
   many pages, while touchpad trickle accumulates to a turn.
   Returns {steps, rest}: whole page turns to apply now (capped
   per event so one huge delta cannot fling through a book) and
   the leftover delta carried to the next event. Direction change
   drops the leftover instead of fighting it. */
function wheelPageSteps(accum, delta) {
  const NOTCH = 120;
  const MAX_STEPS = 5;
  let total = (Number.isFinite(accum) ? accum : 0) + (delta || 0);
  if (accum && delta && Math.sign(accum) !== Math.sign(delta)) total = delta;
  const steps = Math.max(-MAX_STEPS, Math.min(MAX_STEPS, Math.trunc(total / NOTCH)));
  return { steps, rest: total - steps * NOTCH };
}

/* Duplicate detection (v2.7.0), staged for performance: no file
   reads, so no hashing on a NAS. Same byte size AND same
   normalized stem (extension, copy suffixes like " (1)" /
   " - 복사본", case and spacing ignored) counts as a duplicate
   group. Size alone is too weak (different books share sizes),
   name alone is too weak (re-rips differ). Returns a Map of
   item id -> {count, keepId}; keepId is the first in the order
   given (callers pass display order), the one "select
   duplicates" leaves unselected. Archive chapters are excluded:
   a chapter's size is a slice of its parent archive, not a file
   size, so same-stem chapters of different archives would group
   on coincidental slice sizes. */
function duplicateStem(name) {
  let stem = String(name || '').replace(/\.[^.]+$/, '');
  stem = stem.replace(/\s*[-–—]\s*(복사본|copy)(\s*\(\d+\))?$/i, '');
  stem = stem.replace(/\s*\(\d+\)$/, '');
  return stem.toLowerCase().replace(/\s+/g, ' ').trim();
}
function duplicateGroups(items) {
  const byKey = new Map();
  for (const item of items || []) {
    if (!item || !(item.size > 0)) continue;
    if (item.kind === 'archive-chapter') continue;
    const stem = duplicateStem(item.fileName || item.name);
    if (!stem) continue;
    const key = `${item.size}\0${stem}`;
    if (!byKey.has(key)) byKey.set(key, []);
    byKey.get(key).push(item);
  }
  const out = new Map();
  for (const group of byKey.values()) {
    if (group.length < 2) continue;
    for (const item of group) {
      out.set(item.id, { count: group.length, keepId: group[0].id });
    }
  }
  return out;
}

/* Background theme (v2.7.6): the user picks any background color,
   so text/panel/glass colors are derived from its WCAG relative
   luminance instead of assuming a dark backdrop. The candidate
   with the higher contrast ratio wins for primary text; the dim
   candidate is chosen to stay >= 4.5:1 on the picked background.
   Glass/background transparency are percentages (0 = opaque). */
function parseHexColor(value) {
  const m = /^#([0-9a-f]{6})$/i.exec(String(value || ''));
  if (!m) return null;
  const n = parseInt(m[1], 16);
  return { r: (n >> 16) & 255, g: (n >> 8) & 255, b: n & 255 };
}
function relativeLuminance({ r, g, b }) {
  const lin = (c) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}
function contrastRatio(a, b) {
  const la = relativeLuminance(a);
  const lb = relativeLuminance(b);
  const [hi, lo] = la >= lb ? [la, lb] : [lb, la];
  return (hi + 0.05) / (lo + 0.05);
}
function clampPct(value, fallback, max) {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(0, n));
}
function themeForBackground(background, glassTransparency, backgroundTransparency) {
  const bg = parseHexColor(background) || { r: 17, g: 17, b: 17 };
  const darkText = { r: 23, g: 25, b: 31 };
  const lightText = { r: 240, g: 240, b: 240 };
  // Side by pure black/white contrast: on mid-tones the soft
  // candidates can pick the side that can never reach 4.5:1.
  const light = contrastRatio(bg, { r: 0, g: 0, b: 0 })
    >= contrastRatio(bg, { r: 255, g: 255, b: 255 });
  /* Alpha floors (v2.8.5): glass floats over arbitrary pages,
     including white ones. Below ~0.72 the dark glass over a
     white page composites to a mid gray and light text drops
     under 4.5:1, whatever the background theme says. The
     transparency setting still moves within the safe range. */
  const glassAlpha = Math.max(0.72,
    1 - clampPct(glassTransparency, 45, 80) / 100);
  const bgAlpha = 1 - clampPct(backgroundTransparency, 0, 80) / 100;
  const strongAlpha = Math.min(0.98, Math.max(0.92, glassAlpha + 0.39));
  const panelAlpha = 0.97; // settings panel: text behind must not show through
  const rgba = ({ r, g, b }, a) => `rgba(${r}, ${g}, ${b}, ${a.toFixed(3)})`;
  const ink = light ? '0, 0, 0' : '255, 255, 255';
  // Primary text: soften toward the background only while the
  // contrast stays >= 4.5:1; on mid-tone backgrounds even the
  // soft candidates fall short, so push toward pure black/white.
  let primary = light ? darkText : lightText;
  if (contrastRatio(bg, primary) < 4.5) {
    const extreme = light ? { r: 0, g: 0, b: 0 } : { r: 255, g: 255, b: 255 };
    for (let t = 0.2; t <= 1; t += 0.2) {
      primary = {
        r: Math.round(primary.r + (extreme.r - primary.r) * t),
        g: Math.round(primary.g + (extreme.g - primary.g) * t),
        b: Math.round(primary.b + (extreme.b - primary.b) * t),
      };
      if (contrastRatio(bg, primary) >= 4.5) break;
    }
  }
  // Dim text: blend the primary toward the background as far as
  // possible while keeping >= 4.5:1 (mid-tone backgrounds leave
  // almost no room, so this converges to the primary there).
  let dim = primary;
  for (let t = 0.45; t >= 0; t -= 0.05) {
    const cand = {
      r: Math.round(primary.r + (bg.r - primary.r) * t),
      g: Math.round(primary.g + (bg.g - primary.g) * t),
      b: Math.round(primary.b + (bg.b - primary.b) * t),
    };
    if (contrastRatio(bg, cand) >= 4.5) { dim = cand; break; }
  }
  const hex = ({ r, g, b }) => `#${[r, g, b]
    .map((c) => c.toString(16).padStart(2, '0')).join('')}`;
  const glassBase = light ? { r: 248, g: 249, b: 252 } : { r: 34, g: 38, b: 50 };
  const strongBase = light ? { r: 250, g: 250, b: 252 } : { r: 28, g: 28, b: 36 };
  return {
    light,
    vars: {
      '--bg-rgb': `${bg.r}, ${bg.g}, ${bg.b}`,
      '--bg-alpha': bgAlpha.toFixed(3),
      '--text': hex(primary),
      '--dim': hex(dim),
      '--accent': light ? '#0b63c7' : '#4da3ff',
      // Filled primary surfaces: white text on this must stay
      // >= 4.5:1 on both light and dark glass (v2.8.4: the old
      // fixed accent washed out on white backgrounds).
      '--accent-strong': light ? '#0b5cad' : '#1b74d1',
      '--on-accent': '#ffffff',
      // Rating stars: inactive stars must read on light glass too.
      '--star-off': light ? 'rgba(23, 25, 31, 0.38)' : 'rgba(255, 255, 255, 0.38)',
      '--star-on': light ? '#b77900' : '#ffd75e',
      '--star-hover': light ? '#8a5a00' : '#ffe9a3',
      '--pick-on': light ? '#146c2e' : 'rgba(18, 110, 60, 0.92)',
      '--reject-on': light ? '#b3261e' : 'rgba(160, 40, 40, 0.92)',
      '--border': `rgba(${ink}, ${light ? 0.16 : 0.12})`,
      '--panel': rgba(strongBase, 0.92),
      '--panel-solid': light ? '#f4f5f7' : '#1c1c20',
      '--glass': rgba(glassBase, glassAlpha),
      '--glass-strong': rgba(strongBase, strongAlpha),
      '--glass-panel': rgba(strongBase, panelAlpha),
      // Semantic colors as theme vars (were hardcoded bright
      // values that washed out / clashed on light glass).
      '--danger': light ? '#b3261e' : '#ff8a80',
      '--danger-strong': light ? '#b3261e' : '#c62828',
      '--on-danger': '#ffffff',
      '--warn': light ? '#8a5a00' : '#ffd54f',
      '--badge-bg': light ? 'rgba(255, 255, 255, 0.88)' : 'rgba(0, 0, 0, 0.62)',
      '--badge-text': light ? '#17191f' : '#f0f0f0',
      '--pick-text': light ? '#146c2e' : '#7ee787',
      '--reject-text': light ? '#b3261e' : '#ff7b72',
      '--raw-badge-bg': light ? 'rgba(11, 92, 173, 0.92)' : 'rgba(20, 60, 140, 0.85)',
      '--raw-badge-text': '#ffffff',
      '--dup-badge-bg': light ? 'rgba(146, 64, 14, 0.92)' : 'rgba(180, 83, 9, 0.88)',
      '--dup-badge-text': '#ffffff',
      '--glass-border': `rgba(${ink}, ${light ? 0.14 : 0.14})`,
      '--glass-sheen': light
        ? 'linear-gradient(180deg, rgba(255, 255, 255, 0.45), rgba(255, 255, 255, 0.08))'
        : 'linear-gradient(180deg, rgba(255, 255, 255, 0.10), rgba(255, 255, 255, 0.02))',
      '--glass-shadow': light
        ? '0 12px 40px rgba(31, 41, 55, 0.18), 0 2px 8px rgba(31, 41, 55, 0.12)'
        : '0 12px 40px rgba(0, 0, 0, 0.45), 0 2px 8px rgba(0, 0, 0, 0.3)',
      '--hover': `rgba(${ink}, ${light ? 0.07 : 0.08})`,
      '--hover-strong': `rgba(${ink}, ${light ? 0.12 : 0.16})`,
      '--surface-soft': `rgba(${ink}, ${light ? 0.05 : 0.06})`,
      '--cover-placeholder': light ? '#e3e6ec' : '#26262c',
      '--bg-glow-1': `rgba(77, 163, 255, ${(0.14 * bgAlpha).toFixed(3)})`,
      '--bg-glow-2': `rgba(120, 90, 255, ${(0.10 * bgAlpha).toFixed(3)})`,
    },
  };
}

const ComicCore = {
  naturalCompare, parseNameTags, itemTags, itemTitle, itemDisplayName,
  fileNameSortCompare, titleSortCompare, authorSortCompare,
  LIBRARY_BASES, LIBRARY_ORDERS, normalizeBasis, normalizeOrder,
  basisOrderFromLegacySort, itemBasisKey, basisCompare, libraryCompare,
  orderSiblings,
  searchHaystack, searchPlaceholder,
  INDEX_GROUPS, HANGUL_INITIALS, indexGroupForKey, buildIndexSections,
  indexGroupsForLocale, indexGroupOrder, formatBytes, formatMtime,
  itemMetaLabel, visiblePages, passwordErrorKind, metadataLabel,
  BOOK_OVERRIDE_GROUPS, BOOK_OVERRIDE_KEYS, resolveBookSettings,
  bookOverrideGroupsActive, withoutBookOverrideGroup,
  imageFilterCss, gammaTableValues, trimBounds,
  parseCubeLut, applyLutRgb, lutPresetData, LUT_PRESET_IDS,
  lutFileName, normalizeLutState,
  turnDeltaForSide, boundaryAction, escapeAction, selectionRangeIds,
  DELETABLE_KINDS, isDeletableKind, isRenamableKind, deleteDisplayName, deleteConfirmModel,
  splitFileName, validateFileName, unifyTagFormat,
  applyRenamePattern, renamePreview, pasteNames, selectionSize,
  wheelPageSteps, duplicateStem, duplicateGroups,
  parseHexColor, relativeLuminance, contrastRatio, themeForBackground,
};
if (typeof window !== 'undefined') window.ComicCore = ComicCore;
if (typeof module !== 'undefined' && module.exports) module.exports = ComicCore;
