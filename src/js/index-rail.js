/* Quick-jump index rail (Hangul initials / A-Z).
   Library-internal state arrives via registerIndexRailContext to
   avoid a circular import with library.js. */
import { currentLocale, t } from './i18n.js';
import { els, view } from './state.js';
import { parseTagsEnabled } from './util.js';
import { itemRowTop } from './virtual.js';

let ctx = null;
export function registerIndexRailContext(c) { ctx = c; }

/* ---------- quick-jump index rail (ㄱ-ㅎ / A-Z) ---------- */
const railButtons = new Map();
let railSections = new Map();
let railOrderKey = '';
let railActiveGroup = null;
function buildRailButtons() {
  if (railButtons.size) return;
  for (const group of ComicCore.INDEX_GROUPS) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.textContent = group;
    btn.dataset.group = group;
    btn.setAttribute('aria-label', t('index.jump', { group }));
    btn.title = t('index.jump', { group });
    btn.addEventListener('click', () => jumpToIndexGroup(group, true));
    railButtons.set(group, btn);
    els.indexRail.appendChild(btn);
  }
}
export function updateIndexRail() {
  buildRailButtons();
  const order = ctx.libraryOrder();
  // Date orders scatter the groups; the rail only makes sense when
  // items are sorted by the basis itself.
  const usable = view === 'library' && ctx.hasLibraryPath()
    && ctx.displayedTotal() > 0
    && (order === 'asc' || order === 'desc');
  const wasHidden = els.indexRail.classList.contains('hidden');
  els.indexRail.classList.toggle('hidden', !usable);
  if (wasHidden === usable && ctx.onRailVisibilityChanged) {
    // Rail showing/hiding changes the list's right padding;
    // metrics must follow or column count drifts from the grid.
    ctx.onRailVisibilityChanged();
  }
  if (!usable) {
    railSections = new Map();
    els.indexBubble.classList.add('hidden');
    return;
  }
  const locale = currentLocale();
  const orderKey = `${order}|${ctx.libraryBasis()}|${parseTagsEnabled()}|${locale}`;
  if (orderKey !== railOrderKey) {
    railOrderKey = orderKey;
    for (const group of ComicCore.indexGroupOrder(order, locale)) {
      els.indexRail.appendChild(railButtons.get(group));
    }
  }
  // English rail: # + A-Z only; Hangul-initial groups are hidden even
  // when the backend section map contains them.
  const allowedGroups = new Set(ComicCore.indexGroupsForLocale(locale));
  for (const [group, btn] of railButtons) {
    btn.classList.toggle('hidden', !allowedGroups.has(group));
    btn.setAttribute('aria-label', t('index.jump', { group }));
    btn.title = t('index.jump', { group });
  }
  railSections = ctx.backendIndexUsable()
    ? ctx.getBackendIndex().sections
    : ComicCore.buildIndexSections(
      ctx.libView.items, ctx.libraryBasis(), parseTagsEnabled());
  const collecting = ctx.backendIndexUsable() && !ctx.getBackendIndex().complete;
  els.indexRail.classList.toggle('collecting', collecting);
  els.indexRail.title = collecting ? t('index.collecting') : '';
  els.indexRail.setAttribute('aria-label',
    collecting ? t('index.ariaCollecting') : t('index.aria'));
  for (const [group, btn] of railButtons) {
    btn.disabled = !railSections.has(group);
  }
  updateRailActive(true);
}
export function updateRailActive(force = false) {
  if (els.indexRail.classList.contains('hidden')) return;
  const index = ctx.firstVisibleIndex();
  const item = index >= 0 ? ctx.libView.items[index] : null;
  const group = item
    ? ComicCore.indexGroupForKey(
      ComicCore.itemBasisKey(item, ctx.libraryBasis(), parseTagsEnabled()))
    : null;
  if (!force && group === railActiveGroup) return;
  railActiveGroup = group;
  for (const [g, btn] of railButtons) {
    btn.classList.toggle('active', g === group);
    if (g === group) btn.setAttribute('aria-current', 'true');
    else btn.removeAttribute('aria-current');
  }
}
export function jumpToIndexGroup(group, focus = false) {
  if (!ComicCore.indexGroupsForLocale(currentLocale()).includes(group)) return false;
  const index = railSections.get(group);
  if (index === undefined || !ctx.libView.metrics) return false;
  const m = ctx.libView.metrics;
  els.libraryMain.scrollTop = Math.max(0,
    itemRowTop(index, m.cols, m.rowPitch, ctx.libTopOffset())
    - ctx.libTopOffset());
  ctx.renderLibraryWindow();
  const item = ctx.libView.items[index];
  if (item) {
    ctx.setPendingIndexJump(null);
    ctx.markLibrarySelected(item.id);
    if (focus) {
      const el = ctx.libView.nodes.get(index);
      if (el) el.focus({ preventScroll: true });
    }
  } else {
    // Items still streaming: scroll now, select on arrival.
    ctx.setPendingIndexJump({ group, index });
  }
  updateRailActive(true);
  return true;
}
/* Rail click/drag scrub with bubble. */
let railScrubbing = false;
function railGroupAt(clientY) {
  const rect = els.indexRail.getBoundingClientRect();
  const groups = ComicCore.indexGroupOrder(ctx.libraryOrder(), currentLocale());
  const ratio = Math.min(0.999, Math.max(0,
    (clientY - rect.top) / Math.max(rect.height, 1)));
  const at = Math.floor(ratio * groups.length);
  for (let d = 0; d < groups.length; d += 1) {
    for (const i of [at + d, at - d]) {
      if (i >= 0 && i < groups.length && railSections.has(groups[i])) {
        return groups[i];
      }
    }
  }
  return null;
}
function railScrubTo(clientY) {
  const group = railGroupAt(clientY);
  if (!group) return;
  els.indexBubble.textContent = group;
  els.indexBubble.classList.remove('hidden');
  jumpToIndexGroup(group);
}
els.indexRail.addEventListener('pointerdown', (e) => {
  railScrubbing = true;
  els.indexRail.setPointerCapture(e.pointerId);
  railScrubTo(e.clientY);
  e.preventDefault();
});
els.indexRail.addEventListener('pointermove', (e) => {
  if (railScrubbing) railScrubTo(e.clientY);
});
for (const evt of ['pointerup', 'pointercancel']) {
  els.indexRail.addEventListener(evt, () => {
    railScrubbing = false;
    els.indexBubble.classList.add('hidden');
  });
}

