/* Library view basis/order + search matching. */
import { $, els, library, settings } from './state.js';
import { parseTagsEnabled } from './util.js';
import { cullMatches } from './culling.js';

export function libraryBasis() { return ComicCore.normalizeBasis(settings.libraryBasis); }
export function libraryOrder() { return ComicCore.normalizeOrder(settings.libraryOrder); }

/* Duplicates (v2.7.0): computed from the whole loaded list,
   cached until the item set changes. duplicatesOnly filters
   the list to grouped items; the badge reads duplicateInfoFor.
   Groups are computed in DISPLAY order (current basis/order), so
   keepId — the copy "select duplicates" leaves behind — is the
   first one the user actually sees, not the first scanned.
   Cache identity is the items array itself + its length + the
   sort axes: keying on path/length/scanning alone went stale
   when a rescan or delete+add landed on the same count with
   different files. In-place renames mutate names without
   touching the array, so rename calls invalidateDuplicateCache. */
let duplicatesOnly = false;
let dupCacheItems = null;
let dupCacheKey = '';
let dupCache = new Map();
export function setDuplicatesOnly(on) {
  duplicatesOnly = !!on;
  // Single source for the toggle's pressed state: every path that
  // resets the filter (folder open, start screen, chapter list)
  // goes through here, so the button can never desync from it.
  const btn = $('duplicatesOnlyBtn');
  if (btn) btn.setAttribute('aria-pressed', duplicatesOnly ? 'true' : 'false');
}
export function duplicatesOnlyOn() { return duplicatesOnly; }
export function invalidateDuplicateCache() {
  dupCacheItems = null;
  dupCacheKey = '';
}
export function duplicateMap() {
  const basis = libraryBasis();
  const order = libraryOrder();
  const parseTags = parseTagsEnabled();
  const key = `${library.items.length}|${basis}|${order}|${parseTags}`;
  if (library.items !== dupCacheItems || key !== dupCacheKey) {
    dupCacheItems = library.items;
    dupCacheKey = key;
    const displayOrder = [...library.items].sort((a, b) => ComicCore.libraryCompare(
      a, b, basis, order, parseTags));
    dupCache = ComicCore.duplicateGroups(displayOrder);
  }
  return dupCache;
}
export function duplicateInfoFor(item) {
  return item ? duplicateMap().get(item.id) || null : null;
}
/* Haystack cache: building the search string re-parses the
   bracket tags of every item, so a 20k folder paid that per
   keystroke (and again on scan-done / chunk flush). Keyed by the
   item object itself (WeakMap: entries die with the item, no
   bound to manage); the stored identity fields catch the one
   in-place mutation path, rename (name/fileName/title/tags all
   reassigned there). */
const haystackCache = new WeakMap();
function cachedHaystack(item, basis, parseTags) {
  if (!item || typeof item !== 'object') {
    return ComicCore.searchHaystack(item, basis, parseTags);
  }
  const hit = haystackCache.get(item);
  if (hit && hit.basis === basis && hit.parseTags === parseTags
      && hit.name === item.name && hit.fileName === item.fileName
      && hit.title === item.title && hit.tags === item.tags
      && hit.metadata === item.metadata) {
    return hit.haystack;
  }
  const haystack = ComicCore.searchHaystack(item, basis, parseTags);
  haystackCache.set(item, {
    basis, parseTags, haystack,
    name: item.name, fileName: item.fileName, title: item.title,
    tags: item.tags, metadata: item.metadata,
  });
  return haystack;
}
/* One matcher per filter pass: query/basis/parseTags and the
   duplicate set are read once, not per item (the old per-item
   path rebuilt the duplicate-cache key string for every row). */
export function searchMatcher() {
  const query = els.search.value.trim().toLowerCase();
  const basis = libraryBasis();
  const parseTags = parseTagsEnabled();
  const dupes = duplicatesOnly ? duplicateMap() : null;
  return (item) => {
    if (!cullMatches(item)) return false;
    if (dupes && !dupes.has(item.id)) return false;
    return !query || cachedHaystack(item, basis, parseTags).includes(query);
  };
}
export function sortedItems() {
  const parseTags = parseTagsEnabled();
  const basis = libraryBasis();
  const items = library.items.filter(searchMatcher());
  return [...items].sort((a, b) => ComicCore.libraryCompare(
    a, b, basis, libraryOrder(), parseTags));
}
export function matchesSearch(item, matcher = searchMatcher()) {
  return matcher(item);
}
