import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  DEFAULT_SHEET_COLORS,
  LEGACY_VIEW_PREFERENCES_KEY,
  SHEET_COLORS_EVENT,
  SHEET_COLORS_STORAGE_KEY,
  SHEET_COLOR_PRESETS,
  normalizeSheetColors,
  readStoredSheetColors,
  writeStoredSheetColors,
  type SheetColors,
} from './sheetColors';

function installMemoryStorage(initial: Record<string, string> = {}) {
  const entries = new Map<string, string>(Object.entries(initial));
  vi.stubGlobal('localStorage', {
    getItem: (key: string) => entries.get(key) ?? null,
    setItem: (key: string, value: string) => {
      entries.set(key, value);
    },
    removeItem: (key: string) => {
      entries.delete(key);
    },
  });
  return entries;
}

describe('sheetColors', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('normalizes invalid or partial values onto defaults', () => {
    expect(normalizeSheetColors(null)).toEqual(DEFAULT_SHEET_COLORS);
    expect(normalizeSheetColors({ background: '  ', grid: '#123456', wire: 42 })).toEqual({
      ...DEFAULT_SHEET_COLORS,
      grid: '#123456',
    });
  });

  it('falls back to defaults when storage is empty or malformed', () => {
    installMemoryStorage();
    expect(readStoredSheetColors()).toEqual(DEFAULT_SHEET_COLORS);

    installMemoryStorage({ [SHEET_COLORS_STORAGE_KEY]: '{not-json' });
    expect(readStoredSheetColors()).toEqual(DEFAULT_SHEET_COLORS);
  });

  it('migrates legacy colors from air-eda:schematic-view when new key is absent', () => {
    const mint = SHEET_COLOR_PRESETS.find((preset) => preset.name === 'mint')!.colors;
    installMemoryStorage({
      [LEGACY_VIEW_PREFERENCES_KEY]: JSON.stringify({ gridUnit: 'mil', colors: mint }),
    });
    expect(readStoredSheetColors()).toEqual(mint);
  });

  it('prefers explicit air-eda.schematic-colors over legacy key', () => {
    const mint = SHEET_COLOR_PRESETS.find((preset) => preset.name === 'mint')!.colors;
    const mono = SHEET_COLOR_PRESETS.find((preset) => preset.name === 'mono')!.colors;
    installMemoryStorage({
      [LEGACY_VIEW_PREFERENCES_KEY]: JSON.stringify({ colors: mint }),
      [SHEET_COLORS_STORAGE_KEY]: JSON.stringify(mono),
    });
    expect(readStoredSheetColors()).toEqual(mono);
  });

  it('persists normalized colors and dispatches a live sync event', () => {
    const entries = installMemoryStorage();
    const target = new EventTarget();
    let received: SheetColors | null = null;
    target.addEventListener(SHEET_COLORS_EVENT, (event) => {
      received = (event as CustomEvent<SheetColors>).detail;
    });
    vi.stubGlobal('window', target);

    const paper = SHEET_COLOR_PRESETS.find((preset) => preset.name === 'paper')!.colors;
    const written = writeStoredSheetColors(paper);

    expect(written).toEqual(paper);
    expect(JSON.parse(entries.get(SHEET_COLORS_STORAGE_KEY)!)).toEqual(paper);
    expect(received).toEqual(paper);
  });
});
