import { useLabel } from '../common/labels';
/// One rectangle, note, or line that joins nothing, drawn on the sheet.
///
/// Rectangles are drawn as an outline with no fill, which is also what keeps a
/// box drawn around a block of parts from swallowing clicks on the parts inside
/// it: with nothing painted in the middle, only the outline is a hit target. The
/// wider transparent stroke beneath it is there so the outline can be grabbed
/// without hitting a 1.5px line exactly.

import type { MouseEvent } from 'react';
import { annotationTextBox } from './schematicHelpers';
import type { SchematicAnnotationDto, SchematicPoint } from './types';
import type { AnnotationDrag } from './useSheetAnnotations';
import type { ToolMode } from './schematicInteractionHelpers';

/// Line spacing of a note. Tied to its size so a two-line note reads as one
/// block at any size rather than as two separate notes.
export function annotationLineHeight(fontSize: number): number {
  return Math.round(fontSize * 1.25);
}

type Props = {
  id: string;
  annotation: SchematicAnnotationDto;
  selected: boolean;
  wireOrigin?: SchematicPoint;
  /// Whether a press can reach it at all: the selection filter allows
  /// annotations, and a tool that picks things up is active.
  pickable: boolean;
  canEditLayout: boolean;
  toolMode: ToolMode;
  rawCanvasPoint: (event: MouseEvent<SVGElement>) => SchematicPoint | null;
  onPick: (id: string, event: MouseEvent<SVGElement>) => void;
  onBeginDrag: (id: string, drag: AnnotationDrag, event: MouseEvent<SVGElement>) => void;
  onEditText: (id: string) => void;
};

export function SheetAnnotation(props: Props) {
  const labelText = useLabel();
  const { annotation, id, selected, pickable } = props;
  const onPick = (event: MouseEvent<SVGElement>) => props.onPick(id, event);

  // A run of wire ended in open sheet. Drawn like a wire, because that is what
  // the operator drew, but it is an annotation: nothing on it is in the netlist.
  // The open end carries a mark saying so — a line that looks exactly like a
  // connection and is not one has to admit it.
  if (annotation.kind === 'wire') {
    const points = annotation.points;
    if (points.length < 2) {
      return null;
    }
    const d = points.map((point, index) => `${index === 0 ? 'M' : 'L'} ${point.x} ${point.y}`).join(' ');
    const end = points[points.length - 1];
    return (
      <g className="schematic-annotation" aria-label={labelText('looseWireAnnotation')} data-loose-wire={id}
        transform={props.wireOrigin ? `translate(${props.wireOrigin.x - points[0].x} ${props.wireOrigin.y - points[0].y})` : undefined}>
        <path
          d={d}
          className="schematic-annotation-hit"
          fill="none"
          pointerEvents={pickable ? 'stroke' : 'none'}
          onClick={onPick}
          onMouseDown={(event) => {
            const point = props.rawCanvasPoint(event);
            if (!point) return;
            props.onBeginDrag(id, { id, mode: 'move', offsetX: point.x - points[0].x, offsetY: point.y - points[0].y }, event);
          }}
        />
        <path
          d={d}
          fill="none"
          className={`schematic-loose-wire ${selected ? 'schematic-annotation-selected' : ''}`}
          strokeWidth={annotation.stroke_width}
          strokeDasharray={
            annotation.stroke === 'dashed'
              ? `${annotation.stroke_width * 4} ${annotation.stroke_width * 3}`
              : undefined
          }
          strokeLinejoin="round"
          strokeLinecap="round"
          pointerEvents="none"
        />
        <circle cx={end.x} cy={end.y} r={3} className="schematic-loose-wire-end" pointerEvents="none" />
        <title>{labelText('unconnectedLineExcludedFromThe')}</title>
      </g>
    );
  }

  if (annotation.kind === 'rect') {
    const { x, y, width, height } = annotation;
    // Each handle pulls its own corner and pins the one across from it.
    const handles: Array<{ key: string; hx: number; hy: number; anchorX: number; anchorY: number }> = [
      { key: 'nw', hx: x, hy: y, anchorX: x + width, anchorY: y + height },
      { key: 'ne', hx: x + width, hy: y, anchorX: x, anchorY: y + height },
      { key: 'sw', hx: x, hy: y + height, anchorX: x + width, anchorY: y },
      { key: 'se', hx: x + width, hy: y + height, anchorX: x, anchorY: y },
    ];
    return (
      <g className="schematic-annotation" aria-label={labelText('rectangleAnnotation')}>
        <rect
          x={x}
          y={y}
          width={width}
          height={height}
          className="schematic-annotation-hit"
          pointerEvents={pickable ? 'stroke' : 'none'}
          onClick={onPick}
          onMouseDown={(event) => {
            const point = props.rawCanvasPoint(event);
            if (!point) return;
            props.onBeginDrag(id, { id, mode: 'move', offsetX: point.x - x, offsetY: point.y - y }, event);
          }}
        />
        <rect
          x={x}
          y={y}
          width={width}
          height={height}
          className={`schematic-annotation-rect ${selected ? 'schematic-annotation-selected' : ''}`}
          strokeWidth={annotation.stroke_width}
          // Scaled with the line, so a thick dashed box does not turn into a
          // near-solid one.
          strokeDasharray={
            annotation.stroke === 'dashed'
              ? `${annotation.stroke_width * 4} ${annotation.stroke_width * 3}`
              : undefined
          }
          pointerEvents="none"
        />
        {/* Only under a pointer tool: a handle that cannot be pulled because
            the rectangle tool is still active would just be a lie. */}
        {selected && props.canEditLayout && (props.toolMode === 'select' || props.toolMode === 'move')
          ? handles.map((handle) => (
              <rect
                key={handle.key}
                x={handle.hx - 4}
                y={handle.hy - 4}
                width={8}
                height={8}
                className="schematic-annotation-handle"
                onMouseDown={(event) =>
                  props.onBeginDrag(
                    id,
                    { id, mode: 'resize', anchorX: handle.anchorX, anchorY: handle.anchorY },
                    event,
                  )
                }
              />
            ))
          : null}
      </g>
    );
  }

  const lines = annotation.text.split('\n');
  const lineHeight = annotationLineHeight(annotation.font_size);
  const box = annotationTextBox(annotation.x, annotation.y, lines, lineHeight, annotation.font_size);
  return (
    <g
      className="schematic-annotation"
      aria-label={labelText('textAnnotation')}
      pointerEvents={pickable ? 'auto' : 'none'}
      onClick={onPick}
      onDoubleClick={(event) => {
        event.stopPropagation();
        if (!props.canEditLayout) return;
        props.onEditText(id);
      }}
      onMouseDown={(event) => {
        const point = props.rawCanvasPoint(event);
        if (!point) return;
        props.onBeginDrag(
          id,
          { id, mode: 'move', offsetX: point.x - annotation.x, offsetY: point.y - annotation.y },
          event,
        );
      }}
    >
      <rect x={box.x} y={box.y} width={box.width} height={box.height} className="schematic-label-hit-target" />
      {selected ? (
        <rect
          x={box.x}
          y={box.y}
          width={box.width}
          height={box.height}
          className="schematic-annotation-text-outline"
          pointerEvents="none"
        />
      ) : null}
      <text
        x={annotation.x}
        y={annotation.y}
        className="schematic-annotation-text"
        fontSize={annotation.font_size}
        pointerEvents="none"
      >
        {lines.map((line, index) => (
          <tspan key={index} x={annotation.x} dy={index === 0 ? 0 : lineHeight}>
            {/* An empty line still has to take its height, and a zero-length
                tspan is collapsed away. */}
            {line === '' ? ' ' : line}
          </tspan>
        ))}
      </text>
    </g>
  );
}
