/* Pure layout math for library virtualization, scroll-mode image
   pooling, and display-downscale bucketing. No DOM access: every
   function is unit-testable from Node (test/frontend.test.js). */

/* Fixed library cell geometry. styles.css pins the same numbers:
   grid cell = border 2 + padding 16 + cover (colW-18)*4/3 + name
   (margin 8 + height 36) + tags (2 + 19 + 2) + meta (2 + 14);
   list cell = max(coverH, name 18 + tags 23 + meta 16) + padding 12
   + border 2. If either side changes, change both. */
export const LIB_GRID_GAP = 16;
export const LIB_LIST_GAP = 4;
export const LIB_MAIN_PADDING = 16;

export function libraryMetrics({ containerWidth, thumbSize, mode }) {
  const width = Math.max(0, containerWidth || 0);
  if (mode === 'list') {
    const listW = Math.min(96, Math.max(32, Math.round(thumbSize * 0.35)));
    const coverH = Math.round(listW * 4 / 3);
    const cellH = Math.max(coverH, 57) + 14;
    return {
      mode, cols: 1, colW: width, cellH, gap: LIB_LIST_GAP,
      rowPitch: cellH + LIB_LIST_GAP,
    };
  }
  const minCol = Math.min(thumbSize, width) || thumbSize;
  const cols = Math.max(1, Math.floor((width + LIB_GRID_GAP) / (minCol + LIB_GRID_GAP)));
  const colW = (width - (cols - 1) * LIB_GRID_GAP) / cols;
  const coverH = Math.max(0, colW - 18) * 4 / 3;
  const cellH = coverH + 101;
  return {
    mode, cols, colW, cellH, gap: LIB_GRID_GAP,
    rowPitch: cellH + LIB_GRID_GAP,
  };
}

/* Which slice of `count` items to materialize for a scroll position.
   topOffset is the grid's offset inside the scroller content (main
   padding). Rendered rows cover the viewport plus overscanPx on both
   sides; topPad/bottomPad are spacer paddings that keep the total
   scroll height identical to a full render:
   topPad + windowHeight + bottomPad === totalHeight. */
export function virtualWindow({
  count, cols, cellH, gap, scrollTop, viewportH, overscanPx = 600,
  topOffset = LIB_MAIN_PADDING,
}) {
  const rowPitch = cellH + gap;
  const rows = count > 0 ? Math.ceil(count / cols) : 0;
  const totalHeight = rows > 0 ? rows * cellH + (rows - 1) * gap : 0;
  if (!rows) {
    return {
      rows: 0, startRow: 0, endRow: -1, start: 0, end: 0,
      topPad: 0, bottomPad: 0, totalHeight: 0, rowPitch,
    };
  }
  const rel = Math.max(0, (scrollTop || 0) - topOffset);
  const firstRow = Math.min(rows - 1, Math.floor(rel / rowPitch));
  const lastRow = Math.min(rows - 1,
    Math.floor((rel + Math.max(viewportH || 0, 1) - 1) / rowPitch));
  const overscanRows = Math.max(0, Math.ceil(overscanPx / rowPitch));
  const startRow = Math.max(0, firstRow - overscanRows);
  const endRow = Math.min(rows - 1, lastRow + overscanRows);
  return {
    rows, startRow, endRow, rowPitch, totalHeight,
    start: startRow * cols,
    end: Math.min(count, (endRow + 1) * cols),
    topPad: startRow * rowPitch,
    bottomPad: (rows - 1 - endRow) * rowPitch,
  };
}

/* Content-space top of an item's row (for scroll restore / anchoring). */
export function itemRowTop(index, cols, rowPitch, topOffset = LIB_MAIN_PADDING) {
  return topOffset + Math.floor(index / cols) * rowPitch;
}

/* ---------- scroll-mode image pooling ---------- */

/* Prefix-sum page tops from display heights (+ flex gap). */
export function pageTops(heights, gap = 0) {
  const tops = new Array(heights.length);
  let y = 0;
  for (let i = 0; i < heights.length; i += 1) {
    tops[i] = y;
    y += (heights[i] || 0) + gap;
  }
  return tops;
}

/* Last page whose top is at or above `mid` (the "current" page for a
   viewport-middle probe). Binary search over cached tops: no layout
   reads per scroll event. */
export function currentPageAt(tops, mid) {
  if (!tops.length) return 0;
  let lo = 0;
  let hi = tops.length - 1;
  let ans = 0;
  while (lo <= hi) {
    const m = (lo + hi) >> 1;
    if (tops[m] <= mid) { ans = m; lo = m + 1; } else hi = m - 1;
  }
  return ans;
}

/* Scroll compensation for a page whose display height changed
   (placeholder estimate -> true height, trim applied/released).
   Only a page entirely above the viewport top shifts everything
   in view, so only then scrollTop moves by the same delta and
   the content being read stays put. A page straddling or below
   the top needs no compensation. */
export function heightCorrectionDelta({ top, oldH, newH, scrollTop }) {
  if (!(newH > 0) || Math.abs(newH - oldH) < 0.5) return 0;
  return top + oldH <= scrollTop ? newH - oldH : 0;
}

/* Pool ranges for scroll mode. Pages intersecting the load band
   (viewport ± loadScreens) get an img src; pages outside the wider
   keep band (viewport ± keepScreens) have src released. The gap
   between bands is hysteresis so boundary pages don't thrash.
   maxKeep caps decoded pages when pages are short. Invariants:
   load ⊆ keep, keep count ≤ maxKeep, and current ∈ keep whenever
   current is inside the keep band (normal scrolling). */
export function poolRange({
  tops, heights, scrollTop, viewportH, current = 0,
  loadScreens = 1.5, keepScreens = 3, maxKeep = 48,
}) {
  const count = tops.length;
  if (!count) {
    return { loadStart: 0, loadEnd: -1, keepStart: 0, keepEnd: -1 };
  }
  const vh = Math.max(viewportH || 0, 1);
  const band = (screens) => {
    const top = scrollTop - screens * vh;
    const bottom = scrollTop + vh + screens * vh;
    // First page whose bottom edge is below the band top.
    let lo = 0;
    let hi = count - 1;
    let start = count - 1;
    while (lo <= hi) {
      const m = (lo + hi) >> 1;
      if (tops[m] + (heights[m] || 0) > top) { start = m; hi = m - 1; } else lo = m + 1;
    }
    // Last page whose top edge is above the band bottom.
    lo = 0; hi = count - 1;
    let end = 0;
    while (lo <= hi) {
      const m = (lo + hi) >> 1;
      if (tops[m] < bottom) { end = m; lo = m + 1; } else hi = m - 1;
    }
    return [start, end];
  };
  let [keepStart, keepEnd] = band(keepScreens);
  let [loadStart, loadEnd] = band(loadScreens);
  const cur = Math.min(Math.max(current, 0), count - 1);
  // Note: during an animated jump `current` is the landing page,
  // far outside the band; the keep range must stay on the band
  // (expanding it to cover current would keep everything between).
  if (keepEnd - keepStart + 1 > maxKeep) {
    const center = Math.min(Math.max(cur, keepStart), keepEnd);
    keepStart = Math.min(Math.max(center - Math.floor(maxKeep / 2), keepStart),
      keepEnd - maxKeep + 1);
    keepEnd = keepStart + maxKeep - 1;
  }
  loadStart = Math.max(loadStart, keepStart);
  loadEnd = Math.min(loadEnd, keepEnd);
  if (loadStart > loadEnd) {
    const at = Math.min(Math.max(cur, keepStart), keepEnd);
    loadStart = at;
    loadEnd = at;
  }
  return { loadStart, loadEnd, keepStart, keepEnd };
}

/* ---------- thumbnail drawer window (v2.7.2) ---------- */

/* Fixed drawer geometry. styles.css pins the same numbers:
   thumb cell 72px wide, gap 8px, drawer padding 12px sides.
   The drawer track is absolutely positioned cells inside a
   totalWidth-wide track, so only the window below materializes
   regardless of page count. */
export const THUMB_CELL_W = 72;
export const THUMB_GAP = 8;
export const THUMB_PADDING = 12;

export function thumbWindow({
  count, scrollLeft, viewportW, overscanPx = 400,
  cellW = THUMB_CELL_W, gap = THUMB_GAP, padding = THUMB_PADDING,
}) {
  const pitch = cellW + gap;
  const totalWidth = count > 0
    ? padding * 2 + count * cellW + (count - 1) * gap
    : padding * 2;
  if (!count) return { start: 0, end: 0, totalWidth, pitch };
  const left = Math.max(0, (scrollLeft || 0) - overscanPx);
  const right = (scrollLeft || 0) + Math.max(viewportW || 0, 1) + overscanPx;
  const start = Math.min(count - 1,
    Math.max(0, Math.floor((left - padding) / pitch)));
  const end = Math.min(count,
    Math.max(start + 1, Math.ceil((right - padding) / pitch)));
  return { start, end, totalWidth, pitch };
}

/* Content-space left edge of a drawer cell. */
export function thumbCellLeft(index, {
  cellW = THUMB_CELL_W, gap = THUMB_GAP, padding = THUMB_PADDING,
} = {}) {
  return padding + index * (cellW + gap);
}

/* Spacer heights for the virtualized scroll-mode column: the
   rendered window [start, end] sits between two spacer divs in a
   flex column with `gap` between every child. topPad + gap +
   windowHeight + gap + bottomPad === totalHeight exactly, so the
   scrollbar never changes size as windows swap. A spacer is
   omitted (height 0, no flex gap) at the column ends. */
export function webtoonSpacers({ tops, heights, start, end, gap = 0 }) {
  const count = tops.length;
  if (!count || end < start) return { topPad: 0, bottomPad: 0, totalHeight: 0 };
  const totalHeight = tops[count - 1] + (heights[count - 1] || 0);
  const topPad = start > 0 ? Math.max(0, tops[start] - gap) : 0;
  const windowBottom = tops[end] + (heights[end] || 0);
  const bottomPad = end < count - 1
    ? Math.max(0, totalHeight - windowBottom - gap)
    : 0;
  return { topPad, bottomPad, totalHeight };
}

/* ---------- display downscale bucketing ---------- */

export const MAX_DIM_BUCKETS = [1024, 1600, 2048, 2560];

/* Smallest bucket covering the needed display pixels; needs beyond
   the largest bucket cap there (zoom/original requests bypass this). */
export function bucketMaxDim(needPx) {
  const need = Number(needPx);
  if (!Number.isFinite(need) || need <= 0) return MAX_DIM_BUCKETS[1];
  for (const bucket of MAX_DIM_BUCKETS) {
    if (need <= bucket) return bucket;
  }
  return MAX_DIM_BUCKETS[MAX_DIM_BUCKETS.length - 1];
}

/* ---------- rubber-band selection (v2.1.0) ---------- */

/* Indices of cells intersecting a content-space rectangle (the
   drag band), for the fixed library geometry. Works for items
   that are not rendered: selection is by index, so a band swept
   while auto-scrolling selects everything it passed over.
   rect = {x1, y1, x2, y2} in scroller content coordinates
   (padding included); leftOffset/topOffset default to the main
   padding. */
export function rubberBandIndices({
  count, cols, colW, cellH, gap, rect,
  leftOffset = LIB_MAIN_PADDING, topOffset = LIB_MAIN_PADDING,
}) {
  if (!count || !cols || !rect) return [];
  const x1 = Math.min(rect.x1, rect.x2);
  const x2 = Math.max(rect.x1, rect.x2);
  const y1 = Math.min(rect.y1, rect.y2);
  const y2 = Math.max(rect.y1, rect.y2);
  const rowPitch = cellH + gap;
  const colPitch = colW + gap;
  const rows = Math.ceil(count / cols);
  const firstRow = Math.min(rows - 1, Math.max(0,
    Math.floor((y1 - topOffset) / rowPitch)));
  const lastRow = Math.min(rows - 1, Math.max(0,
    Math.floor((y2 - topOffset) / rowPitch)));
  const firstCol = Math.min(cols - 1, Math.max(0,
    Math.floor((x1 - leftOffset) / colPitch)));
  const lastCol = Math.min(cols - 1, Math.max(0,
    Math.floor((x2 - leftOffset) / colPitch)));
  const out = [];
  for (let row = firstRow; row <= lastRow; row += 1) {
    // Skip rows the band only touches in the gap between cells.
    const cellTop = topOffset + row * rowPitch;
    if (cellTop + cellH < y1 || cellTop > y2) continue;
    for (let col = firstCol; col <= lastCol; col += 1) {
      const cellLeft = leftOffset + col * colPitch;
      if (cellLeft + colW < x1 || cellLeft > x2) continue;
      const index = row * cols + col;
      if (index < count) out.push(index);
    }
  }
  return out;
}
