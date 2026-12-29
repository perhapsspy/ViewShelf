/* Zoom/pan, wheel handling, magnifier lens. */
// <imports>
import { effectiveValue } from './book-settings.js';
import { t } from './i18n.js';
import { hideUi, showUi } from './menu.js';
import { boundaryArmState, endOfVolume, isArchiveContentsOpen, isReaderContextMenuOpen, nextPage, prevPage } from './reader.js';
import { animateScrollBy, scrollAnim } from './scroll.js';
import { $, els, hooks, pan, reader, rotation, setPan, setZoom, settings, view, zoom } from './state.js';
import { reapplyTrim } from './trim.js';
import { logEvent, saveSettings, toast, visiblePages } from './util.js';
import { relayoutWebtoon } from './webtoon.js';
// </imports>

/* ---------- zoom / pan ---------- */
/* Smooth zoom: state zoom/pan are the target; the stage renders
   display values that ease toward them (rAF exponential approach,
   log-space scale so zoom in/out feel symmetric, ~70ms time
   constant). Ctrl+wheel anchors on the cursor, +/- on the
   viewport center: the content point under the anchor stays put
   through the whole animation, phone-style. Only setZoomLevel
   animates; applyZoom() snaps, so page turns, drag pan, wheel
   pan, rotation and renders stay instant and 1:1. */
let displayZoom = 1;
let displayPan = { x: 0, y: 0 };
let zoomAnim = null;
let lastZoomToastPercent = 100;
function renderZoomTransform() {
  // Identity transform still forces a compositing layer over a huge
  // original-size image; clear it entirely when unzoomed.
  els.bookStage.style.transform = (displayZoom === 1 && displayPan.x === 0 && displayPan.y === 0 && rotation === 0)
    ? '' : `translate(${displayPan.x}px, ${displayPan.y}px) scale(${displayZoom}) rotate(${rotation}deg)`;
}
export function applyZoom() {
  if (zoomAnim) { cancelAnimationFrame(zoomAnim.raf); zoomAnim = null; }
  displayZoom = zoom;
  displayPan = { x: pan.x, y: pan.y };
  renderZoomTransform();
}
/* Grabbing/wheel-panning mid-animation: adopt the displayed
   values as the target so the page does not jump to the old
   zoom target under the hand. */
function settleZoomAnimToDisplay() {
  if (!zoomAnim) return;
  cancelAnimationFrame(zoomAnim.raf);
  zoomAnim = null;
  setZoom(displayZoom);
  setPan({ x: displayPan.x, y: displayPan.y });
}
function animateZoomTo(dx, dy) {
  const reduced = typeof matchMedia === 'function'
    && matchMedia('(prefers-reduced-motion: reduce)').matches;
  if (reduced) { applyZoom(); return; }
  // Content point under the anchor, in unscaled stage coords:
  // screen offset d = pan + zoom * q at every animation frame.
  const qx = (dx - displayPan.x) / displayZoom;
  const qy = (dy - displayPan.y) / displayZoom;
  // Residual eased in by progress so the last frame lands exactly
  // on the target pan (zooming out to 1 must end at pan 0, which
  // the pure anchor path would miss).
  const rx = pan.x - (dx - qx * zoom);
  const ry = pan.y - (dy - qy * zoom);
  const startLog = Math.log(displayZoom);
  const totalLog = Math.log(zoom) - startLog;
  if (zoomAnim) cancelAnimationFrame(zoomAnim.raf);
  zoomAnim = { raf: 0, last: performance.now() };
  const step = (now) => {
    if (!zoomAnim) return;
    const dt = Math.min(50, Math.max(0, now - zoomAnim.last));
    zoomAnim.last = now;
    const k = 1 - Math.exp(-dt / 70);
    const curLog = Math.log(displayZoom);
    let nextLog = curLog + (Math.log(zoom) - curLog) * k;
    const done = Math.abs(Math.log(zoom) - nextLog) < 0.0015;
    if (done) nextLog = Math.log(zoom);
    displayZoom = Math.exp(nextLog);
    const f = totalLog !== 0
      ? Math.min(1, Math.max(0, (nextLog - startLog) / totalLog)) : 1;
    displayPan = {
      x: dx - qx * displayZoom + rx * f,
      y: dy - qy * displayZoom + ry * f,
    };
    if (done) {
      zoomAnim = null;
      displayZoom = zoom;
      displayPan = { x: pan.x, y: pan.y };
    }
    renderZoomTransform();
    if (!done) zoomAnim.raf = requestAnimationFrame(step);
  };
  zoomAnim.raf = requestAnimationFrame(step);
}
/* Single zoom entry point: zoom > 1 needs the original variant, so
   crossing into zoom fetches/upgrades the visible pages. Anchor
   is client coords (Ctrl+wheel cursor); omitted = viewport
   center (+/- keys). Target pan keeps the anchor content fixed. */
export function setZoomLevel(z, anchor, opts) {
  const before = zoom;
  const next = Math.min(5, Math.max(1, z));
  const wrap = $('stageWrap').getBoundingClientRect();
  const cx = wrap.left + wrap.width / 2;
  const cy = wrap.top + wrap.height / 2;
  const dx = (anchor ? anchor.x : cx) - cx;
  const dy = (anchor ? anchor.y : cy) - cy;
  if (next === 1) {
    setPan({ x: 0, y: 0 });
  } else if (next !== before) {
    const ratio = next / before;
    setPan({
      x: dx - ratio * (dx - pan.x),
      y: dy - ratio * (dy - pan.y),
    });
  }
  setZoom(next);
  const percent = Math.round(zoom * 100);
  if (!(opts && opts.quiet) && zoom !== before && percent !== lastZoomToastPercent) {
    lastZoomToastPercent = percent;
    toast(t('reader.zoom', { percent }));
  }
  if (zoom > 1 && hooks.upgradeVisiblePages) hooks.upgradeVisiblePages();
  animateZoomTo(dx, dy);
}
export let dragState = null;
/* Hold-to-zoom: press and hold the left button on the page to
   zoom in (2x, cursor-anchored, smooth), release to restore.
   A short still press still turns the page / toggles the menu
   (controls.js runs on pointerup before this document handler,
   and zoom > 1 blocks the turn while held). Moving before the
   hold fires cancels it, so center-drag window move and drag
   gestures keep working; once zoomed, moving pans. Scroll mode,
   text, magnifier, overlays (stageWrap only holds the stage)
   and the holdZoom setting all opt out. */
export const HOLD_ZOOM_MS = 250;
export const HOLD_ZOOM_LEVEL = 2;
let holdPress = null; // {x, y, timer, active}
function cancelHoldPress(restore) {
  if (!holdPress) return;
  clearTimeout(holdPress.timer);
  const wasActive = holdPress.active;
  const at = { x: holdPress.x, y: holdPress.y };
  holdPress = null;
  if (restore && wasActive) setZoomLevel(1, at, { quiet: true });
}
$('stageWrap').addEventListener('pointerdown', (e) => {
  if (view !== 'reader' || !reader || reader.mode !== 'book') return;
  if (e.button !== 0 || e.ctrlKey || e.metaKey || e.altKey) return;
  if (zoom > 1) {
    settleZoomAnimToDisplay();
    dragState = { x: e.clientX - pan.x, y: e.clientY - pan.y };
    return;
  }
  if (settings.holdZoom === false || settings.magnifier) return;
  if (e.target && e.target.closest
    && e.target.closest('.page-placeholder, #nextPageHint')) return;
  cancelHoldPress(false);
  const press = { x: e.clientX, y: e.clientY, timer: 0, active: false };
  press.timer = setTimeout(() => {
    if (holdPress !== press) return;
    if (view !== 'reader' || !reader || reader.mode !== 'book' || zoom > 1) {
      holdPress = null;
      return;
    }
    press.active = true;
    setZoomLevel(HOLD_ZOOM_LEVEL, { x: press.x, y: press.y }, { quiet: true });
    dragState = { x: press.x - pan.x, y: press.y - pan.y };
  }, HOLD_ZOOM_MS);
  holdPress = press;
});
export let panRaf = null;
document.addEventListener('pointermove', (e) => {
  if (holdPress && !holdPress.active) {
    if (Math.hypot(e.clientX - holdPress.x, e.clientY - holdPress.y) > 6) {
      cancelHoldPress(false); // a drag, not a hold
    } else {
      holdPress.x = e.clientX;
      holdPress.y = e.clientY;
    }
  } else if (holdPress && holdPress.active) {
    holdPress.x = e.clientX;
    holdPress.y = e.clientY;
  }
  if (!dragState) return;
  setPan({ x: e.clientX - dragState.x, y: e.clientY - dragState.y });
  if (!panRaf) panRaf = requestAnimationFrame(() => { panRaf = null; applyZoom(); });
});
document.addEventListener('pointerup', (e) => {
  if (e.button !== 0) return;
  dragState = null;
  cancelHoldPress(true);
});
document.addEventListener('pointercancel', () => {
  dragState = null;
  cancelHoldPress(true);
});
if (typeof window !== 'undefined' && window.addEventListener) {
  window.addEventListener('blur', () => { dragState = null; cancelHoldPress(true); });
}
/* No click/dblclick zoom (removed): a plain click turns the page
   (controls.js, left/right half), so zoom is Ctrl+wheel, +/-, the
   magnifier, and press-and-hold. A double click is two turns. */

/* ---------- wheel ----------
   Page-mode wheel turns pages proportionally to spin (v2.5.0).
   Intermittent "wheel does nothing" paths fixed here:
   - A mouse notch is not always 120px: drivers reporting 100px
     (or 1-2 lines) never reached the 120 threshold when notches
     were spaced past the old 300ms accumulator expiry, so slow
     wheeling turned nothing, forever. Mouse-class input is now
     normalized to at least one notch, and the accumulator lives
     800ms so touchpad trickle still adds up.
   - Residual accumulation is clamped below one notch (a saturated
     5-step spin used to leave 400px behind, turning extra pages
     on the next tiny input), and cleared on a boundary hit, a
     mode/render change (resetWheelState from renderReader), and
     normal scrolling, so a stale remainder cannot fire later.
   - The tail of the spin that armed a volume boundary is
     swallowed for 300ms: the old code only stopped the same
     event from confirming its own crossing, the next event of
     the same spin confirmed it instead.
   - Scroll modes (webtoon, fit-width/original) at the scroll
     boundary now accumulate toward a page/volume turn instead
     of scrolling nowhere (short page that fits the viewport,
     last webtoon slice): wheel there used to be dead.
   - Zoomed page mode pans instead of turning the page and
     resetting zoom. Overlays/menus block turning behind them.
   Any wheel input that still turns nothing is logged (state
   values only, no filenames; throttled per reason) so a stuck
   report carries its cause. */
export let wheelLock = 0; // legacy export; the lock itself is gone
let wheelAccum = 0;
let wheelAccumAt = 0;
let wheelNoTurnSince = 0;
let wheelNoTurnCount = 0;
let wheelBoundaryTail = { at: 0, dir: 0, itemId: null };
const wheelLogAtByReason = {};
let widthRelayoutTimer = null;
export function resetWheelState() {
  wheelAccum = 0;
  wheelAccumAt = 0;
  wheelNoTurnSince = 0;
  wheelNoTurnCount = 0;
  wheelBoundaryTail = { at: 0, dir: 0, itemId: null };
}
function logWheelNoTurn(reason, e, extra = '', throttleMs = 2000) {
  const now = Date.now();
  if (now - (wheelLogAtByReason[reason] || 0) < throttleMs) return;
  wheelLogAtByReason[reason] = now;
  const active = document.activeElement;
  const armed = boundaryArmState ? boundaryArmState().armedDelta : 0;
  logEvent(`wheel_no_turn reason=${reason}`
    + ` mode=${reader ? reader.mode : 'none'} fit=${settings.fit}`
    + ` spread=${settings.spread ? 1 : 0} dir=${settings.direction}`
    + ` zoom=${zoom.toFixed(2)} deltaY=${Math.round(e.deltaY || 0)}`
    + ` deltaX=${Math.round(e.deltaX || 0)} deltaMode=${e.deltaMode || 0}`
    + ` accum=${Math.round(wheelAccum)}`
    + ` page=${reader ? reader.page : -1}`
    + ` pages=${reader ? reader.pages.length : 0} armed=${armed}`
    + ` anim=${scrollAnim.raf ? 1 : 0}`
    + ` focus=${active ? active.tagName : 'none'}`
    + `${active && active.id ? `.${active.id}` : ''}`
    + ` ui=${document.body.classList.contains('ui-visible') ? 1 : 0}`
    + ` thumb=${els.thumbDrawer.classList.contains('hidden') ? 0 : 1}`
    + ` settings=${els.settingsPanel.classList.contains('hidden') ? 0 : 1}`
    + (extra ? ` ${extra}` : ''), '');
}
function noteWheelNoTurn(reason, e) {
  const now = Date.now();
  if (!wheelNoTurnSince) wheelNoTurnSince = now;
  wheelNoTurnCount += 1;
  // A touchpad swipe legitimately spends a few events below one
  // notch; only sustained input with no turn is a stuck wheel.
  if (wheelNoTurnCount >= 3 && now - wheelNoTurnSince >= 700) {
    logWheelNoTurn(reason, e, `streak=${wheelNoTurnCount}`);
  }
}
function noteWheelTurned() {
  wheelNoTurnSince = 0;
  wheelNoTurnCount = 0;
}
function wheelDeltaPx(e, pageHeight) {
  let delta = e.deltaY;
  if (e.deltaMode === 1) delta *= 40;
  else if (e.deltaMode === 2) delta *= pageHeight;
  return delta;
}
function isMouseWheel(e) {
  return e.deltaMode !== 0
    || (Number.isInteger(e.deltaY) && Math.abs(e.deltaY) >= 50);
}
/* Delta for page-turn accumulation: one mouse notch is one page
   step whatever the driver reports (100px, 2 lines, ...). */
function pageWheelDelta(e) {
  let delta = wheelDeltaPx(e, 600);
  if (isMouseWheel(e) && delta !== 0 && Math.abs(delta) < 120) {
    delta = Math.sign(delta) * 120;
  }
  return delta;
}
/* Accumulate one wheel event; returns signed page steps. */
function accumulateWheelSteps(e) {
  const now = Date.now();
  if (now - wheelAccumAt > 800) wheelAccum = 0; // stale trickle
  wheelAccumAt = now;
  const { steps, rest } = ComicCore.wheelPageSteps(wheelAccum, pageWheelDelta(e));
  // Clamp the remainder below one notch; a saturated spin discards
  // its excess instead of banking phantom turns.
  wheelAccum = Math.abs(steps) >= 5
    ? 0 : Math.max(-119, Math.min(119, rest));
  return steps;
}
/* Run page steps; stop (and arm the tail swallow) at a volume
   boundary so one spin cannot confirm its own crossing. */
function runWheelSteps(steps, e) {
  const dir = steps > 0 ? 1 : -1;
  for (let i = 0; i < Math.abs(steps); i += 1) {
    const beforePage = reader.page;
    const beforeItem = reader.item && reader.item.id;
    const hasTarget = reader.index + dir >= 0
      && reader.index + dir < reader.siblings.length;
    if (dir > 0) nextPage(); else prevPage();
    if (reader.page !== beforePage
        || (reader.item && reader.item.id) !== beforeItem) {
      noteWheelTurned();
      continue;
    }
    // Boundary: arm toast, stay, or an async volume move started
    // (page/item unchanged until the next book lands).
    wheelAccum = 0;
    wheelBoundaryTail = { at: Date.now(), dir, itemId: beforeItem };
    const armed = boundaryArmState ? boundaryArmState().armedDelta : 0;
    const reason = armed === dir ? 'boundary-arm'
      : (settings.autoNextVolume && hasTarget
        ? 'boundary-move' : 'boundary-stay');
    logWheelNoTurn(reason, e, `steps=${steps}`, 5000);
    break;
  }
}
function isWheelBoundaryTail(e) {
  const dir = Math.sign(pageWheelDelta(e));
  if (!dir || dir !== wheelBoundaryTail.dir || !reader || !reader.item
      || reader.item.id !== wheelBoundaryTail.itemId
      || Date.now() - wheelBoundaryTail.at >= 300) return false;
  // Only while still sitting on that boundary: a click/keyboard
  // move away from it makes the next wheel a fresh input.
  const visible = reader.mode === 'book'
    ? visiblePages(reader.page, reader.pages.length) : [reader.page];
  return dir > 0
    ? visible[visible.length - 1] >= reader.pages.length - 1
    : visible[0] <= 0;
}
function overlayOpen(id) {
  const el = document.getElementById(id);
  return !!el && !el.classList.contains('hidden');
}
els.readerView.addEventListener('wheel', (e) => {
  if (view !== 'reader' || !reader) return;
  const target = e.target;
  if (target && target.closest
      && target.closest('.floating-bar, #thumbDrawer')) {
    logWheelNoTurn('bar-or-drawer', e);
    return;
  }
  if (e.ctrlKey) {
    e.preventDefault();
    if (reader.mode === 'webtoon') {
      const width = Math.min(2400, Math.max(320, (settings.webtoonWidth || 900) + (e.deltaY < 0 ? 60 : -60)));
      saveSettings({ webtoonWidth: width });
      els.webtoonStage.style.setProperty('--webtoon-width', `${width}px`);
      // Re-anchor pooled heights at the new column width (debounced
      // across wheel notches); also upgrades the display bucket.
      clearTimeout(widthRelayoutTimer);
      widthRelayoutTimer = setTimeout(() => {
        relayoutWebtoon();
        if (effectiveValue('trimMargins')) reapplyTrim();
      }, 120);
    } else {
      // Proportional zoom anchored on the cursor: a mouse notch
      // (120px) is x1.2, trackpad pinch trickle scales smoothly
      // instead of jumping a fixed step per event.
      const delta = Math.max(-300, Math.min(300,
        wheelDeltaPx(e, window.innerHeight || 600)));
      setZoomLevel(zoom * Math.exp(-delta * 0.0015),
        { x: e.clientX, y: e.clientY });
    }
    return;
  }
  // Nothing turns behind an open panel/menu/overlay.
  if (!els.settingsPanel.classList.contains('hidden')
      || isArchiveContentsOpen() || isReaderContextMenuOpen()
      || overlayOpen('helpOverlay')) {
    logWheelNoTurn('overlay-open', e);
    return;
  }
  const scroller = reader.mode === 'webtoon' ? els.webtoonStage
    : reader.mode === 'text' ? els.textStage
    : (settings.fit === 'width' || settings.fit === 'original') ? els.bookStage : null;
  if (!scroller && reader.mode === 'book' && zoom > 1) {
    // Zoomed: wheel pans the enlarged page; it must not turn the
    // page (which also reset zoom). Shift+wheel pans sideways.
    e.preventDefault();
    hideUi();
    settleZoomAnimToDisplay();
    const delta = wheelDeltaPx(e, window.innerHeight || 600);
    if (e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY)) {
      setPan({ x: pan.x - (e.deltaX || delta), y: pan.y });
    } else {
      setPan({ x: pan.x, y: pan.y - delta });
    }
    applyZoom();
    noteWheelTurned();
    return;
  }
  if (scroller) {
    // Mostly-horizontal input (shift+wheel, touchpad swipe) keeps the
    // native horizontal scroll of fit-original.
    if (Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
    e.preventDefault();
    hideUi();
    const delta = wheelDeltaPx(e, scroller.clientHeight);
    const maxScroll = Math.max(scroller.scrollHeight - scroller.clientHeight, 0);
    const base = (scrollAnim.raf && scrollAnim.el === scroller)
      ? scrollAnim.target : scroller.scrollTop;
    const atBoundary = (delta > 0 && base >= maxScroll - 2)
      || (delta < 0 && base <= 2);
    if (atBoundary && delta !== 0) {
      // Scrolling nowhere: accumulate toward a turn instead. One
      // notch past the end turns; the spin that merely arrived at
      // the end was consumed by scrolling, not counted here.
      if (isWheelBoundaryTail(e)) {
        wheelAccum = 0;
        logWheelNoTurn('boundary-tail', e, `scrollTop=${Math.round(base)} scrollMax=${Math.round(maxScroll)}`, 5000);
        return;
      }
      const steps = accumulateWheelSteps(e);
      if (!steps) {
        noteWheelNoTurn('scroller-boundary-accum', e);
        return;
      }
      wheelAccum = 0;
      if (reader.mode === 'webtoon') {
        const beforeItem = reader.item && reader.item.id;
        endOfVolume(steps > 0 ? 1 : -1);
        wheelBoundaryTail = {
          at: Date.now(), dir: steps > 0 ? 1 : -1, itemId: beforeItem,
        };
        logWheelNoTurn('webtoon-boundary', e,
          `scrollTop=${Math.round(base)} scrollMax=${Math.round(maxScroll)}`, 5000);
      } else {
        runWheelSteps(steps > 0 ? 1 : -1, e);
      }
      return;
    }
    wheelAccum = 0; // ordinary scrolling clears any boundary remainder
    // Mouse wheel: line mode, or large integer pixel deltas (a notch
    // is typically 100/120). Small fractional pixel deltas are a
    // touchpad. Each gets its own scale from the scroll settings.
    const scale = isMouseWheel(e) ? settings.wheelScale : settings.touchpadScale;
    animateScrollBy(scroller, delta * (scale ?? 1));
    noteWheelTurned();
    return;
  }
  if (reader.mode === 'book') {
    e.preventDefault();
    hideUi();
    if (isWheelBoundaryTail(e)) {
      wheelAccum = 0;
      logWheelNoTurn('boundary-tail', e, '', 5000);
      return;
    }
    const steps = accumulateWheelSteps(e);
    if (!steps) {
      noteWheelNoTurn('accumulating', e);
      return;
    }
    runWheelSteps(steps, e);
  }
}, { passive: false });

/* ---------- magnifier lens (book mode, G) ---------- */
export const MAGNIFIER_SIZE = 280;
export const MAGNIFIER_ZOOM = 2.5;
export function hideMagnifier() { els.magnifierLens.classList.add('hidden'); }
$('stageWrap').addEventListener('mousemove', (e) => {
  if (!settings.magnifier || view !== 'reader' || !reader
      || reader.mode !== 'book' || rotation !== 0) {
    hideMagnifier();
    return;
  }
  let target = null;
  let rect = null;
  for (const img of els.bookStage.querySelectorAll('img')) {
    let r = img.getBoundingClientRect();
    // fit-screen boxes fill the stage with object-fit:contain, so
    // the painted page is the letterboxed content rect inside it.
    if (settings.fit === 'screen' && !settings.noUpscale
        && img.naturalWidth && img.naturalHeight) {
      const scale = Math.min(r.width / img.naturalWidth,
        r.height / img.naturalHeight);
      const w = img.naturalWidth * scale;
      const h = img.naturalHeight * scale;
      r = {
        left: r.left + (r.width - w) / 2, top: r.top + (r.height - h) / 2,
        width: w, height: h,
      };
      r.right = r.left + w;
      r.bottom = r.top + h;
    }
    if (e.clientX >= r.left && e.clientX <= r.right
        && e.clientY >= r.top && e.clientY <= r.bottom) {
      target = img; rect = r; break;
    }
  }
  if (!target || !target.src || rect.width === 0) { hideMagnifier(); return; }
  const lens = els.magnifierLens;
  lens.classList.remove('hidden');
  lens.style.left = `${e.clientX - MAGNIFIER_SIZE / 2}px`;
  lens.style.top = `${e.clientY - MAGNIFIER_SIZE / 2}px`;
  lens.style.backgroundImage = `url("${target.src}")`;
  lens.style.backgroundSize = `${rect.width * MAGNIFIER_ZOOM}px ${rect.height * MAGNIFIER_ZOOM}px`;
  lens.style.backgroundPosition = `${MAGNIFIER_SIZE / 2 - (e.clientX - rect.left) * MAGNIFIER_ZOOM}px `
    + `${MAGNIFIER_SIZE / 2 - (e.clientY - rect.top) * MAGNIFIER_ZOOM}px`;
});
$('stageWrap').addEventListener('mouseleave', hideMagnifier);

/* Alt-hold shortcut hints: badges from data-shortcut attributes.
   Known toolbar buttons get their attribute assigned here when the
   HTML does not carry it yet, so hints work either way. Alt alone
   is preventDefault-ed on down and up so it cannot move focus to
   a menu bar / system menu; Alt+Enter fullscreen still works. */
const KNOWN_SHORTCUTS = {
  backBtn: 'Esc', modeBtn: 'M', spreadBtn: 'D', directionBtn: 'R',
  fitBtn: 'A', fullscreenBtn: 'F', libFullscreenBtn: 'F',
  magnifierBtn: 'G', thumbBtn: 'T',
  prevVolumeBtn: '[', nextVolumeBtn: ']',
  prevPageBtn: '←', nextPageBtn: '→',
  libUpBtn: 'Esc', // 열기 button opens a menu; its items show Ctrl+O / Ctrl+Shift+O
  basisSortBtn: 'B', libMoreBtn: '.', readerMoreBtn: '.',
  libSettingsBtn: 'Ctrl+,', readerSettingsBtn: 'Ctrl+,',
  selectionModeBtn: 'S', metaToggleBtn: 'I', viewToggleBtn: 'V',
  duplicatesOnlyBtn: 'U', tocBtn: 'C', archiveContentsBtn: 'E',
  readerRevealBtn: 'Shift+E',
  selectionRenameBtn: 'F2', selectionDeleteBtn: 'Del',
  selectionClearBtn: 'Esc', emptyClearSearchBtn: 'Esc',
  settingsCloseBtn: 'Esc', helpCloseBtn: 'Esc', tocCloseBtn: 'Esc',
  scanCancelBtn: 'Esc', loadingCancelBtn: 'Esc',
};
let shortcutHintsVisible = false;
export function showShortcutHints() {
  if (shortcutHintsVisible) { // Alt key repeat: just keep bars up
    if (view === 'reader') showUi();
    return;
  }
  for (const [id, key] of Object.entries(KNOWN_SHORTCUTS)) {
    const el = $(id);
    if (el && el.dataset && !el.dataset.shortcut) el.dataset.shortcut = key;
  }
  document.body.classList.add('alt-hints');
  for (const el of document.querySelectorAll('[data-shortcut]')) {
    if (el.classList && el.classList.contains('hidden')) continue;
    let badge = el.querySelector(':scope > .shortcut-hint');
    if (!badge) {
      badge = document.createElement('span');
      badge.className = 'shortcut-hint';
      badge.setAttribute('aria-hidden', 'true');
      el.appendChild(badge);
    }
    badge.textContent = el.dataset.shortcut;
    // Structural fallback; badge theme is CSS (.shortcut-hint).
    // In a dropdown menu the badge sits inline at the row end
    // (absolute would clip under the menu's overflow).
    if (el.closest && el.closest('.bar-menu')) {
      Object.assign(badge.style, { position: 'static', marginLeft: 'auto',
        pointerEvents: 'none', display: 'inline-block' });
    } else {
      Object.assign(badge.style, { position: 'absolute', top: '-7px',
        right: '-7px', zIndex: '30', pointerEvents: 'none',
        display: 'inline-block' });
    }
    if (typeof getComputedStyle === 'function'
        && getComputedStyle(el).position === 'static') {
      el.style.position = 'relative';
    }
  }
  shortcutHintsVisible = true;
  if (view === 'reader') showUi(); // hints live on the floating bars
}
function hideShortcutHints() {
  if (!shortcutHintsVisible) return;
  shortcutHintsVisible = false;
  document.body.classList.remove('alt-hints');
  for (const badge of document.querySelectorAll('.shortcut-hint')) {
    badge.style.display = 'none';
  }
  // Restart the normal auto-hide instead of snapping the bars away.
  if (view === 'reader') showUi();
}
document.addEventListener('keyup', (e) => {
  if (e.key !== 'Alt') return;
  e.preventDefault(); // Alt release must not activate a menu
  hideShortcutHints();
});
window.addEventListener('blur', hideShortcutHints);

