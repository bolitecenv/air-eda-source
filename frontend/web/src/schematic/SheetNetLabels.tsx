import type { MouseEvent } from 'react';
import type { SchematicNetLine, SchematicPoint } from './types';
import type { SheetLabel } from './useSchematicSheet';
import { pathFromPoints } from './netRouting';
import { movableLabelHitBox } from './schematicHelpers';

export type LabelDragTarget = {
  key: string;
  x: number;
  y: number;
  name?: string;
  pin?: string;
  connected?: boolean;
};

type LabelDragHandler = (
  label: LabelDragTarget,
  event: MouseEvent<SVGTextElement | SVGGElement>,
) => void;

/**
 * A wire's readable name. It is not a separately selectable object: clicking
 * it selects the wire, while dragging it changes only its saved name position.
 *
 * It is painted only while the wire is under the pointer or selected (see
 * `.schematic-wire-name`): a name over every run turns a busy sheet into text.
 * The group keeps its hit box either way, so the name can still be grabbed
 * where it stands and a press on it still starts a run from the wire's pin.
 */
export function MovableRouteLabel({
  line,
  position,
  pin,
  selected,
  labelsSelectable,
  deleteMode,
  onBeginLabelDrag,
  onDeleteWire,
  onSelectWire,
}: {
  line: SchematicNetLine;
  position: SchematicPoint;
  pin?: string;
  selected: boolean;
  labelsSelectable: boolean;
  deleteMode: boolean;
  onBeginLabelDrag: LabelDragHandler;
  onDeleteWire: (key: string) => void;
  onSelectWire: (key: string) => void;
}) {
  if (!line.name) return null;
  const key = `net-label:${line.key}`;
  const hit = movableLabelHitBox(position.x, position.y, line.name);
  return (
    <g
      className={`schematic-route-label-group schematic-wire-name ${selected ? 'schematic-route-label-group-selected' : ''}`}
      pointerEvents={labelsSelectable ? 'auto' : 'none'}
      // The name sits on the wire it names, so in wire mode its press starts at
      // the wire's own pin rather than falling through to empty sheet.
      onMouseDown={(event) => onBeginLabelDrag({ key, ...position, pin, name: line.name, connected: true }, event)}
      onClick={(event) => {
        event.stopPropagation();
        if (deleteMode) {
          onDeleteWire(line.key);
          return;
        }
        onSelectWire(line.key);
      }}
    >
      <rect x={hit.x} y={hit.y} width={hit.width} height={hit.height} className="schematic-label-hit-target" />
      <text x={position.x} y={position.y} className={`net-label ${selected ? 'net-label-selected' : ''}`}>
        {line.name}
      </text>
    </g>
  );
}

/** The pin-to-text polyline for a backend-resolved pin label. */
export function sheetLabelPath(label: SheetLabel, _position: SchematicPoint): string {
  const routed = label.points?.map(([x, y]) => ({ x, y }));
  if (routed && routed.length >= 2) {
    return pathFromPoints(routed);
  }
  // A malformed DTO has no safe client-side substitute. Keep the pin-to-text
  // stroke absent until the server returns its canonical label geometry.
  return '';
}

/**
 * One backend-resolved pin label. During a drag `position` is local; otherwise
 * it is the backend-resolved endpoint, so the screen and design check agree.
 */
export function SheetNetLabel({
  label,
  position,
  selected,
  labelsSelectable,
  onBeginLabelDrag,
  onSelectLabel,
}: {
  label: SheetLabel;
  position: SchematicPoint;
  selected: boolean;
  labelsSelectable: boolean;
  onBeginLabelDrag: LabelDragHandler;
  onSelectLabel: (key: string) => void;
}) {
  // Vertical stubs read better with the name turned to run along them; a
  // horizontal one sits at its end, anchored away from the symbol.
  const vertical = Math.abs(label.dy) > Math.abs(label.dx);
  const textAnchor: 'start' | 'end' = (vertical ? label.dy : label.dx) < 0 ? 'end' : 'start';
  const rotation = vertical ? (label.dy < 0 ? -90 : 90) : 0;
  const hit = movableLabelHitBox(position.x, position.y, label.net);
  return (
    <g key={label.key} className="schematic-label-stub" aria-label={`Label ${label.net} ${label.pin}`}>
      <path
        d={sheetLabelPath(label, position)}
        fill="none"
        className={`schematic-net-line ${selected ? 'schematic-net-line-selected' : ''}`}
        strokeLinecap="round"
        strokeLinejoin="round"
        pointerEvents="none"
      />
      <g
        className={`schematic-route-label-group ${selected ? 'schematic-route-label-group-selected' : ''}`}
        pointerEvents={labelsSelectable ? 'auto' : 'none'}
        // A wire run can be started from a label, because the label names this
        // pin and is what the operator sees and targets.
        onMouseDown={(event) => onBeginLabelDrag({ key: label.key, ...position, pin: label.pin, name: label.net, connected: true }, event)}
        onClick={(event) => {
          event.stopPropagation();
          onSelectLabel(label.key);
        }}
      >
        <rect x={hit.x} y={hit.y} width={hit.width} height={hit.height} className="schematic-label-hit-target" />
        <text
          x={position.x}
          y={position.y}
          textAnchor={textAnchor}
          dominantBaseline="middle"
          transform={rotation ? `rotate(${rotation} ${position.x} ${position.y})` : undefined}
          className={`net-label ${selected ? 'net-label-selected' : ''}`}
        >
          {label.net}
        </text>
      </g>
    </g>
  );
}
