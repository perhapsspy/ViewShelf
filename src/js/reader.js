/* Reader: open/resolve, book mode render, page navigation, preload. */
// <imports>
import { bookKey, currentOverrides, effectiveValue, loadBookOverrides, syncBookSettingsMenu } from './book-settings.js';
import { cancelAllCovers } from './covers.js';
import { currentLocale, formatNumber, t } from './i18n.js';
import { applyFolderView, captureLibraryState, libraryBasis, libraryOrder, noteKnownPageCount, openArchiveLibrary, openLibrary, renderLibrary, saveResumeNow, scheduleResumeSave } from './library.js';
import { showUi } from './menu.js'; import { syncFolderModeBtns } from './folder-mode.js';
import { closeArchiveContents, isArchiveContentsOpen, openArchiveContents, registerArchiveContentsContext, resetArchiveContents } from './archive-contents.js';
export { closeArchiveContents, isArchiveContentsOpen, openArchiveContents } from './archive-contents.js';
import { ORIGINAL_VARIANT, cancelPageWork, desiredVariant, dropPageUrl, ensurePages, initPageVariants, pageBestUrl, pageSatisfies } from './pages.js';
import { PasswordCancelled, withPasswordRetry } from './password.js';
import { resumeSlotForItem } from './resume.js';
import { closeToc, initTextReader, isTocOpen, renderText } from './text-reader.js';
export { closeToc, isTocOpen };
import { cancelScrollAnim } from './scroll.js';
import { applyZoom, hideMagnifier, resetWheelState } from './stage.js';
import { $, bumpOpenGen, bumpScanGen, els, library, openGen, reader, setPan, setReaderState, setRotation, setView, setZoom, settings, view } from './state.js';
import { applyTrim } from './trim.js';
import { detectMode, friendlyError, hideLoading, logEvent, parseTagsEnabled, showLoading, toast, visiblePages } from './util.js';
import { renderWebtoon, scrollWebtoonTo } from './webtoon.js';
import { currentExif, loadMarksForPaths, maybeShowConvertNotice, showPluginNotice, syncReaderPhotoUi } from './culling.js';
// </imports>
/* ---------- reader ---------- */
export async function resolveAndShow(target) {
  clearPendingPdf(); // opening something else drops the PDF wait
  if (view === 'library') captureLibraryState();
  cancelPageWork();
  cancelAllCovers();
  const gen = bumpOpenGen();
  bumpScanGen();
  window.viewer.cancelScan().catch(() => {});
  showLoading(t('common.opening'));
  try {
    const result = await withPasswordRetry(
      () => window.viewer.resolveTarget(target), null,
      { onWait: hideLoading, onResume: () => showLoading(t('common.opening')) },
    );
    if (gen !== openGen) return; // superseded or cancelled
    if (result.type === 'library') {
      hideLoading();
      openLibrary(result.path);
      return;
    }
    if (result.type === 'archive-library') {
      hideLoading();
      openArchiveLibrary(result.item, result.chapters, result.parentPath,
        { restore: false, unsupportedReason: result.unsupportedReason,
          outerCtx: result.siblings ? { siblings: result.siblings,
            index: result.index || 0, parentPath: result.parentPath } : null });
      return;
    }
    if (result.parentPath) await applyFolderView(`path:${result.parentPath}`);
    if (gen !== openGen) return;
    await setReader(result, result.startPage || 0);
  } catch (err) {
    if (gen !== openGen) return;
    if (err instanceof PasswordCancelled) {
      if (!library.path) renderLibrary({ resetScroll: true });
      return;
    }
    const pdfMissing = String(err.message || err)
      .includes('PLUGIN_PDF_MISSING');
    if (!pdfMissing && !String(err.message || err).includes('취소됨')) {
      logEvent('open_failed', err);
      toast(friendlyError(err, t('reader.openFailed')));
    }
    if (!library.path) renderLibrary({ resetScroll: true });
    if (pdfMissing) {
      // Remember the target so installing the plugin from the
      // notice retries THIS file (v2.8.5: resolveAndShow used to
      // show the notice with nothing pending behind it).
      pendingPdfItem = { target };
      showPluginNotice('pdf', { force: true });
    }
  } finally {
    if (gen === openGen) hideLoading();
  }
}
let pendingPdfItem = null;
export function clearPendingPdf() { pendingPdfItem = null; }
export function retryPendingPdf() {
  if (!pendingPdfItem) return;
  const p = pendingPdfItem;
  pendingPdfItem = null;
  if (p.target) resolveAndShow(p.target);
  else openReaderBook(p.item, p.siblings, p.index, p.parentPath, p.startPage);
}
export async function openReaderBook(item, siblings, index, parentPath, startPage, outerCtx = null) {
  clearPendingPdf(); // a different open supersedes the PDF wait
  cancelPageWork(); // previous book's page extraction is obsolete
  cancelAllCovers(); // book opening outranks every thumbnail
  bumpScanGen();
  library.scanning = false;
  window.viewer.cancelScan().catch(() => {});
  const gen = bumpOpenGen();
  await loadBookOverrides(item); if (gen !== openGen) return;
  await window.viewer.setFilenameEncoding(currentOverrides.encoding || 'auto').catch(() => {});
  if (gen !== openGen) return;
  showLoading(t('common.openingNamed', { name: item.name }));
  try {
    const book = await withPasswordRetry(
      () => window.viewer.openBook(item), item.name,
      {
        onWait: hideLoading,
        onResume: () => showLoading(t('common.openingNamed', { name: item.name })),
      },
    );
    if (gen !== openGen) return;
    if (book.item && item.nestedEntry && !book.item.nestedEntry) {
      book.item.nestedEntry = item.nestedEntry;
    }
    if (!book.metadata && item.metadata) book.metadata = item.metadata;
    if (book.chapters) {
      openArchiveLibrary(book.item, book.chapters, parentPath,
        { unsupportedReason: book.unsupportedReason,
          outerCtx: outerCtx || { siblings, index, parentPath } });
      return;
    }
    await setReader({ ...book, siblings, index, parentPath, outerCtx }, startPage);
  } catch (err) {
    if (gen !== openGen) return;
    if (err instanceof PasswordCancelled) {
      if (reader) renderReader(); // restart preload cancelled on entry
      return;
    }
    if (String(err.message || err).includes('PLUGIN_PDF_MISSING')) {
      pendingPdfItem = { item, siblings, index, parentPath, startPage };
      showPluginNotice('pdf', { force: true });
    } else if (!String(err.message || err).includes('취소됨')) { // backend cancel token
      logEvent('open_failed', err);
      toast(friendlyError(err, t('reader.openFailed')));
    }
  } finally {
    if (gen === openGen) hideLoading();
  }
}
$('loadingCancelBtn').addEventListener('click', () => {
  bumpOpenGen();
  cancelPageWork();
  window.viewer.cancelExtract().catch(() => {});
  hideLoading();
});
export async function setReader(data, startPage) {
  const ordered = ComicCore.orderSiblings(
    data.siblings && data.siblings.length ? data.siblings : [data.item],
    data.item && data.item.id,
    libraryBasis(), libraryOrder(), parseTagsEnabled());
  setReaderState({
    item: data.item,
    pages: data.pages,
    siblings: ordered.siblings.length ? ordered.siblings : [data.item],
    index: ordered.index,
    parentPath: data.parentPath || library.path,
    outerCtx: data.outerCtx || null,
    page: data.photoBook
      ? Math.min(data.startPage || 0, data.pages.length - 1)
      : startPage === 'last' ? data.pages.length - 1
        : Math.min(startPage || 0, data.pages.length - 1),
    streaming: !!data.streaming,
    metadata: data.metadata || (data.item && data.item.metadata) || null,
    infoTexts: Array.isArray(data.infoTexts) ? data.infoTexts : [],
    passwordDeclined: false,
    textBook: !!data.textBook,
    photoBook: !!data.photoBook,
    pdfBook: !!data.pdfBook,
    rawPluginInstalled: !!data.rawPluginInstalled,
    scrollRatio: 0,
    mode: data.textBook ? 'text' : 'book',
    sampleRatio: null, // median page height/width, for estimates
  });
  initPageVariants(reader.pages);
  const mine = reader; await loadBookOverrides(reader.item); if (reader !== mine) return;
  if (reader.textBook) {
    const slot = resumeSlotForItem(reader.item);
    if (slot && (slot.page || 0) === reader.page) {
      reader.scrollRatio = slot.scrollRatio || 0;
    }
  } else if (reader.photoBook || reader.pdfBook) {
    reader.mode = 'book'; // photos/PDF pages: page-turn only
  } else if (currentOverrides.mode === 'book' || currentOverrides.mode === 'webtoon') {
    reader.mode = currentOverrides.mode;
  } else if (settings.modePref === 'book' || settings.modePref === 'webtoon') {
    reader.mode = settings.modePref;
  }
  setView('reader');
  readerMenuOpen = false;
  resetArchiveContents();
  for (const id of ['readerContextMenu', 'archiveContentsOverlay']) {
    const el = document.getElementById(id);
    if (el) el.classList.add('hidden');
  }
  closeInfo();
  syncInfoButton();
  els.libraryView.classList.add('hidden');
  els.readerView.classList.remove('hidden');
  updateReaderTitle();
  noteKnownPageCount(reader.item, reader.pages.length);
  saveResumeNow();
  setZoom(1); setPan({ x: 0, y: 0 }); setRotation(0);
  reader.thumbsBuilt = false;
  els.thumbDrawer.replaceChildren();
  renderReader();
  showUi();
  if (reader.photoBook) {
    loadMarksForPaths(reader.pages.map((pg) => pg.source).filter(Boolean))
      .then(() => syncReaderPhotoUi());
  }
  syncReaderPhotoUi();
  maybeShowConvertNotice(data);
  if (!reader.textBook && !reader.photoBook && !reader.pdfBook
      && !(currentOverrides.mode === 'book' || currentOverrides.mode === 'webtoon')
      && !(settings.modePref === 'book' || settings.modePref === 'webtoon')) {
    const book = reader;
    decideMode().then((mode) => {
      if (reader !== book || currentOverrides.mode) return;
      if (mode !== reader.mode) {
        reader.mode = mode;
        renderReader();
      }
    }).catch(() => {});
  }
}
export { bookKey as bookModeKey };
export async function decideMode() {
  if (currentOverrides.mode === 'book' || currentOverrides.mode === 'webtoon') {
    return currentOverrides.mode;
  }
  if (settings.modePref === 'book' || settings.modePref === 'webtoon') return settings.modePref;
  const sampleIdx = [reader.page, reader.page + 1, reader.page + 2]
    .filter((i) => i < reader.pages.length);
  await Promise.race([
    ensurePages(sampleIdx, true, ORIGINAL_VARIANT),
    new Promise((r) => setTimeout(r, 4000)),
  ]);
  const ratios = [];
  for (const page of sampleIdx.map((i) => reader.pages[i])) {
    if (!pageBestUrl(page)) { ratios.push(NaN); continue; }
    const ratio = await Promise.race([
      new Promise((resolve) => {
        const img = new Image();
        img.onload = () => resolve(img.naturalHeight / Math.max(img.naturalWidth, 1));
        img.onerror = () => resolve(NaN);
        img.src = pageBestUrl(page);
      }),
      new Promise((r) => setTimeout(() => r(NaN), 3000)),
    ]);
    if (Number.isFinite(ratio) && ratio > 0) page.ratio = ratio;
    ratios.push(ratio);
  }
  const valid = ratios.filter((r) => Number.isFinite(r) && r > 0)
    .sort((a, b) => a - b);
  if (valid.length) reader.sampleRatio = valid[Math.floor(valid.length / 2)];
  return detectMode(ratios);
}
export function updateReaderTitle() {
  if (!reader || !reader.item) return;
  const meta = ComicCore.metadataLabel(reader.metadata, currentLocale());
  if (meta && meta.heading) {
    els.readerTitle.textContent = meta.writer ? `${meta.heading} · ${meta.writer}` : meta.heading;
    els.readerTitle.title = `${meta.detail}\n${reader.item.fileName || reader.item.name}`;
  } else {
    els.readerTitle.textContent = parseTagsEnabled() && ComicCore.itemTags(reader.item).length
      ? `${ComicCore.itemTags(reader.item).map((tag) => `[${tag}]`).join(' ')} ${ComicCore.itemTitle(reader.item)}`
      : (reader.item.fileName || reader.item.name);
    els.readerTitle.title = reader.item.path || '';
  }
  document.title = `${(meta && meta.heading) || reader.item.name} - ViewShelf`;
}
/* Meta-txt info (v2.7.6): small root txt files beside a wrapper
   folder arrive as reader.infoTexts; 더보기 "정보" shows them.
   Content is inserted as text only. */
export function syncInfoButton() {
  const btn = $('readerInfoBtn');
  if (btn) btn.classList.toggle('hidden',
    !(reader && reader.infoTexts && reader.infoTexts.length));
}
export function isInfoOpen() {
  const el = $('infoOverlay');
  return !!el && !el.classList.contains('hidden');
}
export function closeInfo() {
  const el = $('infoOverlay');
  if (el) el.classList.add('hidden');
}
export async function openInfo() {
  if (!reader || !((reader.infoTexts && reader.infoTexts.length)
      || reader.photoBook)) return;
  const body = $('infoBody');
  body.replaceChildren();
  if (reader.photoBook) {
    const exif = await currentExif();
    const name = document.createElement('div');
    name.className = 'info-text-name';
    name.textContent = t('cull.exif');
    const text = document.createElement('pre');
    text.className = 'info-text-body';
    text.textContent = exif && exif.summary ? exif.summary : t('cull.exifNone');
    body.append(name, text);
  }
  for (const info of reader.infoTexts) {
    const name = document.createElement('div');
    name.className = 'info-text-name';
    name.textContent = info.name || '';
    const text = document.createElement('pre');
    text.className = 'info-text-body';
    text.textContent = info.text || '';
    body.append(name, text);
  }
  $('infoOverlay').classList.remove('hidden');
  $('infoCloseBtn').focus();
}
$('readerInfoBtn').addEventListener('click', openInfo);
$('infoCloseBtn').addEventListener('click', closeInfo);
$('infoOverlay').addEventListener('click', (e) => {
  if (e.target === $('infoOverlay')) closeInfo();
});
/* Volume-boundary arming (v2.0.0): first boundary input toasts and
   arms for 3s; a second same-direction input moves. Any page move,
   volume move, or mode/render change disarms. */
let boundaryArm = { armedDelta: 0, armedAt: 0, itemId: null };
let boundaryArmTimer = null;
export function boundaryArmState() {
  return { armedDelta: boundaryArm.armedDelta, armedAt: boundaryArm.armedAt };
}
export function disarmBoundary() {
  boundaryArm = { armedDelta: 0, armedAt: 0, itemId: null };
  clearTimeout(boundaryArmTimer);
  boundaryArmTimer = null;
}
export function renderReader() {
  if (!reader) return;
  disarmBoundary();
  resetWheelState(); // no stale wheel remainder across mode/render changes
  syncBookSettingsMenu();
  updateReaderTitle();
  hideMagnifier();
  const isWebtoon = reader.mode === 'webtoon';
  const isText = reader.mode === 'text';
  els.bookStage.classList.toggle('hidden', isWebtoon || isText);
  els.webtoonStage.classList.toggle('hidden', !isWebtoon);
  if (els.textStage) els.textStage.classList.toggle('hidden', !isText);
  els.clickLeft.style.display = isWebtoon || isText ? 'none' : '';
  els.clickRight.style.display = isWebtoon || isText ? 'none' : '';
  const tocBtn = $('tocBtn');
  if (tocBtn) tocBtn.classList.toggle('hidden', !isText);
  for (const el of document.querySelectorAll('[data-text-setting]')) {
    el.classList.toggle('hidden', !isText);
  }
  els.modeBtn.classList.toggle('hidden', isText || reader.photoBook || reader.pdfBook);
  els.clickLeft.style.width = '50%';
  els.clickRight.style.width = '50%';
  const setBtn = (btn, icon, label, active, toggle = true) => {
    btn.textContent = icon;
    btn.title = label;
    btn.setAttribute('aria-label', label);
    if (toggle) btn.setAttribute('aria-pressed', active ? 'true' : 'false');
    else btn.removeAttribute('aria-pressed');
    btn.classList.toggle('active', !!active);
  };
  setBtn(els.modeBtn, isWebtoon ? '📜' : '📖',
    t(isWebtoon ? 'reader.modeWebtoon' : 'reader.modeBook'), isWebtoon);
  setBtn(els.spreadBtn, settings.spread ? '▯▯' : '▯',
    t(settings.spread ? 'reader.spreadOn' : 'reader.spreadOff'), settings.spread);
  setBtn(els.directionBtn, settings.direction === 'rtl' ? '⇤' : '⇥',
    t(settings.direction === 'rtl' ? 'reader.directionRtl' : 'reader.directionLtr'),
    settings.direction === 'rtl');
  const fitMeta = {
    screen: ['▣', 'fit.screen'], width: ['↔', 'fit.width'],
    height: ['↕', 'fit.height'], original: ['1:1', 'fit.original'],
  }[settings.fit] || ['▣', 'fit.screen'];
  setBtn(els.fitBtn, fitMeta[0], t('reader.fitCycle', { fit: t(fitMeta[1]) }),
    settings.fit === 'original', false);
  els.spreadBtn.classList.toggle('hidden',
    isWebtoon || isText || reader.photoBook || reader.pdfBook);
  els.fitBtn.classList.toggle('hidden', isWebtoon || isText);
  els.directionBtn.classList.toggle('hidden',
    isWebtoon || isText || !settings.spread || reader.photoBook || reader.pdfBook);
  els.prevVolumeBtn.disabled = reader.index <= 0;
  els.nextVolumeBtn.disabled = reader.index >= reader.siblings.length - 1;
  if (isText) renderText();
  else if (isWebtoon) renderWebtoon();
  else renderBook();
  syncPageUi();
  syncReaderPhotoUi();
  syncFolderModeBtns();
}
export let centeredKey = '';
export function centerOriginalStage(key) {
  if (settings.fit !== 'original' || centeredKey === key) return;
  const stage = els.bookStage;
  const center = () => {
    if (centeredKey === key || settings.fit !== 'original') return;
    const imgs = stage.querySelectorAll('img');
    if (imgs.length && [...imgs].some((i) => !i.complete || !i.naturalWidth)) return;
    centeredKey = key;
    stage.scrollLeft = Math.max(0, (stage.scrollWidth - stage.clientWidth) / 2);
    stage.scrollTop = Math.max(0, (stage.scrollHeight - stage.clientHeight) / 2);
  };
  requestAnimationFrame(center);
  for (const img of stage.querySelectorAll('img')) {
    if (!img.complete) img.addEventListener('load', center, { once: true });
  }
}
export function renderBook() {
  cancelScrollAnim();
  els.bookStage.className = `fit-${settings.fit}${settings.spread ? ' spread' : ''}${settings.direction === 'rtl' ? ' rtl' : ''}${settings.noUpscale ? ' no-upscale' : ''}`;
  els.bookStage.id = 'bookStage';
  const visible = visiblePages(reader.page, reader.pages.length);
  const book = reader;
  const pageAtRender = reader.page;
  const variant = desiredVariant();
  const draw = () => {
    els.bookStage.replaceChildren();
    for (const p of visible) {
      const page = book.pages[p];
      const url = pageBestUrl(page);
      if (!url) {
        const ph = document.createElement('div');
        ph.className = 'page-placeholder';
        ph.textContent = page.tooLarge ? t('reader.pageTooLarge')
          : page.unsupported ? t('reader.pageUnsupportedFormat')
          : page.failed ? t((page._retryLevel || 0) >= 2
            ? 'reader.pageDamaged' : 'reader.pageFailed')
            : t('reader.pageLoading');
        if (page.failed && !page.tooLarge && !page.unsupported) {
          ph.style.cursor = 'pointer';
          ph.tabIndex = 0;
          ph.setAttribute('role', 'button');
          const retry = () => {
            // Retry escalation: force re-extract (never re-serve
            // the cached bytes that failed); 2nd retry fetches
            // the original, skipping the display downscale.
            Object.assign(page, { failed: false, _variantFailed: null,
              imgRetries: 0, _forceRetry: true,
              _retryLevel: (page._retryLevel || 0) + 1 });
            book.passwordDeclined = false;
            if (page._retryLevel >= 2 && book.streaming) {
              ensurePages([p], true, ORIGINAL_VARIANT).then(() => { if (reader === book) renderBook(); });
            }
            renderBook();
          };
          ph.addEventListener('click', retry);
          ph.addEventListener('keydown', (e) => {
            if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault();
              e.stopPropagation();
              retry();
            }
          });
        }
        els.bookStage.appendChild(ph);
        continue;
      }
      const img = document.createElement('img');
      img.alt = page.name;
      img.draggable = false;
      img.fetchPriority = 'high';
      img.decoding = 'async';
      img.dataset.index = String(p);
      img.dataset.variant = page.urlVariant || '';
      img.addEventListener('load', () => {
        book.pages[p].imgRetries = 0;
        if (img.naturalWidth) {
          book.pages[p].ratio = img.naturalHeight / img.naturalWidth;
        }
        applyTrim(img, 'book');
      }, { once: true });
      img.addEventListener('error', () => {
        if (pageBestUrl(book.pages[p]) !== img.src) return;
        dropPageUrl(book.pages[p], img.dataset.variant);
        book.pages[p].imgRetries = (book.pages[p].imgRetries || 0) + 1;
        logEvent('page_img_error', new Error(`variant=${img.dataset.variant || 'none'} retry=${book.pages[p].imgRetries}`));
        if (book.pages[p].imgRetries > 1) {
          book.pages[p].failed = true;
          book.pages[p]._variantFailed = variant.key;
        }
        if (reader === book && reader.mode === 'book') renderBook();
      }, { once: true });
      img.src = url;
      els.bookStage.appendChild(img);
    }
    applyZoom();
    centerOriginalStage(`${pageAtRender}|${settings.fit}|${settings.spread}|${visible.join(',')}|${visible.map((p) => book.pages[p].urlVariant).join(',')}`);
  };
  draw();
  const needFetch = visible.some((p) => {
    const page = book.pages[p];
    return !pageSatisfies(page, variant)
      && page._variantFailed !== variant.key
      && !(page.failed && !pageBestUrl(page));
  });
  if (needFetch) {
    ensurePages(visible, true, variant).then(() => {
      if (reader === book && reader.mode === 'book' && reader.page === pageAtRender) {
        draw();
        preloadAround(reader.page);
      }
    });
  } else {
    preloadAround(reader.page);
  }
}

/* Zoom > 1 / magnifier / larger viewport bucket: fetch the now-
   desired variant for the visible pages and swap img srcs in place
   (scroll, pan and zoom transform are untouched). */
export function upgradeVisiblePages() {
  if (!reader || reader.mode !== 'book') return;
  const variant = desiredVariant();
  const visible = visiblePages(reader.page, reader.pages.length);
  const book = reader;
  const pageAtRender = reader.page;
  if (visible.every((p) => pageSatisfies(book.pages[p], variant))) return;
  ensurePages(visible, true, variant).then(() => {
    if (reader !== book || reader.mode !== 'book'
        || reader.page !== pageAtRender) return;
    let swapped = false;
    for (const img of els.bookStage.querySelectorAll('img')) {
      const page = book.pages[Number(img.dataset.index)];
      const url = page && pageBestUrl(page);
      if (url && img.src !== url) {
        img.dataset.variant = page.urlVariant || '';
        img.src = url;
        swapped = true;
      }
    }
    if (!swapped && visible.some((p) => pageBestUrl(book.pages[p]))) {
      renderBook(); // placeholder was showing; full redraw
    }
  });
}
let readerResizeTimer = null;
window.addEventListener('resize', () => {
  if (!reader || reader.mode !== 'book') return;
  clearTimeout(readerResizeTimer);
  readerResizeTimer = setTimeout(upgradeVisiblePages, 300);
});

export let preloadToken = 0;
let nextHintTimer = null;
export function hideNextPageHint() {
  clearTimeout(nextHintTimer);
  const hint = $('nextPageHint');
  if (hint) hint.classList.add('hidden');
}
export function preloadAround(page) {
  if (!reader || reader.mode === 'text') return;
  const token = ++preloadToken;
  const order = [page + 1, page + 2, page + 3, page - 1, page - 2]
    .filter((p) => p >= 0 && p < reader.pages.length);
  const book = reader;
  const variant = desiredVariant({ forPreload: true });
  hideNextPageHint();
  const nextIdx = page + 1;
  if (nextIdx < reader.pages.length
      && !pageSatisfies(reader.pages[nextIdx], variant)) {
    nextHintTimer = setTimeout(() => {
      if (reader === book && reader.page === page) {
        const hint = $('nextPageHint');
        if (hint) hint.classList.remove('hidden');
      }
    }, 600);
  }
  ensurePages(order, false, variant).then(async () => {
    hideNextPageHint();
    if (settings.fit === 'original') return;
    if (variant.maxDim === null) return; // magnifier: extraction only
    let originalDecodes = 0;
    for (const p of order) {
      if (token !== preloadToken || reader !== book) return;
      const page = book.pages[p];
      const url = page.urls && page.urls[variant.key];
      if (!url) continue;
      // Original-size neighbours (loose folder pages before a
      // display copy exists) decode at full resolution straight
      // off the drive: five of them racing the visible page on
      // a camera card starved the page being read. One is enough.
      if (page.urlVariant === 'original') {
        originalDecodes += 1;
        if (originalDecodes > 1) continue;
      }
      const img = new Image();
      img.fetchPriority = 'low';
      img.src = url;
      try { await img.decode(); } catch { /* ignore */ }
    }
  });
}

export function syncPageUi() {
  if (!reader) return;
  scheduleResumeSave();
  els.pageSlider.max = String(Math.max(reader.pages.length - 1, 0));
  els.pageSlider.value = String(reader.page);
  const visible = reader.mode === 'book' ? visiblePages(reader.page, reader.pages.length) : [reader.page];
  const label = visible.length > 1
    ? `${formatNumber(visible[0] + 1)}-${formatNumber(visible[visible.length - 1] + 1)} / ${formatNumber(reader.pages.length)}`
    : `${formatNumber(reader.page + 1)} / ${formatNumber(reader.pages.length)}`;
  els.pageLabel.textContent = label;
  els.pageSlider.title = t('reader.pageLabelTitle', { label });
  for (const thumb of els.thumbDrawer.querySelectorAll('.thumb')) {
    thumb.classList.toggle('current', Number(thumb.dataset.index) === reader.page);
  }
  $('prevPageBtn').disabled = reader.page <= 0 && reader.index <= 0;
  $('nextPageBtn').disabled = visible[visible.length - 1] >= reader.pages.length - 1
    && reader.index >= reader.siblings.length - 1;
}

export function goToPage(page, opts = {}) {
  if (!reader) return;
  disarmBoundary(); // any page move cancels a boundary arm
  const target = Math.min(Math.max(page, 0), reader.pages.length - 1);
  if (Math.abs(target - reader.page) > 4) {
    cancelPageWork();
  }
  reader.page = target;
  reader.scrollRatio = 0;
  setZoom(1); setPan({ x: 0, y: 0 });
  hideNextPageHint();
  if (reader.mode === 'text') renderText();
  else if (reader.mode === 'webtoon') scrollWebtoonTo(reader.page, !opts.instant);
  else renderBook();
  syncPageUi();
  syncReaderPhotoUi();
}

export function nextPage() {
  if (!reader) return;
  if (reader.mode === 'text') {
    if (reader.page >= reader.pages.length - 1) return endOfVolume(1);
    return goToPage(reader.page + 1);
  }
  if (reader.mode === 'webtoon') {
    if (reader.page >= reader.pages.length - 1) return endOfVolume(1);
    return goToPage(reader.page + 1);
  }
  const visible = visiblePages(reader.page, reader.pages.length);
  const next = visible[visible.length - 1] + 1;
  if (next >= reader.pages.length) return endOfVolume(1);
  goToPage(next);
}
export function prevPage() {
  if (!reader) return;
  if (reader.mode === 'text') {
    if (reader.page <= 0) return endOfVolume(-1);
    return goToPage(reader.page - 1);
  }
  if (reader.mode === 'webtoon') {
    if (reader.page <= 0) return endOfVolume(-1);
    return goToPage(reader.page - 1);
  }
  const visible = visiblePages(reader.page, reader.pages.length);
  const before = visible[0] - 1;
  if (before < 0) return endOfVolume(-1);
  goToPage(visiblePages(before, reader.pages.length)[0]);
}
export function endOfVolume(delta) {
  if (!reader) return undefined;
  const outer = reader.outerCtx;
  const hasTarget = (reader.index + delta >= 0
    && reader.index + delta < reader.siblings.length)
    || !!(outer && outer.siblings
      && outer.index + delta >= 0
      && outer.index + delta < outer.siblings.length);
  const state = boundaryArm.itemId === reader.item.id
    ? boundaryArm : { armedDelta: 0, armedAt: 0 };
  const result = ComicCore.boundaryAction(state, delta, {
    autoNext: !!settings.autoNextVolume, hasTarget, now: Date.now(),
  });
  if (result.action === 'move') {
    disarmBoundary();
    return goVolume(delta, delta > 0 ? 0 : 'last');
  }
  if (result.action === 'arm') {
    boundaryArm = {
      armedDelta: result.armedDelta, armedAt: result.armedAt,
      itemId: reader.item.id,
    };
    clearTimeout(boundaryArmTimer);
    boundaryArmTimer = setTimeout(disarmBoundary, 3000);
  } else {
    disarmBoundary();
  }
  const toastKeys = {
    'arm-next': 'reader.boundaryArmNext',
    'arm-prev': 'reader.boundaryArmPrev',
    last: 'reader.lastPage',
    first: 'reader.firstPage',
    'no-next': 'reader.noNextVolume',
    'no-prev': 'reader.noPrevVolume',
  };
  if (result.toast) toast(t(toastKeys[result.toast]));
  return undefined;
}
export async function goVolume(delta, startPage = 0) {
  if (!reader) return;
  disarmBoundary(); // explicit volume moves are immediate, arm or not
  const nextIndex = reader.index + delta;
  if (nextIndex < 0 || nextIndex >= reader.siblings.length) {
    // Chapter boundary inside an archive: fall through to the
    // outer book's next/previous volume.
    const outer = reader.outerCtx;
    if (outer && outer.siblings && outer.siblings.length) {
      const outerIndex = outer.index + delta;
      if (outerIndex >= 0 && outerIndex < outer.siblings.length) {
        await openReaderBook(outer.siblings[outerIndex], outer.siblings,
          outerIndex, outer.parentPath, startPage);
        return;
      }
    }
    toast(t(delta > 0 ? 'reader.noNextVolume' : 'reader.noPrevVolume'));
    return;
  }
  const { siblings, parentPath } = reader;
  await openReaderBook(siblings[nextIndex], siblings, nextIndex, parentPath, startPage);
  if (reader && reader.index === nextIndex) {
    toast(ComicCore.itemDisplayName(reader.item, parseTagsEnabled()));
  }
}


/* ---------- reader context menu / archive contents / Alt hints ----------
   Right-click in the reader: reveal in Explorer and archive
   contents (bridge revealInExplorer / listArchiveEntries). The
   menu/overlay elements are built here once, lazily
   (#readerContextMenu / #archiveContentsOverlay); styles.css
   themes them. */
function isArchiveItem(item) {
  return !!item && ['archive', 'archive-chapter', 'nested-archive']
    .includes(item.kind);
}
let readerMenuOpen = false;
let readerMenuClosedAt = 0;
export function isReaderContextMenuOpen() { return readerMenuOpen; }
export function readerMenuRecentlyClosed() {
  return Date.now() - readerMenuClosedAt < 400;
}
export function closeReaderContextMenu() {
  if (!readerMenuOpen) return;
  readerMenuOpen = false;
  readerMenuClosedAt = Date.now();
  const menu = $('readerContextMenu');
  if (menu) { menu.classList.add('hidden'); menu.style.display = ''; }
}
function ensureReaderContextMenu() {
  let menu = $('readerContextMenu');
  if (!menu) {
    menu = document.createElement('nav');
    menu.id = 'readerContextMenu';
    menu.className = 'hidden';
    document.body.appendChild(menu);
  }
  Object.assign(menu.style, { position: 'fixed', zIndex: '75',
    minWidth: '220px', flexDirection: 'column' });
  return menu;
}
export async function revealReaderItem() {
  if (!reader || !reader.item || !reader.item.path) return;
  try {
    const ok = await window.viewer.revealInExplorer(reader.item.path);
    if (ok === false) toast(t('menu.revealFailed'));
  } catch { toast(t('menu.revealFailed')); }
}
function openReaderContextMenu(e) {
  if (!reader || !reader.item) return;
  const menu = ensureReaderContextMenu();
  const entries = [
    {
      label: t('reader.revealInExplorer'),
      disabled: !reader.item.path,
      action: revealReaderItem,
    },
    {
      label: t('reader.archiveContents'),
      disabled: !isArchiveItem(reader.item) || !reader.item.path,
      action: () => openArchiveContents(),
    },
  ];
  menu.replaceChildren();
  for (const entry of entries) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'context-menu-item';
    btn.textContent = entry.label;
    btn.title = entry.label;
    btn.disabled = !!entry.disabled;
    btn.addEventListener('click', () => {
      closeReaderContextMenu();
      entry.action();
    });
    menu.appendChild(btn);
  }
  menu.classList.remove('hidden');
  menu.style.display = 'flex';
  readerMenuOpen = true;
  const w = menu.offsetWidth || 240;
  const h = menu.offsetHeight || 120;
  menu.style.left = `${Math.max(4, Math.min(e.clientX, window.innerWidth - w - 4))}px`;
  menu.style.top = `${Math.max(4, Math.min(e.clientY, window.innerHeight - h - 4))}px`;
}
els.readerView.addEventListener('contextmenu', (e) => {
  if (view !== 'reader' || !reader) return;
  if (e.target.closest && e.target.closest('input, select, textarea')) return;
  e.preventDefault();
  openReaderContextMenu(e);
});
document.addEventListener('pointerdown', (e) => {
  if (!readerMenuOpen) return;
  const menu = $('readerContextMenu');
  if (menu && !menu.contains(e.target)) closeReaderContextMenu();
}, true);
window.addEventListener('resize', closeReaderContextMenu);
window.addEventListener('blur', closeReaderContextMenu);

registerArchiveContentsContext({ goToPage });
initTextReader(goToPage, scheduleResumeSave);
