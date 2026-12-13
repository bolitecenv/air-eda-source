import { useCallback, useEffect, useState } from 'react';

/// How the schematic sheet is tinted: paper background, grid lines, and wires.
export type SheetColors = {
  background: string;
  grid: string;
  wire: string;
};

export const SHEET_COLOR_PRESETS: Array<{ name: string; label: string; japaneseLabel: string; colors: SheetColors }> = [
  { name: 'light', label: 'Light', japaneseLabel: 'ライト', colors: { background: '#f8fbff', grid: '#dbe4f4', wire: '#3d6cb1' } },
  { name: 'paper', label: 'Paper', japaneseLabel: '紙', colors: { background: '#fbf8f1', grid: '#e7dcc7', wire: '#8a5a2b' } },
  { name: 'mono', label: 'Mono', japaneseLabel: 'モノクロ', colors: { background: '#ffffff', grid: '#e6e6e6', wire: '#3f3f46' } },
  { name: 'mint', label: 'Mint', japaneseLabel: 'ミント', colors: { background: '#f4fbf8', grid: '#cfe8dd', wire: '#1f7a5c' } },
];

export const DEFAULT_SHEET_COLORS: SheetColors = SHEET_COLOR_PRESETS[0].colors;

export const SHEET_COLORS_STORAGE_KEY = 'air-eda.schematic-colors';
export const LEGACY_VIEW_PREFERENCES_KEY = 'air-eda:schematic-view';
export const SHEET_COLORS_EVENT = 'air-eda:schematic-colors-changed';

function nonEmptyColor(value: unknown, fallback: string): string {
  return typeof value === 'string' && value.trim().length > 0 ? value : fallback;
}

export function normalizeSheetColors(value: unknown): SheetColors {
  if (!value || typeof value !== 'object') {
    return { ...DEFAULT_SHEET_COLORS };
  }
  const candidate = value as Record<string, unknown>;
  return {
    background: nonEmptyColor(candidate.background, DEFAULT_SHEET_COLORS.background),
    grid: nonEmptyColor(candidate.grid, DEFAULT_SHEET_COLORS.grid),
    wire: nonEmptyColor(candidate.wire, DEFAULT_SHEET_COLORS.wire),
  };
}

export function readStoredSheetColors(): SheetColors {
  try {
    const raw = localStorage.getItem(SHEET_COLORS_STORAGE_KEY);
    if (raw) {
      return normalizeSheetColors(JSON.parse(raw));
    }
    const legacyRaw = localStorage.getItem(LEGACY_VIEW_PREFERENCES_KEY);
    if (legacyRaw) {
      const legacyParsed = JSON.parse(legacyRaw) as { colors?: unknown } | null;
      if (legacyParsed?.colors) {
        return normalizeSheetColors(legacyParsed.colors);
      }
    }
  } catch {
    // Ignore storage or JSON parse errors and fall back to defaults.
  }
  return { ...DEFAULT_SHEET_COLORS };
}

export function writeStoredSheetColors(next: SheetColors): SheetColors {
  const normalized = normalizeSheetColors(next);
  try {
    localStorage.setItem(SHEET_COLORS_STORAGE_KEY, JSON.stringify(normalized));
  } catch {
    // Ignore storage errors; keep active session colors.
  }
  if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function') {
    window.dispatchEvent(new CustomEvent<SheetColors>(SHEET_COLORS_EVENT, { detail: normalized }));
  }
  return normalized;
}

export function useSheetColors() {
  const [colors, setColorsState] = useState<SheetColors>(readStoredSheetColors);

  useEffect(() => {
    const onCustom = (event: Event) => {
      setColorsState(normalizeSheetColors((event as CustomEvent<SheetColors>).detail));
    };
    const onStorage = (event: StorageEvent) => {
      if (
        event.key === SHEET_COLORS_STORAGE_KEY
        || event.key === LEGACY_VIEW_PREFERENCES_KEY
        || event.key === null
      ) {
        setColorsState(readStoredSheetColors());
      }
    };
    window.addEventListener(SHEET_COLORS_EVENT, onCustom);
    window.addEventListener('storage', onStorage);
    return () => {
      window.removeEventListener(SHEET_COLORS_EVENT, onCustom);
      window.removeEventListener('storage', onStorage);
    };
  }, []);

  const setColors = useCallback((next: SheetColors) => {
    setColorsState(writeStoredSheetColors(next));
  }, []);

  return [colors, setColors] as const;
}
