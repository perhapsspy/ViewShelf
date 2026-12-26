/* Text books (EPUB/TXT, v2.7.0): chapter rendering + TOC.
   Chapters are pages; the stage is a scrolling column of plain
   text paragraphs (textContent only — book markup never reaches
   the DOM as HTML). Scroll ratio rides the resume slot. */
import { effectiveValue } from './book-settings.js';
import { $, els, reader } from './state.js';

let goToPageFn = () => {};
let scheduleSaveFn = () => {};
export function initTextReader(goToPage, scheduleResumeSave) {
  goToPageFn = goToPage;
  scheduleSaveFn = scheduleResumeSave;
}

export function renderText() {
  const stage = els.textStage;
  if (!stage || !reader) return;
  const chapter = reader.pages[reader.page] || { name: '', text: '' };
  const theme = effectiveValue('textTheme') || 'dark';
  stage.className = `text-theme-${theme}`;
  stage.id = 'textStage';
  stage.style.fontSize = `${effectiveValue('textFontSize') || 18}px`;
  stage.style.lineHeight = String(effectiveValue('textLineHeight') || 1.7);
  stage.style.paddingLeft = `${effectiveValue('textMargin') ?? 24}px`;
  stage.style.paddingRight = `${effectiveValue('textMargin') ?? 24}px`;
  const inner = document.createElement('div');
  inner.className = 'text-inner';
  const heading = document.createElement('h2');
  heading.className = 'text-chapter-title';
  heading.textContent = chapter.name || '';
  inner.appendChild(heading);
  for (const para of String(chapter.text || '').split('\n')) {
    if (!para.trim()) continue;
    const p = document.createElement('p');
    p.textContent = para;
    inner.appendChild(p);
  }
  stage.replaceChildren(inner);
  const ratio = reader.scrollRatio || 0;
  requestAnimationFrame(() => {
    const max = stage.scrollHeight - stage.clientHeight;
    stage.scrollTop = ratio > 0 && max > 0 ? ratio * max : 0;
  });
}
if (els.textStage) {
  let scrollSaveTimer = null;
  els.textStage.addEventListener('scroll', () => {
    if (!reader || reader.mode !== 'text') return;
    const stage = els.textStage;
    const max = stage.scrollHeight - stage.clientHeight;
    reader.scrollRatio = max > 0
      ? Math.min(1, Math.max(0, stage.scrollTop / max)) : 0;
    clearTimeout(scrollSaveTimer);
    scrollSaveTimer = setTimeout(scheduleSaveFn, 400);
  });
}
export function openToc() {
  if (!reader || !reader.textBook) return;
  const list = $('tocList');
  list.replaceChildren();
  reader.pages.forEach((chapter, i) => {
    const btn = document.createElement('button');
    btn.className = 'toc-item' + (i === reader.page ? ' current' : '');
    btn.textContent = chapter.name || `${i + 1}`;
    btn.title = btn.textContent;
    btn.addEventListener('click', () => {
      closeToc();
      goToPageFn(i);
    });
    list.appendChild(btn);
  });
  $('tocOverlay').classList.remove('hidden');
  const current = list.querySelector('.toc-item.current');
  if (current) current.scrollIntoView({ block: 'center' });
}
export function closeToc() {
  const overlay = $('tocOverlay');
  if (overlay) overlay.classList.add('hidden');
}
export function isTocOpen() {
  const overlay = $('tocOverlay');
  return !!overlay && !overlay.classList.contains('hidden');
}
const tocBtnEl = $('tocBtn');
if (tocBtnEl) tocBtnEl.addEventListener('click', openToc);
const tocCloseEl = $('tocCloseBtn');
if (tocCloseEl) tocCloseEl.addEventListener('click', closeToc);
const tocOverlayEl = $('tocOverlay');
if (tocOverlayEl) {
  tocOverlayEl.addEventListener('click', (e) => {
    if (e.target === tocOverlayEl) closeToc();
  });
}
