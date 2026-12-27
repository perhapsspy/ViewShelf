/* Scroll mode: DOM-virtualized page column (v2.7.2).
   Only pages in the keep band (viewport ± 3 screens, max 48) have
   a DOM node at all; two spacer divs hold the height of everything
   outside the window so total scroll height never changes as
   windows swap. Inside the window, only pages near the viewport
   keep an img src (decoded bitmap); the rest hold their place
   with an explicit-height placeholder. Page tops are cached
   prefix sums (no offsetTop scans per scroll), and height
   corrections above the viewport are compensated so the page
   being read does not jump. */
// <imports>
import { t } from './i18n.js';
import { desiredVariant, dropPageUrl, ensurePages, pageBestUrl, pageSatisfies } from './pages.js';
import { syncPageUi } from './reader.js';
import { syncReaderPhotoUi } from './culling.js';
import { animateScrollTo, cancelScrollAnim } from './scroll.js';
import { els, reader, settings } from './state.js';
import { applyTrim, clearTrim } from './trim.js';
import { currentPageAt, heightCorrectionDelta, pageTops, poolRange, webtoonSpacers } from './virtual.js';
// </imports>

let poolGen = 0;
let pool = null; // {book, nodes:Map, heights, tops, keepStart, keepEnd,
// renderedStart, renderedEnd, topSpacer, bottomSpacer}

function columnWidth() {
  return Math.min(settings.webtoonWidth || 900,
    els.webtoonStage.clientWidth || settings.webtoonWidth || 900);
}
function estRatio() {
  return (reader && reader.sampleRatio) || 1.5;
}
function placeholderHeight(page) {
  const ratio = page.ratio || estRatio();
  let h = ratio * columnWidth();
  if (settings.noUpscale && page.naturalW) {
    h = Math.min(h, ratio * page.naturalW);
  }
  return Math.max(40, h);
}
function recomputeTops() {
  if (pool) pool.tops = pageTops(pool.heights, settings.webtoonGap || 0);
}
/* Keep spacer heights exact for the rendered window. Called after
   every height correction: a page above the window changing height
   moves topPad, and scrollTop compensation in setPageHeight moves
   by the same delta, so the content in view stays put. */
function syncSpacers() {
  if (!pool || pool.renderedEnd < pool.renderedStart) return;
  const stage = els.webtoonStage;
  const gap = settings.webtoonGap || 0;
  const { topPad, bottomPad } = webtoonSpacers({
    tops: pool.tops, heights: pool.heights,
    start: pool.renderedStart, end: pool.renderedEnd, gap,
  });
  if (pool.renderedStart > 0) {
    pool.topSpacer.style.height = `${topPad}px`;
    if (pool.topSpacer.parentNode !== stage) {
      stage.insertBefore(pool.topSpacer, stage.children[0] || null);
    }
  } else if (pool.topSpacer.parentNode === stage) {
    pool.topSpacer.remove();
  }
  if (pool.renderedEnd < pool.heights.length - 1) {
    pool.bottomSpacer.style.height = `${bottomPad}px`;
    if (pool.bottomSpacer.parentNode !== stage) {
      stage.appendChild(pool.bottomSpacer);
    }
  } else if (pool.bottomSpacer.parentNode === stage) {
    pool.bottomSpacer.remove();
  }
}
/* Record a page's true display height. If the page sits entirely
   above the viewport, shift scrollTop by the delta so the content
   in view stays put (estimate -> true height corrections). */
function setPageHeight(index, h) {
  if (!pool || !(h > 0)) return;
  const old = pool.heights[index];
  if (Math.abs(old - h) < 0.5) { pool.heights[index] = h; recomputeTops(); syncSpacers(); return; }
  const top = pool.tops[index];
  pool.heights[index] = h;
  recomputeTops();
  els.webtoonStage.scrollTop += heightCorrectionDelta({
    top, oldH: old, newH: h, scrollTop: els.webtoonStage.scrollTop,
  });
  syncSpacers();
}
function setImgSrc(img, page, url) {
  if (img.getAttribute('src') && img.src === url) return;
  img.dataset.variant = page.urlVariant || '';
  img.src = url;
}
function releaseImg(index) {
  const img = pool.nodes.get(index);
  if (!img || !img.getAttribute('src')) return;
  const h = img.offsetHeight || pool.heights[index];
  img.removeAttribute('src');
  clearTrim(img);
  // Explicit-height placeholder: the released box must keep exactly
  // the recorded height or tops diverge from layout.
  img.style.height = `${h}px`;
  img.dataset.variant = '';
  setPageHeight(index, h);
}
function createPageImg(book, i) {
  const page = book.pages[i];
  const img = document.createElement('img');
  img.alt = page.failed ? t(page.tooLarge ? 'reader.pageTooLarge' : page.unsupported ? 'reader.pageUnsupportedFormat' : 'reader.pageFailed') : page.name;
  img.draggable = false;
  img.decoding = 'async';
  img.fetchPriority = i < 3 ? 'high' : 'low';
  img.dataset.index = String(i);
  // Placeholder box until loaded: explicit recorded height,
  // corrected on load (compensated).
  img.style.height = `${pool.heights[i]}px`;
  if (page.failed && !page.tooLarge) {
    img.style.cursor = 'pointer';
    img.style.minHeight = '40vh';
    img.tabIndex = 0;
    img.setAttribute('role', 'button');
  }
  img.addEventListener('load', () => {
    if (!img.getAttribute('src')) return;
    page.imgRetries = 0;
    if (img.naturalWidth) {
      page.ratio = img.naturalHeight / img.naturalWidth;
      page.naturalW = img.naturalWidth;
      if (reader === book && !book.sampleRatio) book.sampleRatio = page.ratio;
    }
    img.style.height = '';
    img.style.minHeight = '';
    if (pool && pool.book === book && pool.nodes.get(i) === img) {
      setPageHeight(i, img.offsetHeight);
    }
    applyTrim(img, 'webtoon').then(() => {
      if (pool && pool.book === book && pool.nodes.get(i) === img
          && img.getAttribute('src')) {
        setPageHeight(i, img.offsetHeight);
      }
    });
  });
  img.addEventListener('error', () => {
    if (!img.getAttribute('src')) return; // pooled-out release
    if (pageBestUrl(page) !== img.src) return;
    dropPageUrl(page, img.dataset.variant);
    page.imgRetries = (page.imgRetries || 0) + 1;
    if (page.imgRetries > 1) {
      page.failed = true;
      page._variantFailed = desiredVariant().key;
      if (pool && pool.book === book) markFailedImg(i);
    } else if (reader === book && reader.mode === 'webtoon') {
      loadWebtoonPage(i); // one re-extract attempt
    }
  });
  img.addEventListener('keydown', (e) => {
    if (e.key !== 'Enter' && e.key !== ' ') return;
    e.preventDefault();
    e.stopPropagation();
    img.click();
  });
  img.addEventListener('click', () => {
    if (!page.failed || page.tooLarge) return;
    page.failed = false;
    page._variantFailed = null;
    page.imgRetries = 0;
    page._forceRetry = true; // re-extract, don't re-serve cache
    if (reader) reader.passwordDeclined = false;
    img.alt = page.name;
    img.style.cursor = '';
    img.style.minHeight = '';
    loadWebtoonPage(i);
  });
  const url = pageBestUrl(page);
  if (url && !page.failed) setImgSrc(img, page, url);
  return img;
}
function dropPageNode(i) {
  const img = pool.nodes.get(i);
  if (!img) return;
  pool.nodes.delete(i);
  img.removeAttribute('src'); // release decode + cancel load
  img.remove();
}
/* Materialize exactly [start, end]; nodes outside are removed.
   New nodes insert in index order without disturbing existing
   ones (no remove/re-add flicker for pages staying in window). */
function renderWindow(book, start, end) {
  if (pool.renderedStart === start && pool.renderedEnd === end
      && pool.nodes.size === end - start + 1) {
    syncSpacers();
    return;
  }
  for (const i of [...pool.nodes.keys()]) {
    if (i < start || i > end) dropPageNode(i);
  }
  pool.renderedStart = start;
  pool.renderedEnd = end;
  const stage = els.webtoonStage;
  for (let i = start; i <= end; i += 1) {
    if (pool.nodes.has(i)) continue;
    const img = createPageImg(book, i);
    pool.nodes.set(i, img);
    // Insert before the first rendered node with a higher index,
    // else before the bottom spacer / at the end.
    let ref = null;
    for (let j = i + 1; j <= end; j += 1) {
      if (pool.nodes.has(j) && pool.nodes.get(j).parentNode === stage) {
        ref = pool.nodes.get(j);
        break;
      }
    }
    if (!ref && pool.bottomSpacer.parentNode === stage) ref = pool.bottomSpacer;
    stage.insertBefore(img, ref);
  }
  syncSpacers();
}
/* Fetch (if needed) and show one page; retry/error path. Pool-wide
   loading goes through updateWebtoonPool's single batched request. */
function loadWebtoonPage(index) {
  const book = reader;
  if (!book || !pool || pool.book !== book) return;
  const page = book.pages[index];
  if (!page || page.failed) return;
  const variant = desiredVariant();
  const url = pageBestUrl(page);
  const img = pool.nodes.get(index);
  if (url && img) setImgSrc(img, page, url);
  if (pageSatisfies(page, variant)) return;
  ensurePages([index], false, variant).then(() => {
    if (reader !== book || !pool || pool.book !== book) return;
    const node = pool.nodes.get(index);
    if (node && pageBestUrl(page)
        && index >= pool.keepStart && index <= pool.keepEnd) {
      setImgSrc(node, page, pageBestUrl(page));
    }
    if (page.failed && !pageBestUrl(page)) markFailedImg(index);
  });
}
function markFailedImg(index) {
  const page = reader && reader.pages[index];
  const h = Math.max(pool.heights[index],
    els.webtoonStage.clientHeight * 0.4);
  setPageHeight(index, h);
  const img = pool.nodes.get(index);
  if (!img) return;
  img.removeAttribute('src');
  img.alt = t(page && page.tooLarge ? 'reader.pageTooLarge' : page && page.unsupported ? 'reader.pageUnsupportedFormat' : 'reader.pageFailed');
  if (!(page && page.tooLarge)) {
    img.tabIndex = 0;
    img.setAttribute('role', 'button');
  }
  img.style.cursor = 'pointer';
  img.style.minHeight = '40vh';
  img.style.height = `${pool.heights[index]}px`;
}
export function updateWebtoonPool() {
  if (!reader || reader.mode !== 'webtoon' || !pool || pool.book !== reader) return;
  const stage = els.webtoonStage;
  const range = poolRange({
    tops: pool.tops, heights: pool.heights,
    scrollTop: stage.scrollTop, viewportH: stage.clientHeight,
    current: reader.page,
  });
  pool.keepStart = range.keepStart;
  pool.keepEnd = range.keepEnd;
  const book = reader;
  renderWindow(book, range.keepStart, range.keepEnd);
  const variant = desiredVariant();
  const missing = [];
  for (let i = range.loadStart; i <= range.loadEnd; i += 1) {
    const page = book.pages[i];
    const img = pool.nodes.get(i);
    if (!page || !img || page.failed) continue;
    const url = pageBestUrl(page);
    if (url) setImgSrc(img, page, url); // smaller variant shows meanwhile
    if (!pageSatisfies(page, variant)
        && page._variantFailed !== variant.key) missing.push(i);
  }
  if (missing.length) {
    // Pages in the load range include the ones on screen:
    // urgent, so they preempt prefetch instead of queueing
    // behind it (book mode already did this for visible pages).
    ensurePages(missing, missing.includes(reader.page), variant).then((queued) => {
      if (queued && reader === book && pool && pool.book === book) {
        updateWebtoonPool();
      }
    });
  }
}
export function renderWebtoon() {
  cancelScrollAnim();
  els.webtoonStage.replaceChildren();
  els.webtoonStage.style.gap = `${settings.webtoonGap || 0}px`;
  els.webtoonStage.style.setProperty('--webtoon-width', `${settings.webtoonWidth || 900}px`);
  els.webtoonStage.classList.toggle('no-upscale', !!settings.noUpscale);
  const book = reader;
  const topSpacer = document.createElement('div');
  topSpacer.className = 'webtoon-spacer';
  const bottomSpacer = document.createElement('div');
  bottomSpacer.className = 'webtoon-spacer';
  const gen = ++poolGen;
  pool = {
    book, gen, nodes: new Map(), heights: [], tops: [],
    keepStart: 0, keepEnd: -1, renderedStart: 0, renderedEnd: -1,
    topSpacer, bottomSpacer,
  };
  // Heights only — no DOM nodes for pages outside the window.
  for (const page of book.pages) {
    pool.heights.push(page.failed
      ? Math.max(placeholderHeight(page), els.webtoonStage.clientHeight * 0.4)
      : placeholderHeight(page));
  }
  recomputeTops();
  els.webtoonStage.scrollTop = pool.tops[reader.page] || 0;
  updateWebtoonPool();
  requestAnimationFrame(() => {
    if (pool && pool.book === book && pool.gen === gen
        && reader && reader.mode === 'webtoon') {
      scrollWebtoonTo(reader.page, false);
      updateWebtoonPool();
    }
  });
}
export function scrollWebtoonTo(page, smooth = true) {
  const target = pool && pool.book === reader && pool.tops[page] !== undefined
    ? pool.tops[page]
    : null;
  if (target === null) return;
  if (!smooth) {
    cancelScrollAnim();
    els.webtoonStage.scrollTop = target;
    updateWebtoonPool();
    return;
  }
  // Page jump through the same engine (duration capped so a far jump
  // never crawls); a snappy preset (0ms) lands instantly. Pooling
  // follows via scroll events; the landing range loads on arrival.
  animateScrollTo(els.webtoonStage, target, { maxDuration: 600 });
}
/* Column width / viewport changed: placeholder heights scale,
   loaded pages are re-measured, the current page stays anchored,
   and a larger display bucket upgrades pooled pages. */
export function relayoutWebtoon() {
  if (!reader || reader.mode !== 'webtoon' || !pool || pool.book !== reader) return;
  const stage = els.webtoonStage;
  const anchor = reader.page;
  const anchorOffset = (pool.tops[anchor] || 0) - stage.scrollTop;
  for (let i = 0; i < pool.heights.length; i += 1) {
    const img = pool.nodes.get(i);
    if (img && img.getAttribute('src')) {
      if (img.offsetHeight > 0) pool.heights[i] = img.offsetHeight;
    } else if (!reader.pages[i].failed) {
      pool.heights[i] = placeholderHeight(reader.pages[i]);
      if (img) img.style.height = `${pool.heights[i]}px`;
    }
  }
  recomputeTops();
  stage.scrollTop = (pool.tops[anchor] || 0) - anchorOffset;
  pool.renderedStart = 0;
  pool.renderedEnd = -1; // force window/spacer re-sync at new geometry
  updateWebtoonPool();
}
/* Trim changed a pooled page's height: re-sync its cached height. */
export function syncWebtoonImgHeight(img) {
  if (!pool || pool.book !== reader || !img.getAttribute('src')) return;
  setPageHeight(Number(img.dataset.index), img.offsetHeight);
}
let webtoonResizeTimer = null;
window.addEventListener('resize', () => {
  if (!reader || reader.mode !== 'webtoon') return;
  clearTimeout(webtoonResizeTimer);
  webtoonResizeTimer = setTimeout(relayoutWebtoon, 200);
});
let poolRaf = null;
els.webtoonStage.addEventListener('scroll', () => {
  if (!reader || reader.mode !== 'webtoon' || !pool || pool.book !== reader) return;
  const mid = els.webtoonStage.scrollTop + els.webtoonStage.clientHeight / 2;
  const current = currentPageAt(pool.tops, mid);
  if (current !== reader.page) {
    reader.page = current;
    syncPageUi();
    syncReaderPhotoUi();
  }
  if (!poolRaf) {
    poolRaf = requestAnimationFrame(() => {
      poolRaf = null;
      updateWebtoonPool();
    });
  }
}, { passive: true });
