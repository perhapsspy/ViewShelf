/* Animated scroll engine + drag-to-scroll with inertia. */
// <imports>
import { hideUi } from './menu.js';
import { els, reader, settings, view, zoom } from './state.js';
// </imports>

/* ---------- animated scroll engine ----------
   Target-accumulating rAF scroller shared by wheel, keyboard and
   page jumps. New input mid-animation retargets from the current
   position toward (old target + delta), so motion never jumps or
   loses distance. Duration/easing come from the scroll settings. */
export const scrollAnim = { raf: null, el: null, from: 0, target: 0, lastSet: 0, start: 0, duration: 0 };
export const SCROLL_EASINGS = {
  linear: (t) => t,
  easeOut: (t) => 1 - Math.pow(1 - t, 3),
  easeInOut: (t) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2),
};
export function cancelScrollAnim() {
  if (scrollAnim.raf) cancelAnimationFrame(scrollAnim.raf);
  scrollAnim.raf = null;
  scrollAnim.el = null;
  scrollAnim.from = 0;
  scrollAnim.target = 0;
  scrollAnim.lastSet = 0;
  scrollAnim.start = 0;
  scrollAnim.duration = 0;
}
/* A rAF loop that died (hidden window, throttled frame) must not
   wedge every later scroll: a running animation far past its
   duration is treated as dead and restarted from the live
   position instead of retargeting a loop that never runs. */
function scrollAnimStale() {
  return !!scrollAnim.raf
    && performance.now() - scrollAnim.start > scrollAnim.duration + 600;
}
export function animateScrollTo(el, target, opts = {}) {
  const max = Math.max(el.scrollHeight - el.clientHeight, 0);
  const clamped = Math.min(Math.max(target, 0), max);
  let duration = settings.smoothScrollMs ?? 280;
  if (opts.maxDuration !== undefined) duration = Math.min(duration, opts.maxDuration);
  if (scrollAnimStale()) cancelScrollAnim();
  if (el._cancelInertia) el._cancelInertia();
  if (duration <= 0 || Math.abs(clamped - el.scrollTop) < 0.5) {
    cancelScrollAnim();
    el.scrollTop = clamped;
    return;
  }
  scrollAnim.el = el;
  scrollAnim.from = el.scrollTop;
  scrollAnim.target = clamped;
  scrollAnim.lastSet = el.scrollTop;
  scrollAnim.start = performance.now();
  scrollAnim.duration = duration;
  if (scrollAnim.raf) return; // running loop picks up the new params
  const step = (now) => {
    if (!scrollAnim.el) { scrollAnim.raf = null; return; }
    // Height compensation (placeholder -> true height above the
    // viewport) shifts scrollTop outside the animation. Shift the
    // whole curve by that external delta instead of snapping back
    // to the absolute position, which read as a one-line rescroll.
    const external = scrollAnim.el.scrollTop - scrollAnim.lastSet;
    if (external) {
      scrollAnim.from += external;
      scrollAnim.target += external;
    }
    const t = Math.min(1, (now - scrollAnim.start) / scrollAnim.duration);
    const ease = SCROLL_EASINGS[settings.scrollEasing] || SCROLL_EASINGS.easeOut;
    scrollAnim.el.scrollTop = scrollAnim.from
      + (scrollAnim.target - scrollAnim.from) * ease(t);
    scrollAnim.lastSet = scrollAnim.el.scrollTop;
    if (t < 1) {
      scrollAnim.raf = requestAnimationFrame(step);
    } else {
      scrollAnim.raf = null;
      scrollAnim.el = null;
    }
  };
  scrollAnim.raf = requestAnimationFrame(step);
}
export function animateScrollBy(el, delta, opts = {}) {
  const base = (scrollAnim.raf && scrollAnim.el === el && !scrollAnimStale())
    ? scrollAnim.target : el.scrollTop;
  animateScrollTo(el, base + delta, opts);
}

/* ---------- drag-to-scroll (webtoon + tall book pages) ---------- */
export function attachDragScroll(stage, isActive) {
  let drag = null;
  let inertiaRaf = null;
  stage._cancelInertia = () => {
    if (inertiaRaf) cancelAnimationFrame(inertiaRaf);
    inertiaRaf = null;
  };
  stage.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || !isActive()) return;
    cancelScrollAnim();
    if (inertiaRaf) cancelAnimationFrame(inertiaRaf);
    inertiaRaf = null;
    drag = {
      startY: e.clientY, startX: e.clientX,
      appliedDy: 0, appliedDx: 0,
      lastY: e.clientY, lastT: performance.now(), velocity: 0, moved: false,
    };
  });
  stage.addEventListener('pointermove', (e) => {
    if (!drag) return;
    const dy = e.clientY - drag.startY;
    const dx = e.clientX - drag.startX;
    if (!drag.moved && Math.hypot(dx, dy) < 5) return; // click threshold
    if (!drag.moved) {
      drag.moved = true;
      hideUi();
      stage.classList.add('dragging');
      stage.setPointerCapture(e.pointerId);
    }
    const now = performance.now();
    const dt = Math.max(now - drag.lastT, 1);
    // Smoothed velocity: a single last-sample spike must not fling.
    const sample = (e.clientY - drag.lastY) / dt; // px per ms
    drag.velocity = drag.velocity * 0.7 + sample * 0.3;
    drag.lastY = e.clientY;
    drag.lastT = now;
    drag.pendingDy = dy;
    drag.pendingDx = dx;
    if (!drag.raf) {
      drag.raf = requestAnimationFrame(() => {
        if (!drag) return;
        drag.raf = null;
        applyDragDelta();
      });
    }
    e.preventDefault();
  });
  /* Apply only the pointer movement since the last frame to the
     CURRENT scrollTop. The old absolute form (startScrollTop - dy)
     undid any height compensation that landed mid-drag, snapping
     the view back by that delta on the next pointermove — the
     repeated one-line upward rescroll while dragging. */
  const applyDragDelta = () => {
    if (!drag || drag.pendingDy === undefined) return;
    stage.scrollTop -= drag.pendingDy - drag.appliedDy;
    stage.scrollLeft -= drag.pendingDx - drag.appliedDx;
    drag.appliedDy = drag.pendingDy;
    drag.appliedDx = drag.pendingDx;
  };
  const endDrag = (e) => {
    if (!drag) return;
    const wasMoved = drag.moved;
    if (drag.raf) cancelAnimationFrame(drag.raf);
    if (wasMoved) applyDragDelta();
    // Holding still before release must not fling with stale speed.
    let velocity = performance.now() - drag.lastT > 80 ? 0 : drag.velocity;
    drag = null;
    stage.classList.remove('dragging');
    if (!wasMoved) return;
    // Swallow the click that follows a real drag.
    const swallow = (ev) => { ev.stopPropagation(); ev.preventDefault(); };
    stage.addEventListener('click', swallow, { capture: true, once: true });
    setTimeout(() => stage.removeEventListener('click', swallow, { capture: true }), 50);
    // Inertia: keep scrolling with decaying velocity.
    const friction = Math.min(0.999, Math.max(0.5, settings.inertiaFriction || 0.94));
    let last = performance.now();
    const step = (now) => {
      const dt = now - last;
      last = now;
      velocity *= Math.pow(friction, dt / 16.7);
      if (Math.abs(velocity) < 0.02) { inertiaRaf = null; return; }
      stage.scrollTop -= velocity * dt;
      inertiaRaf = requestAnimationFrame(step);
    };
    if (Math.abs(velocity) > 0.05) inertiaRaf = requestAnimationFrame(step);
  };
  stage.addEventListener('pointerup', endDrag);
  stage.addEventListener('pointercancel', endDrag);
}
attachDragScroll(els.webtoonStage, () => view === 'reader' && reader && reader.mode === 'webtoon');
attachDragScroll(els.bookStage, () => view === 'reader' && reader && reader.mode === 'book'
  && zoom <= 1 && (settings.fit === 'width' || settings.fit === 'original'));
