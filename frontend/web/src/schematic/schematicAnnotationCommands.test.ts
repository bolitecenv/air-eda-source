import { expect, it, vi } from 'vitest';
import { createSchematicAnnotationCommands } from './schematicAnnotationCommands';

it('keeps a detached wire as independent annotation geometry and discards click-sized runs', () => {
  const addAnnotation = vi.fn();
  const commands = createSchematicAnnotationCommands({
    addAnnotation, applyRectStyleToSelection: vi.fn(), applyTextStyleToSelection: vi.fn(),
  }, { setRectStyle: vi.fn(), setTextStyle: vi.fn() });
  expect(commands.keepDrawnRun([])).toBe(false);
  expect(commands.keepDrawnRun([{ x: 0, y: 0 }, { x: 0.5, y: 0 }])).toBe(false);
  expect(addAnnotation).not.toHaveBeenCalled();
  const points = [{ x: 10, y: 20 }, { x: 30, y: 20 }];
  expect(commands.keepDrawnRun(points)).toBe(true);
  points[1].x = 90;
  expect(addAnnotation).toHaveBeenCalledWith({ kind: 'wire',
    points: [{ x: 10, y: 20 }, { x: 30, y: 20 }], stroke: 'solid', stroke_width: 1.4 });
});

it('updates the selected annotation and the defaults for subsequent drawings together', () => {
  const annotations = { addAnnotation: vi.fn(), applyRectStyleToSelection: vi.fn(), applyTextStyleToSelection: vi.fn() };
  const styles = { setRectStyle: vi.fn(), setTextStyle: vi.fn() };
  const commands = createSchematicAnnotationCommands(annotations, styles);
  const rect = { stroke: 'dashed' as const, strokeWidth: 3 };
  const text = { fontSize: 20 };
  commands.applyRectStyle(rect);
  commands.applyTextStyle(text);
  expect(styles.setRectStyle).toHaveBeenCalledWith(rect);
  expect(annotations.applyRectStyleToSelection).toHaveBeenCalledWith(rect);
  expect(styles.setTextStyle).toHaveBeenCalledWith(text);
  expect(annotations.applyTextStyleToSelection).toHaveBeenCalledWith(text);
});
