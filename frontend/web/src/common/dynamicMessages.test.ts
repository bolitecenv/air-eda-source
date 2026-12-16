import { describe, expect, it } from 'vitest';
import { localizedResultAdapter } from '../analysis/analysisResults';
import {
  FIELD_LABEL,
  ISSUE_TEXT,
  ITEM_NOUN,
  PAD_SHAPES,
  PIN_ORIENTATIONS,
  PIN_TYPES,
  SERVER_MESSAGE,
} from '../library/libraryEditorConfig';
import { libraryError } from '../library/useLibraryDraft';
import { VIA_DISPLAY_KINDS, viaKindLabel } from '../pcb/viaDisplay';
import { KEY_BINDING_ACTIONS } from './keyboard/keyBindings';
import { SHEET_COLOR_PRESETS } from './sheetColors';
import { hasText, localText, localized } from './catalog';

describe('dynamic editor messages', () => {
  it('keeps translation keys separate from library values, shortcuts and editor IDs', () => {
    const keys = [
      ...[...PAD_SHAPES, ...PIN_ORIENTATIONS, ...PIN_TYPES].map(([, key]) => key),
      ...['digital', 'analog', 'clock', 'reset', 'power', 'ground', 'unspecified'].map((type) => `schematic.signal.${type}`),
      ...FIELD_LABEL.values(),
      ...ISSUE_TEXT.values(),
      ...ITEM_NOUN.values(),
      ...SERVER_MESSAGE.values(),
      ...KEY_BINDING_ACTIONS.map((action) => action.labelKey),
      ...SHEET_COLOR_PRESETS.map((preset) => preset.labelKey),
      ...VIA_DISPLAY_KINDS.map((via) => via.labelKey),
    ];
    for (const key of keys) expect(hasText(key), key).toBe(true);
  });

  it.each([
    ['ja', '電源入力', 'マイクロビア', '最後のパッド', '電磁解析'],
    ['en', 'Power input', 'Microvia', 'one pad', 'Electromagnetic analysis'],
    ['zh-CN', '电源输入', '微孔', '一个焊盘', '电磁分析'],
    ['zh-TW', '電源輸入', '微孔', '一個焊墊', '電磁分析'],
  ] as const)('renders library, PCB and simulation data in %s', (lang, input, via, error, analysis) => {
    const t = (key: string) => localText(lang, key);
    expect(t('library.pinType.power_in')).toBe(input);
    expect(localText(lang, 'simulation.sweep', 'V1:$1 {0}')).toContain('V1:$1 {0}');
    expect(viaKindLabel('micro', lang)).toBe(via);
    expect(localizedResultAdapter('emc-radiation-openems', t)?.name).toBe(analysis);
    const message = localized('ui.librarySaveError', (locale) => [libraryError(locale, 'footprint has no pads')]);
    expect(message[lang]).toContain(error);
    expect(libraryError(lang, 'U4:$1 {0}')).toBe('U4:$1 {0}');
    expect(libraryError(lang, 'constructor')).toBe('constructor');
    expect(localized('ui.opened', 'R1:$1 {0}')[lang]).toContain('R1:$1 {0}');
  });
});
