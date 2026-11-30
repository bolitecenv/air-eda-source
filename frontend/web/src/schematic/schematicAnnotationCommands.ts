import type { RectStyle, TextStyle } from './ToolSettingsPanel';
import type { useSheetAnnotations } from './useSheetAnnotations';
import type { useSheetViewPreferences } from './useSheetViewPreferences';

type Annotations = Pick<ReturnType<typeof useSheetAnnotations>,
  'addAnnotation' | 'applyRectStyleToSelection' | 'applyTextStyleToSelection'>;
type Styles = Pick<ReturnType<typeof useSheetViewPreferences>, 'setRectStyle' | 'setTextStyle'>;

/** Coordinates annotation edits with the defaults for the next drawing gesture. */
export function createSchematicAnnotationCommands(
  { addAnnotation, applyRectStyleToSelection, applyTextStyleToSelection }: Annotations,
  { setRectStyle, setTextStyle }: Styles,
) {
  function keepDrawnRun(points: Array<{ x: number; y: number }>): boolean {
    const length = points.reduce(
      (total, point, index) => index === 0 ? 0 : total + Math.hypot(point.x - points[index - 1].x, point.y - points[index - 1].y),
      0,
    );
    if (length < 1) {
      return false;
    }
    addAnnotation({
      kind: 'wire',
      points: points.map((point) => ({ x: point.x, y: point.y })),
      stroke: 'solid',
      stroke_width: 1.4,
    });
    return true;
  }

  /// The style controls act on the selected object when there is one, and set
  /// the default for the next one otherwise. Both write the same fields, so the
  /// panel does not have to know which of the two it is doing.
  function applyRectStyle(style: RectStyle) {
    setRectStyle(style);
    applyRectStyleToSelection(style);
  }

  function applyTextStyle(style: TextStyle) {
    setTextStyle(style);
    applyTextStyleToSelection(style);
  }

  return { keepDrawnRun, applyRectStyle, applyTextStyle };
}
