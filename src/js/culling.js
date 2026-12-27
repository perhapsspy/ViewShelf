/* Photo culling + plugins (v2.8.0): ratings/flags (XMP sidecar +
   DB via backend), filter chips, compare view, EXIF overlay,
   histogram, plugin notice bar + in-app download.
   Network happens only from the download button click. */
// <imports>
import { t } from './i18n.js';
import {
  $, els, hooks, library, multiSelectedIds, reader, settings, view,
} from './state.js';
import { toast } from './util.js';
import {
  hidePluginNotice, initConvertProgress, initPluginProgress,
  initUpdateUi, isRawSource, maybeShowConvertNotice,
  maybeShowRawNotice, refreshPluginStatus, runConvert,
  showPluginNotice, syncConvertMenuBtn, syncNoticeLifecycle,
} from './plugin-notice.js';
export {
  downloadPlugin, hidePluginNotice, initConvertProgress,
  initPluginProgress, initUpdateUi, isRawSource,
  maybeShowConvertNotice, noticeBusyForTest, pluginInstalled,
  refreshPluginStatus, runConvert, showPluginNotice,
  syncConvertMenuBtn, syncNoticeLifecycle,
} from './plugin-notice.js';
// </imports>

/* ---------- marks ---------- */
const marks = new Map(); // path -> {rating, flag}
/* Rating is always 0..5 here; reject lives only in the flag.
   A legacy/XMP Rating -1 normalizes to rating 0 + reject. */
export function normalizeMark(rating, flag) {
  const r = Number(rating) || 0;
  return {
    rating: Math.min(5, Math.max(0, r)),
    flag: flag === 'pick' || flag === 'reject' ? flag
      : r < 0 ? 'reject' : '',
  };
}
export function markFor(path) {
  return marks.get(path) || { rating: 0, flag: '' };
}
export function itemMark(item) {
  if (!item) return { rating: 0, flag: '' };
  const known = marks.get(item.path);
  if (known) return known;
  return normalizeMark(item.rating, item.flag);
}
export function seedMarksFromItems(items) {
  for (const item of items || []) {
    if (item.kind === 'photo' && (item.rating || item.flag)) {
      marks.set(item.path, normalizeMark(item.rating, item.flag));
    }
  }
}
export async function loadMarksForPaths(paths) {
  const wanted = [...new Set((paths || []).filter((p) => p && !marks.has(p)))];
  if (!wanted.length || !window.viewer.getPhotoMarks) return;
  try {
    const got = await window.viewer.getPhotoMarks(wanted);
    for (const [path, mark] of Object.entries(got || {})) {
      marks.set(path, normalizeMark(mark.rating, mark.flag));
    }
  } catch { /* marks are best-effort */ }
}

export function starText(rating) {
  return rating > 0 ? '★'.repeat(rating) : '';
}
export function markBadgeText(mark) {
  if (mark.flag === 'pick') return `⚑${starText(mark.rating)}`;
  if (mark.flag === 'reject') return '✕';
  return starText(mark.rating);
}

/* Apply a rating/flag to photo items (library) or paths (reader).
   rating null keeps rating; flag null keeps flag. */
export async function applyMark(targets, { rating = null, flag = null } = {}) {
  const list = (targets || []).filter(Boolean);
  if (!list.length) return;
  let xmpFailed = false;
  for (const target of list) {
    const path = typeof target === 'string' ? target : target.path;
    const cur = typeof target === 'string' ? markFor(path) : itemMark(target);
    const next = normalizeMark(
      rating === null ? cur.rating : rating,
      flag === null ? cur.flag : flag);
    marks.set(path, next);
    if (typeof target !== 'string') {
      target.rating = next.rating;
      target.flag = next.flag;
    }
    try {
      const res = await window.viewer.setPhotoMark(
        path, next.rating, next.flag, settings.cullWriteXmp !== false,
        flag !== null);
      if (res && res.xmpOk === false) xmpFailed = true;
    } catch { xmpFailed = true; }
  }
  if (xmpFailed && settings.cullWriteXmp !== false) {
    toast(t('cull.xmpFailed'));
  }
  refreshMarkBadges();
  syncFilterChips();
  syncReaderMark();
  syncReaderCullBar();
}
export function refreshMarkBadges() {
  for (const el of els.grid.children || []) {
    if (!el._item || el._item.kind !== 'photo') continue;
    const cover = el.querySelector('.cover');
    if (!cover) continue;
    let badge = cover.querySelector('.mark-badge');
    const text = markBadgeText(itemMark(el._item));
    if (!text) {
      if (badge) badge.remove();
      continue;
    }
    if (!badge) {
      badge = document.createElement('span');
      badge.className = 'mark-badge';
      cover.appendChild(badge);
    }
    badge.textContent = text;
    badge.classList.toggle('reject', itemMark(el._item).flag === 'reject');
    badge.classList.toggle('pick', itemMark(el._item).flag === 'pick');
  }
}

/* ---------- filter chips ---------- */
let cullFilter = 'all'; // all|pick|reject|unrated|rated3|rated4|rated5
export function cullFilterValue() { return cullFilter; }
/* Entering a list resets the filter (v2.8.5): a pick/reject
   filter from a photo folder must not hide every item of the
   next, non-photo list, where the chips are not even shown. */
export function resetCullFilter() {
  if (cullFilter !== 'all') cullFilter = 'all';
  syncFilterChips();
}
export function setCullFilter(value) {
  cullFilter = value;
  syncFilterChips();
  if (hooks.rerenderLibrary) hooks.rerenderLibrary();
}
export function cullMatches(item) {
  if (cullFilter === 'all') return true;
  if (!item || item.kind !== 'photo') return false;
  const mark = itemMark(item);
  switch (cullFilter) {
    case 'pick': return mark.flag === 'pick';
    case 'reject': return mark.flag === 'reject';
    case 'unrated': return !mark.rating && !mark.flag;
    case 'rated3': return mark.rating >= 3;
    case 'rated4': return mark.rating >= 4;
    case 'rated5': return mark.rating >= 5;
    default: return true;
  }
}
const FILTERS = [
  ['all', 'cull.filterAll'], ['pick', 'cull.pick'],
  ['reject', 'cull.reject'], ['unrated', 'cull.unrated'],
  ['rated3', 'cull.rated3'], ['rated4', 'cull.rated4'],
  ['rated5', 'cull.rated5'],
];
export function syncFilterChips() {
  const row = $('filterChips');
  if (!row) return;
  const hasPhotos = library.items.some((i) => i.kind === 'photo');
  const bar = $('cullBar');
  if (bar) {
    bar.classList.toggle('hidden', !hasPhotos || view !== 'library');
    // Measured height (it wraps on narrow windows) so the grid
    // top padding reserves exactly the bar, never under it.
    if (hasPhotos && view === 'library' && bar.offsetHeight) {
      document.documentElement.style.setProperty(
        '--cull-bar-h', `${bar.offsetHeight}px`);
    }
    if (window.ResizeObserver && !bar._ro) {
      bar._ro = new ResizeObserver(() => {
        if (bar.offsetHeight) {
          document.documentElement.style.setProperty(
            '--cull-bar-h', `${bar.offsetHeight}px`);
        }
      });
      bar._ro.observe(bar);
    }
  }
  syncCullCompareBtn();
  if (!hasPhotos) {
    if (cullFilter !== 'all') cullFilter = 'all';
    return;
  }
  if (!row.children.length) {
    for (const [value, key] of FILTERS) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'filter-chip';
      btn.dataset.filter = value;
      btn.dataset.i18nKey = key;
      btn.addEventListener('click', () => setCullFilter(value));
      row.appendChild(btn);
    }
    const rejectBtn = document.createElement('button');
    rejectBtn.type = 'button';
    rejectBtn.className = 'filter-chip danger';
    rejectBtn.id = 'rejectDeleteBtn';
    rejectBtn.addEventListener('click', deleteRejects);
    row.appendChild(rejectBtn);
  }
  for (const btn of row.querySelectorAll('.filter-chip[data-filter]')) {
    btn.textContent = t(btn.dataset.i18nKey);
    btn.classList.toggle('active', btn.dataset.filter === cullFilter);
    btn.setAttribute('aria-pressed',
      btn.dataset.filter === cullFilter ? 'true' : 'false');
  }
  const rejectCount = library.items.filter(
    (i) => i.kind === 'photo' && itemMark(i).flag === 'reject').length;
  const rejectBtn = $('rejectDeleteBtn');
  if (rejectBtn) {
    rejectBtn.textContent = t('cull.deleteRejects', { n: rejectCount });
    rejectBtn.classList.toggle('hidden', rejectCount === 0);
  }
}
async function deleteRejects() {
  const rejects = library.items.filter(
    (i) => i.kind === 'photo' && itemMark(i).flag === 'reject');
  if (!rejects.length) return;
  if (hooks.requestDelete) {
    await hooks.requestDelete(rejects, false, 'library');
  }
}

/* ---------- context menu entries ---------- */
export function cullMenuEntries(targets) {
  const photos = (targets || []).filter((i) => i.kind === 'photo');
  if (!photos.length) return [];
  const entries = [];
  for (let n = 5; n >= 1; n -= 1) {
    entries.push({
      label: `${'★'.repeat(n)} ${t('cull.rate', { n })}`,
      action: () => applyMark(photos, { rating: n }),
    });
  }
  entries.push(
    { label: t('cull.rateClear'), action: () => applyMark(photos, { rating: 0 }) },
    { label: `⚑ ${t('cull.pick')}`, action: () => applyMark(photos, { flag: 'pick' }) },
    { label: `✕ ${t('cull.reject')}`, action: () => applyMark(photos, { flag: 'reject' }) },
    { label: t('cull.flagClear'), action: () => applyMark(photos, { flag: '' }) },
  );
  if (photos.length >= 2 && photos.length <= 4) {
    entries.push({
      label: t('cull.compare'),
      action: () => openCompare(photos),
    });
  }
  return entries;
}


/* ---------- reader mark / EXIF / histogram ---------- */
export function currentPhotoSource() {
  if (!reader || !reader.photoBook) return null;
  const page = reader.pages[reader.page];
  return page && page.source ? page.source : null;
}
export function syncReaderMark() {
  const el = $('readerMark');
  if (!el) return;
  const source = currentPhotoSource();
  if (!source) {
    el.classList.add('hidden');
    return;
  }
  const text = markBadgeText(markFor(source));
  el.textContent = text;
  el.classList.toggle('hidden', !text);
}
let exifCachePath = null;
let exifCacheValue = null;
export async function currentExif() {
  const source = currentPhotoSource();
  if (!source) return null;
  if (exifCachePath === source) return exifCacheValue;
  exifCachePath = source;
  exifCacheValue = null;
  try {
    exifCacheValue = await window.viewer.getExif(source);
  } catch { exifCacheValue = null; }
  return exifCacheValue;
}
export async function syncExifOverlay() {
  const el = $('exifOverlay');
  if (!el) return;
  if (!settings.exifOverlay || !currentPhotoSource()) {
    el.classList.add('hidden');
    return;
  }
  const exif = await currentExif();
  if (!settings.exifOverlay || !currentPhotoSource()) return;
  if (exif && exif.summary) {
    el.textContent = exif.summary;
    el.classList.remove('hidden');
  } else {
    el.classList.add('hidden');
  }
}
export function syncHistogram() {
  const canvas = $('histogramCanvas');
  if (!canvas) return;
  if (!settings.histogram || view !== 'reader' || !reader || reader.textBook) {
    canvas.classList.add('hidden');
    return;
  }
  const img = els.bookStage.querySelector('img.page-img, img');
  if (!img || !img.naturalWidth) {
    canvas.classList.add('hidden');
    return;
  }
  try {
    const w = 160;
    const h = Math.max(1, Math.round(160 * img.naturalHeight / img.naturalWidth));
    const off = document.createElement('canvas');
    off.width = w;
    off.height = Math.min(h, 160);
    const ctx = off.getContext('2d', { willReadFrequently: true });
    ctx.drawImage(img, 0, 0, off.width, off.height);
    const data = ctx.getImageData(0, 0, off.width, off.height).data;
    const bins = new Array(64).fill(0);
    for (let i = 0; i < data.length; i += 16) {
      const lum = (data[i] * 0.299 + data[i + 1] * 0.587 + data[i + 2] * 0.114) / 255;
      bins[Math.min(63, Math.floor(lum * 64))] += 1;
    }
    const max = Math.max(...bins, 1);
    canvas.width = 192;
    canvas.height = 64;
    const c = canvas.getContext('2d');
    c.clearRect(0, 0, 192, 64);
    c.fillStyle = 'rgba(255,255,255,0.75)';
    bins.forEach((n, i) => {
      const bh = Math.max(1, Math.round((n / max) * 60));
      c.fillRect(i * 3, 64 - bh, 2, bh);
    });
    canvas.classList.remove('hidden');
  } catch {
    canvas.classList.add('hidden');
  }
}
export function syncReaderPhotoUi() {
  syncNoticeLifecycle();
  syncConvertMenuBtn();
  syncReaderMark();
  syncReaderCullBar();
  syncExifOverlay();
  syncHistogram();
  maybeShowRawNotice();
}
/* Reader rating bar (v2.8.1): always visible while a photo is
   open, so rating/pick/reject/compare and the RAW preview state
   are discoverable without shortcuts or context menus. */
export function syncReaderCullBar() {
  const bar = $('readerCullBar');
  if (!bar) return;
  const source = currentPhotoSource();
  const show = !!source && view === 'reader';
  bar.classList.toggle('hidden', !show);
  for (const el of document.querySelectorAll('[data-cull-menu]')) {
    el.classList.toggle('hidden', !show);
  }
  if (!show) return;
  const mark = markFor(source);
  for (const btn of bar.querySelectorAll('.cull-star')) {
    const n = Number(btn.dataset.rate);
    btn.classList.toggle('active', mark.rating >= n && mark.rating > 0);
    btn.setAttribute('aria-pressed', mark.rating === n ? 'true' : 'false');
  }
  const pick = $('readerPickBtn');
  if (pick) pick.classList.toggle('active', mark.flag === 'pick');
  const reject = $('readerRejectBtn');
  if (reject) reject.classList.toggle('active', mark.flag === 'reject');
  const page = reader.pages[reader.page];
  const isRaw = !!(page && page.raw && isRawSource(page.source));
  const badge = $('rawStateBadge');
  if (badge) {
    badge.classList.toggle('hidden', !isRaw);
    if (isRaw) {
      badge.textContent = reader.rawPluginInstalled
        ? t('cull.rawDevelopedBadge') : t('cull.rawPreviewBadge');
      badge.classList.toggle('developed', !!reader.rawPluginInstalled);
    }
  }
  const develop = $('rawDevelopBtn');
  if (develop) {
    develop.classList.toggle('hidden', !isRaw || !!reader.rawPluginInstalled);
  }
}
export function syncCullCompareBtn() {
  const btn = $('cullCompareBtn');
  if (!btn) return;
  const n = library.items.filter(
    (i) => multiSelectedIds.has(i.id) && i.kind === 'photo').length;
  btn.disabled = n < 2 || n > 4;
  btn.title = n >= 2 && n <= 4
    ? t('cull.compare') : t('cull.compareNeed');
  const hint = $('cullCompareHint');
  if (hint) {
    hint.textContent = n >= 2 && n <= 4
      ? t('cull.compareReady', { n }) : t('cull.comparePickHint');
  }
}
function selectedPhotos() {
  return library.items.filter(
    (i) => multiSelectedIds.has(i.id) && i.kind === 'photo');
}
function compareFromReader() {
  if (!reader || !reader.photoBook) return;
  const pages = reader.pages || [];
  const items = [];
  for (let k = 0; k < pages.length && items.length < 2; k += 1) {
    const page = pages[(reader.page + k) % pages.length];
    if (page && page.source) {
      items.push({ kind: 'photo', path: page.source, fileName: page.name });
    }
  }
  openCompare(items);
}

/* ---------- rating keys ---------- */
export async function rateCurrentPhoto(action) {
  const source = currentPhotoSource();
  if (!source) return false;
  await loadMarksForPaths([source]);
  if (action.flag !== undefined) {
    const cur = markFor(source);
    const flag = cur.flag === action.flag ? '' : action.flag;
    await applyMark([source], { flag });
  } else {
    await applyMark([source], { rating: action.rating });
  }
  if (settings.cullAutoAdvance !== false && hooks.nextPage) {
    hooks.nextPage();
  }
  return true;
}
export async function rateSelectedPhotos(action) {
  const selected = library.items.filter(
    (i) => multiSelectedIds.has(i.id) && i.kind === 'photo');
  const targets = selected.length ? selected
    : library.items.filter((i) => i.kind === 'photo'
      && i.id === (document.activeElement
        && document.activeElement._item
        && document.activeElement._item.id));
  if (!targets.length) return false;
  if (action.flag !== undefined) {
    await applyMark(targets, { flag: action.flag });
  } else {
    await applyMark(targets, { rating: action.rating });
  }
  return true;
}

/* ---------- compare view ---------- */
let compareState = null;
export function isCompareOpen() { return !!compareState; }
export async function openCompare(items) {
  const photos = (items || []).filter((i) => i.kind === 'photo').slice(0, 4);
  if (photos.length < 2) {
    toast(t('cull.compareNeed'));
    return;
  }
  const overlay = $('compareOverlay');
  if (!overlay) return;
  compareState = { items: photos, zoom: 1, panX: 0, panY: 0, focus: 0 };
  overlay.classList.remove('hidden');
  overlay.replaceChildren();
  const bar = document.createElement('div');
  bar.className = 'compare-bar';
  const title = document.createElement('span');
  title.textContent = t('cull.compareTitle', { n: photos.length });
  const hint = document.createElement('span');
  hint.className = 'dim';
  hint.textContent = t('cull.compareHint');
  const actions = document.createElement('span');
  actions.className = 'compare-actions';
  for (let n = 1; n <= 5; n += 1) {
    const star = document.createElement('button');
    star.className = 'cull-star';
    star.dataset.rate = String(n);
    star.textContent = '★';
    star.title = t('cull.rate', { n });
    star.addEventListener('click', () => compareKey(String(n)));
    actions.appendChild(star);
  }
  const pick = document.createElement('button');
  pick.className = 'cull-flag-btn cull-icon-btn';
  pick.id = 'comparePickBtn';
  pick.textContent = '⚑';
  pick.title = t('cull.pick');
  pick.addEventListener('click', () => compareKey('p'));
  const reject = document.createElement('button');
  reject.className = 'cull-flag-btn cull-icon-btn';
  reject.id = 'compareRejectBtn';
  reject.textContent = '✕';
  reject.title = t('cull.reject');
  reject.addEventListener('click', () => compareKey('x'));
  actions.append(pick, reject);
  const zoomLabel = document.createElement('span');
  zoomLabel.className = 'compare-zoom dim';
  zoomLabel.id = 'compareZoomLabel';
  zoomLabel.textContent = '100%';
  const zoomReset = document.createElement('button');
  zoomReset.className = 'bar-btn';
  zoomReset.textContent = t('cull.compareZoomReset');
  zoomReset.addEventListener('click', () => {
    if (!compareState) return;
    compareState.zoom = 1;
    compareState.panX = 0;
    compareState.panY = 0;
    applyCompareTransform();
  });
  const close = document.createElement('button');
  close.className = 'bar-btn';
  close.textContent = `${t('common.close')} (Esc)`;
  close.title = t('common.close');
  close.addEventListener('click', closeCompare);
  bar.append(title, hint, actions, zoomLabel, zoomReset, close);
  const grid = document.createElement('div');
  grid.className = `compare-grid cols-${photos.length}`;
  overlay.append(bar, grid);
  photos.forEach((item, index) => {
    const cell = document.createElement('div');
    cell.className = 'compare-cell' + (index === 0 ? ' focused' : '');
    cell.dataset.index = String(index);
    const img = document.createElement('img');
    img.alt = '';
    img.draggable = false;
    const label = document.createElement('div');
    label.className = 'compare-label';
    const name = document.createElement('span');
    name.textContent = item.fileName || item.name;
    const badge = document.createElement('span');
    badge.className = 'compare-badge';
    badge.textContent = markBadgeText(itemMark(item));
    label.append(name, badge);
    const target = document.createElement('span');
    target.className = 'compare-target';
    target.textContent = t('cull.compareTarget');
    cell.append(img, target, label);
    cell.addEventListener('click', () => setCompareFocus(index));
    grid.appendChild(cell);
    window.viewer.getPhotoImage(item.path).then((res) => {
      if (res && res.ok && res.url) img.src = res.url;
      else if (res && res.ok && res.path) img.src = res.path;
    }).catch(() => {});
  });
  // Synchronized zoom/pan: wheel zooms all, drag pans all.
  grid.addEventListener('wheel', (e) => {
    e.preventDefault();
    if (!compareState) return;
    compareState.zoom = Math.min(8, Math.max(1,
      compareState.zoom * (e.deltaY < 0 ? 1.15 : 1 / 1.15)));
    if (compareState.zoom === 1) {
      compareState.panX = 0;
      compareState.panY = 0;
    }
    applyCompareTransform();
  }, { passive: false });
  let dragging = null;
  grid.addEventListener('pointerdown', (e) => {
    dragging = { x: e.clientX, y: e.clientY };
    grid.setPointerCapture(e.pointerId);
  });
  grid.addEventListener('pointermove', (e) => {
    if (!dragging || !compareState) return;
    compareState.panX += e.clientX - dragging.x;
    compareState.panY += e.clientY - dragging.y;
    dragging = { x: e.clientX, y: e.clientY };
    applyCompareTransform();
  });
  grid.addEventListener('pointerup', () => { dragging = null; });
  compareState.returnFocus = document.activeElement;
  overlay.focus();
  syncCompareActions();
}
function applyCompareTransform() {
  if (!compareState) return;
  const { zoom, panX, panY } = compareState;
  const zoomLabel = $('compareZoomLabel');
  if (zoomLabel) zoomLabel.textContent = `${Math.round(zoom * 100)}%`;
  for (const img of $('compareOverlay').querySelectorAll('.compare-cell img')) {
    img.style.transform = `translate(${panX}px, ${panY}px) scale(${zoom})`;
  }
}
function setCompareFocus(index) {
  if (!compareState) return;
  compareState.focus = index;
  $('compareOverlay').querySelectorAll('.compare-cell').forEach((cell, i) => {
    cell.classList.toggle('focused', i === index);
  });
  syncCompareActions();
}
function syncCompareActions() {
  if (!compareState) return;
  const item = compareState.items[compareState.focus];
  const mark = itemMark(item);
  const overlay = $('compareOverlay');
  for (const btn of overlay.querySelectorAll('.compare-actions .cull-star')) {
    btn.classList.toggle('active',
      mark.rating >= Number(btn.dataset.rate) && mark.rating > 0);
  }
  const pick = $('comparePickBtn');
  if (pick) pick.classList.toggle('active', mark.flag === 'pick');
  const reject = $('compareRejectBtn');
  if (reject) reject.classList.toggle('active', mark.flag === 'reject');
}
export function closeCompare() {
  const returnFocus = compareState && compareState.returnFocus;
  compareState = null;
  const overlay = $('compareOverlay');
  if (overlay) {
    overlay.classList.add('hidden');
    overlay.replaceChildren();
  }
  refreshMarkBadges();
  syncReaderCullBar();
  if (returnFocus && returnFocus.focus) returnFocus.focus();
}
export async function compareKey(key) {
  if (!compareState) return false;
  const item = compareState.items[compareState.focus];
  if (/^[0-5]$/.test(key)) {
    await applyMark([item], { rating: Number(key) });
  } else if (key.toLowerCase() === 'p') {
    await applyMark([item], { flag: 'pick' });
  } else if (key.toLowerCase() === 'x') {
    await applyMark([item], { flag: 'reject' });
  } else if (key === 'Tab' || key === 'ArrowRight' || key === 'ArrowDown') {
    setCompareFocus((compareState.focus + 1) % compareState.items.length);
  } else if (key === 'ArrowLeft' || key === 'ArrowUp') {
    const n = compareState.items.length;
    setCompareFocus((compareState.focus + n - 1) % n);
  } else {
    return false;
  }
  const cell = $('compareOverlay').querySelectorAll('.compare-cell')[compareState.focus];
  if (cell) {
    cell.querySelector('.compare-badge').textContent = markBadgeText(itemMark(item));
  }
  syncCompareActions();
  return true;
}

/* Selection-bar bulk culling buttons (index.html). */
export function initCullSelectionButtons() {
  const cullCompare = $('cullCompareBtn');
  if (cullCompare) {
    cullCompare.addEventListener('click', () => openCompare(selectedPhotos()));
  }
  const readerBar = $('readerCullBar');
  if (readerBar) {
    for (const btn of readerBar.querySelectorAll('[data-rate]')) {
      btn.addEventListener('click', () => {
        rateCurrentPhoto({ rating: Number(btn.dataset.rate) });
      });
    }
    const pick = $('readerPickBtn');
    if (pick) pick.addEventListener('click', () => rateCurrentPhoto({ flag: 'pick' }));
    const reject = $('readerRejectBtn');
    if (reject) reject.addEventListener('click', () => rateCurrentPhoto({ flag: 'reject' }));
    const compare = $('readerCompareBtn');
    if (compare) compare.addEventListener('click', compareFromReader);
    const develop = $('rawDevelopBtn');
    if (develop) {
      develop.addEventListener('click', () => showPluginNotice('raw', { force: true }));
    }
  }
  const menuWire = (id, fn) => {
    const btn = $(id);
    if (btn) btn.addEventListener('click', fn);
  };
  menuWire('menuRate5Btn', () => rateCurrentPhoto({ rating: 5 }));
  menuWire('menuRate3Btn', () => rateCurrentPhoto({ rating: 3 }));
  menuWire('menuPickBtn', () => rateCurrentPhoto({ flag: 'pick' }));
  menuWire('menuRejectBtn', () => rateCurrentPhoto({ flag: 'reject' }));
  menuWire('menuCompareBtn', compareFromReader);
  menuWire('menuDevelopBtn', () => showPluginNotice('raw', { force: true }));
  menuWire('menuConvertBtn', () => runConvert());
  const wire = (id, fn) => {
    const btn = $(id);
    if (btn) btn.addEventListener('click', fn);
  };
  wire('selectionPickBtn', () => rateSelectedPhotos({ flag: 'pick' }));
  wire('selectionRejectBtn', () => rateSelectedPhotos({ flag: 'reject' }));
  wire('selectionCompareBtn', () => {
    const photos = library.items.filter(
      (i) => multiSelectedIds.has(i.id) && i.kind === 'photo');
    openCompare(photos);
  });
  for (let n = 0; n <= 5; n += 1) {
    wire(`selectionRate${n}Btn`, () => rateSelectedPhotos({ rating: n }));
  }
}

