/// How the sheet is presented: how fine the grid is, how the drawing is tinted,
/// and how the next rectangle or note will be drawn.
///
/// All of it is kept in browser storage, and none of it is part of the design.
/// That line is the reason this is separate from everything else the sheet
/// holds: the page size, the annotations, the placements are the drawing and
/// belong to the project on the backend, so the editor can never show a stale
/// local copy of them. A grid step is not the drawing — it is how this operator
/// likes to look at it, and it should survive a reload without a round trip.
///
/// The tool styles sit here for the same reason. `rectStyle` is not a property
/// of any rectangle; it is what the *next* one will be drawn like. Applying it
/// to a rectangle already selected is a separate act, and lives with the
/// annotations.

import { useEffect, useMemo, useState } from 'react';
import { normalizeSheetColors, SHEET_COLORS_STORAGE_KEY, useSheetColors } from '../common/sheetColors';
import { DEFAULT_RECT_STYLE, DEFAULT_TEXT_STYLE, type RectStyle, type TextStyle } from './ToolSettingsPanel';

const VIEW_PREFERENCES_KEY = 'air-eda:schematic-view';

/// The sheet's own grid, in sheet units. Everything on a schematic is placed on
/// it, so it is also what a click snaps to.
export const DEFAULT_SCHEMATIC_GRID_SIZE = 20;
/// What one sheet grid step is worth in mils — the schematic convention of
/// 0.1 inch, which is what makes the pitch of a symbol's pins a round number.
const BASE_GRID_MIL = 100;
const MM_PER_MIL = 0.0254;
/// Offered as buttons, so the common steps are one press rather than typed.
const GRID_PRESET_MIL = [1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500] as const;

type StoredPreferences = {
  gridUnit?: 'mm' | 'mil';
  gridStepMil?: number;
  rectStyle?: RectStyle;
  textStyle?: TextStyle;
};

export function useSheetViewPreferences() {
  const [gridUnit, setGridUnit] = useState<'mm' | 'mil'>('mil');
  const [gridStepMil, setGridStepMil] = useState<number>(BASE_GRID_MIL);
  const [sheetColors, setSheetColors] = useSheetColors();
  const [rectStyle, setRectStyle] = useState<RectStyle>(DEFAULT_RECT_STYLE);
  const [textStyle, setTextStyle] = useState<TextStyle>(DEFAULT_TEXT_STYLE);
  const [hydrated, setHydrated] = useState(false);

  useEffect(() => {
    try {
      const cached = localStorage.getItem(VIEW_PREFERENCES_KEY);
      if (cached) {
        const parsed = JSON.parse(cached) as StoredPreferences;
        // Read field by field, and merged onto the defaults: stored preferences
        // outlive the shape they were written in, and a missing or nonsensical
        // one must fall back rather than land as `undefined` in the drawing.
        if (parsed.gridUnit === 'mm' || parsed.gridUnit === 'mil') setGridUnit(parsed.gridUnit);
        if (typeof parsed.gridStepMil === 'number' && parsed.gridStepMil > 0) {
          setGridStepMil(parsed.gridStepMil);
        }
        const legacyColors = (parsed as { colors?: unknown }).colors;
        if (legacyColors && !localStorage.getItem(SHEET_COLORS_STORAGE_KEY)) {
          // Persist legacy colors to the shared store before this effect rewrites VIEW_PREFERENCES_KEY without `colors`.
          localStorage.setItem(SHEET_COLORS_STORAGE_KEY, JSON.stringify(normalizeSheetColors(legacyColors)));
        }
        if (parsed.rectStyle) setRectStyle({ ...DEFAULT_RECT_STYLE, ...parsed.rectStyle });
        if (parsed.textStyle) setTextStyle({ ...DEFAULT_TEXT_STYLE, ...parsed.textStyle });
      }
    } catch {
      localStorage.removeItem(VIEW_PREFERENCES_KEY);
    }
    setHydrated(true);
  }, []);

  useEffect(() => {
    if (!hydrated) {
      // Before hydration the state is still the defaults; writing it would
      // overwrite the stored preferences with them.
      return;
    }
    localStorage.setItem(
      VIEW_PREFERENCES_KEY,
      JSON.stringify({ gridUnit, gridStepMil, rectStyle, textStyle } satisfies StoredPreferences),
    );
  }, [hydrated, gridUnit, gridStepMil, rectStyle, textStyle]);

  /// The grid in sheet units, which is what the canvas draws and snaps to.
  /// Never below 2: a grid finer than a couple of pixels is a grey wash, and
  /// snapping to it is snapping to nothing.
  const gridStepPx = useMemo(
    () => Math.max(2, (gridStepMil / BASE_GRID_MIL) * DEFAULT_SCHEMATIC_GRID_SIZE),
    [gridStepMil],
  );

  const gridStepMm = useMemo(() => gridStepMil * MM_PER_MIL, [gridStepMil]);

  /// The preset the current step corresponds to, or null when it was typed.
  const selectedGridPresetMil = useMemo(
    () => GRID_PRESET_MIL.find((value) => Math.abs(gridStepMil - value) < 0.0001) ?? null,
    [gridStepMil],
  );

  /// Set the step from what was typed, in whichever unit is showing. Nonsense
  /// is ignored rather than clamped to a default — a half-typed number must not
  /// throw the grid to 1 mil on its way to 100.
  function setGridStepFromInput(rawValue: string) {
    const parsed = Number(rawValue);
    if (!Number.isFinite(parsed) || parsed <= 0) {
      return;
    }

    const nextMil = gridUnit === 'mil' ? parsed : parsed / MM_PER_MIL;
    setGridStepMil(Math.min(5000, Math.max(1, nextMil)));
  }

  return {
    gridUnit,
    setGridUnit,
    gridStepMil,
    setGridStepMil,
    gridStepPx,
    gridStepMm,
    gridPresetsMil: GRID_PRESET_MIL,
    selectedGridPresetMil,
    setGridStepFromInput,
    sheetColors,
    setSheetColors,
    rectStyle,
    setRectStyle,
    textStyle,
    setTextStyle,
  };
}
