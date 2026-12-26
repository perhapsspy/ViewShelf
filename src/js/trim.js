/* Margin trimming analysis + image correction filter. */
// <imports>
import { effectiveSettings, effectiveValue } from './book-settings.js';
import { $, els, hooks, reader, settings, view } from './state.js';
// </imports>

/* ---------- margin trimming ----------
   Analyze a downscaled copy on canvas; clip uniform white/black
   margins with clip-path inset. Any failure (tainted canvas, decode
   error, colored margins) leaves the original image untouched.
   Results are cached per page URL + strength. */
export const trimCache = new Map();
export function loadImageEl(src, cors) {
  return new Promise((resolve, reject) => {
    const img = new Image();
    if (cors) img.crossOrigin = 'anonymous';
    img.onload = () => resolve(img);
    img.onerror = reject;
    img.src = src;
  });
}
export async function analyzeTrim(url, mode) {
  const key = `${url}|${effectiveValue('trimStrength')}|${mode}`;
  if (trimCache.has(key)) return trimCache.get(key);
  const promise = (async () => {
    try {
      let source = null;
      try {
        source = await loadImageEl(url, true); // CORS-clean if served so
      } catch {
        try {
          const res = await fetch(url);
          if (!res.ok) throw new Error('fetch failed');
          source = await createImageBitmap(await res.blob());
        } catch {
          source = await loadImageEl(url, false); // may taint; caught below
        }
      }
      const natW = source.naturalWidth || source.width;
      const natH = source.naturalHeight || source.height;
      if (!natW || !natH) return null;
      // Webtoon trims left/right only: sample a center band so a very
      // tall image still gets horizontal resolution after downscaling.
      let sy = 0; let sh = natH;
      if (mode === 'webtoon' && natH > natW * 2) {
        sh = Math.round(natW * 2);
        sy = Math.round((natH - sh) / 2);
      }
      const scale = Math.min(1, 320 / natW, 640 / sh);
      const w = Math.max(8, Math.round(natW * scale));
      const h = Math.max(8, Math.round(sh * scale));
      const canvas = document.createElement('canvas');
      canvas.width = w; canvas.height = h;
      const ctx = canvas.getContext('2d', { willReadFrequently: true });
      ctx.drawImage(source, 0, sy, natW, sh, 0, 0, w, h);
      if (source.close) source.close(); // ImageBitmap: release decode
      const { data } = ctx.getImageData(0, 0, w, h); // throws if tainted
      const bounds = ComicCore.trimBounds(data, w, h, effectiveValue('trimStrength'));
      if (!bounds) return null;
      if (mode === 'webtoon') {
        bounds.top = 0; bounds.bottom = 0;
        if (bounds.left < 0.004 && bounds.right < 0.004) return null;
      }
      return { ...bounds, naturalWidth: natW, naturalHeight: natH };
    } catch {
      return null;
    }
  })();
  if (trimCache.size > 400) trimCache.clear();
  trimCache.set(key, promise);
  return promise;
}
export function clearTrim(img) {
  img.style.clipPath = '';
  img.style.transform = '';
  img.style.transformOrigin = '';
  img.style.width = '';
  img.style.maxWidth = '';
}
export async function applyTrim(img, mode) {
  if (!effectiveValue('trimMargins') || !img.src) return;
  // Trimming loads/decodes a second copy; never let it compete with
  // the visible page's first raster (original-size freeze feel).
  await new Promise((r) => (window.requestIdleCallback
    ? requestIdleCallback(r, { timeout: 1200 }) : setTimeout(r, 120)));
  const url = img.src;
  const bounds = await analyzeTrim(url, mode);
  if (!bounds || !img.isConnected || img.src !== url || !effectiveValue('trimMargins')) return;
  const pct = (v) => `${(v * 100).toFixed(2)}%`;
  img.style.clipPath = `inset(${pct(bounds.top)} ${pct(bounds.right)} ${pct(bounds.bottom)} ${pct(bounds.left)})`;
  if (mode === 'webtoon') {
    // Widen the column slot so the un-clipped content keeps its size,
    // and shift it back to center. Height grows with width (layout),
    // which is what we want in a scrolling column.
    const keep = 1 - bounds.left - bounds.right;
    if (keep < 1) {
      img.style.width = `${(100 / keep).toFixed(2)}%`;
      let maxW = (settings.webtoonWidth || 900) / keep;
      if (settings.noUpscale) maxW = Math.min(maxW, bounds.naturalWidth);
      img.style.maxWidth = `${maxW}px`;
      const center = (bounds.left + (1 - bounds.right)) / 2;
      img.style.transform = `translateX(${((0.5 - center) * 100).toFixed(2)}%)`;
    }
  } else if (!settings.spread && settings.fit !== 'width' && settings.fit !== 'original') {
    // Single page: scale clipped content back up to fill the box.
    // Spread and fit-width/original keep their layout (clip only),
    // since scaling there would overlap the facing page / scrollbar.
    const keepX = 1 - bounds.left - bounds.right;
    const keepY = 1 - bounds.top - bounds.bottom;
    let scale = Math.min(1 / keepX, 1 / keepY, 1.6);
    if (settings.noUpscale && img.clientWidth > 0) {
      scale = Math.min(scale, bounds.naturalWidth / img.clientWidth);
    }
    if (scale > 1.01) {
      const cx = ((bounds.left + (1 - bounds.right)) / 2) * 100;
      const cy = ((bounds.top + (1 - bounds.bottom)) / 2) * 100;
      img.style.transformOrigin = `${cx}% ${cy}%`;
      img.style.transform = `scale(${scale.toFixed(3)})`;
    }
  }
}
export function reapplyTrim() {
  for (const img of els.bookStage.querySelectorAll('img')) {
    clearTrim(img);
    if (img.complete && img.naturalWidth) applyTrim(img, 'book');
  }
  for (const img of els.webtoonStage.querySelectorAll('img')) {
    clearTrim(img);
    // Pooled-out placeholders have no src: leave their aspect-ratio
    // box alone; trim re-applies when they pool back in and load.
    if (img.getAttribute('src') && img.complete && img.naturalWidth) {
      applyTrim(img, 'webtoon').then(() => {
        if (hooks.trimApplied) hooks.trimApplied(img);
      });
    }
  }
}
export let trimResizeTimer = null;
window.addEventListener('resize', () => {
  if (!effectiveValue('trimMargins') || view !== 'reader' || !reader || reader.mode !== 'book') return;
  clearTimeout(trimResizeTimer);
  trimResizeTimer = setTimeout(reapplyTrim, 200);
});

/* ---------- image correction (brightness/contrast/gamma/...) ---------- */
export function applyImageAdjust() {
  document.documentElement.style.setProperty(
    '--page-filter', ComicCore.imageFilterCss(effectiveSettings()),
  );
  const table = ComicCore.gammaTableValues(effectiveValue('gamma'));
  for (const id of ['gammaFuncR', 'gammaFuncG', 'gammaFuncB']) {
    const el = $(id);
    if (el) el.setAttribute('tableValues', table);
  }
}
