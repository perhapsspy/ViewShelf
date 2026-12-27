/* Shortcut help tables: ONE source for the settings tab and the
   help overlay. The two static tables used to be hand-copied in
   index.html and drifted apart (and both missed keys the handler
   actually implements). Rows are [descriptionKey, keys] where keys
   is a literal key label, or [descriptionKey, null, keysKey] when
   the key label itself is localized (mouse/wheel/click wording).
   test/frontend.test.js cross-checks this list against the
   keydown handler in controls.js so a new shortcut cannot ship
   undocumented again. */
import { t } from './i18n.js';
import { $ } from './state.js';

export const SHORTCUT_GROUPS = [
  ['shortcut.group.reading', [
    ['shortcut.arrowsDesc', '← →'],
    ['shortcut.spaceDesc', 'Space · PgDn · ↓'],
    ['shortcut.shiftSpaceDesc', 'Shift+Space'],
    ['shortcut.pageUpDesc', 'PgUp · ↑ · Backspace'],
    ['shortcut.ctrlPageDesc', 'Ctrl+PgDn / PgUp'],
    ['shortcut.homeEndDesc', 'Home / End'],
    ['shortcut.volumeDesc', '[ ]'],
    ['shortcut.wheelDesc', null, 'shortcut.wheelKey'],
    ['shortcut.clickZoneDesc', null, 'shortcut.clickZoneKey'],
    ['shortcut.mouseBtnDesc', null, 'shortcut.mouseBtnKey'],
  ]],
  ['shortcut.group.screen', [
    ['shortcut.fullscreenDesc', 'F · F11 · Alt+Enter'],
    ['shortcut.escDesc', 'Esc'],
    ['shortcut.tabDesc', 'Tab'],
    ['shortcut.settingsDesc', 'Ctrl+,'],
    ['shortcut.moreDesc', '.'],
    ['shortcut.modeKeysDesc', 'M / D / R / A / T'],
    ['preset.webtoon', '5'],
    ['shortcut.spreadDirDesc', '6 / 7'],
    ['shortcut.spreadToggleDesc', '2'],
    ['shortcut.fitPresetDesc', '8 / 9·1 / 0'],
    ['shortcut.magnifierOffsetDesc', 'G / O'],
    ['shortcut.zoomDesc', '+·= / -·_'],
    ['shortcut.ctrlWheelDesc', null, 'shortcut.ctrlWheelKey'],
    ['shortcut.rotateDesc', 'Shift+R'],
    ['shortcut.tocDesc', 'C'],
    ['reader.archiveContents', 'E'],
    ['reader.revealInExplorer', 'Shift+E'],
    ['shortcut.helpDesc', null, 'shortcut.helpKey'],
  ]],
  ['shortcut.group.library', [
    ['shortcut.openFileDesc', 'Ctrl+O / Ctrl+Shift+O'],
    ['shortcut.searchDesc', 'Ctrl+F'],
    ['shortcut.libArrowsDesc', null, 'shortcut.libArrowsKey'],
    ['shortcut.libHomeEndDesc', 'Home / End'],
    ['shortcut.rangeDesc', null, 'shortcut.rangeKey'],
    ['shortcut.multiDesc2', null, 'shortcut.multiKey'],
    ['shortcut.selectAllDesc', 'Ctrl+A'],
    ['basis.sortTitle', 'B'],
    ['shortcut.selectionModeDesc', 'S'],
    ['library.metaAria', 'I'],
    ['library.viewToggle', 'V'],
    ['dup.only', 'U'],
    ['shortcut.indexDesc', null, 'shortcut.indexKey2'],
    ['shortcut.libCtrlWheelDesc', null, 'shortcut.libCtrlWheelKey'],
    ['shortcut.contextDesc', null, 'shortcut.contextKey'],
    ['shortcut.altHintDesc', null, 'shortcut.altHintKey'],
  ]],
  ['shortcut.group.culling', [
    ['shortcut.cullRateDesc', '0-5'],
    ['shortcut.cullFlagDesc', 'P / X'],
    ['shortcut.cullCompareDesc', 'C'],
  ]],
  ['shortcut.group.file', [
    ['shortcut.deleteDesc', 'Del / Shift+Del'],
    ['shortcut.renameDesc', 'F2'],
    ['shortcut.inlineDesc', null, 'shortcut.inlineKey'],
    ['shortcut.pasteDesc', 'Ctrl+V'],
  ]],
];

function buildShortcutTable(table) {
  if (!table) return;
  const rows = [];
  for (const [groupKey, entries] of SHORTCUT_GROUPS) {
    const groupRow = document.createElement('tr');
    groupRow.className = 'shortcut-group';
    const groupCell = document.createElement('td');
    groupCell.setAttribute('colspan', '2');
    groupCell.textContent = t(groupKey);
    groupRow.appendChild(groupCell);
    rows.push(groupRow);
    for (const [descKey, keys, keysKey] of entries) {
      const row = document.createElement('tr');
      const desc = document.createElement('td');
      desc.textContent = t(descKey);
      const keysCell = document.createElement('td');
      keysCell.className = 'keys';
      const kbd = document.createElement('kbd');
      kbd.textContent = keysKey ? t(keysKey) : keys;
      keysCell.appendChild(kbd);
      row.append(desc, keysCell);
      rows.push(row);
    }
  }
  table.replaceChildren(...rows);
}

/* Rebuild both tables in the current language. Called at startup
   and on every language switch (settings.applyLanguage). */
export function renderShortcutTables() {
  buildShortcutTable($('settingsShortcutTable'));
  buildShortcutTable($('helpShortcutTable'));
}
