import { layoutBoundsAt } from './layoutBounds';
import type { RouteMode } from './netRouting';
import { normalizeRotation } from './pinGeometry';
import { physicalComponentId } from './symbolUnits';
import type { SchematicGroupMove, SchematicNetLine, SchematicPoint } from './types';
import type { SheetSymbol } from './useSchematicSheet';

export type RoutePoint = { x: number; y: number };
export type WireEditIntent =
  | { kind: 'move_segment'; segment_index: number; coordinate: number }
  | { kind: 'remove_segment'; segment_index: number };
export type ToolMode = 'select' | 'move' | 'wire' | 'delete' | 'label' | 'hierlabel' | 'noconnect' | 'rect' | 'text';

/// A box dragged out on the sheet, in sheet units.
export type RectDraft = { x1: number; y1: number; x2: number; y2: number };

export type NetRoute = {
  line: SchematicNetLine;
  route: {
    points: RoutePoint[];
    mode: RouteMode;
    mid: number;
  };
};

export function buildSchematicMovePayload(args: {
  movingIds: string[];
  includeGroupExtras: boolean;
  componentPositions: Record<string, SchematicPoint>;
  componentRotations: Record<string, number>;
  selectedWireKeys: string[];
  selectableWires: () => { key: string; points: SchematicPoint[] }[];
  selectedLabelOrigins: Record<string, SchematicPoint>;
}): { origins: Record<string, SchematicPoint>; group: SchematicGroupMove | undefined } {
  const positionOf = (id: string) =>
    args.componentPositions[id] ?? args.componentPositions[physicalComponentId(id)];
  const rotationOf = (id: string) =>
    args.componentRotations[id] ?? args.componentRotations[physicalComponentId(id)] ?? 0;

  const origins: Record<string, SchematicPoint> = {};
  for (const id of args.movingIds) {
    const origin = positionOf(id);
    if (origin) {
      origins[id] = origin;
    }
  }
  const wires: Record<string, SchematicPoint> = {};
  const looseWires: Record<string, SchematicPoint> = {};
  const selectedWires = args.includeGroupExtras && args.selectedWireKeys.length
    ? args.selectableWires().filter((wire) => args.selectedWireKeys.includes(wire.key))
    : [];
  for (const { key, points } of selectedWires) {
    if (key.startsWith('wire:')) wires[key.slice(5)] = points[0];
    else looseWires[key.slice(6)] = points[0];
  }
  const labelOrigins = args.includeGroupExtras ? args.selectedLabelOrigins : {};
  const hasGroupExtras = selectedWires.length > 0 || Object.keys(labelOrigins).length > 0;
  const group = hasGroupExtras ? {
    loose_wire_origins: looseWires,
    components: Object.fromEntries(
      Object.entries(origins).map(([id, origin]) => [
        physicalComponentId(id),
        { ...origin, rotation: rotationOf(id) },
      ]),
    ),
    wire_origins: wires,
    labels: labelOrigins,
  } : undefined;
  return { origins, group };
}

export function pointInSelectionBounds(args: {
  point: SchematicPoint;
  selectedComponentIds: string[];
  views: Array<{ component: { id: string }; instanceKey: string; layout: SheetSymbol }>;
  componentPositions: Record<string, SchematicPoint>;
  componentRotations: Record<string, number>;
  margin?: number;
}): boolean {
  if (args.selectedComponentIds.length === 0) {
    return false;
  }
  let minX = Number.POSITIVE_INFINITY;
  let minY = Number.POSITIVE_INFINITY;
  let maxX = Number.NEGATIVE_INFINITY;
  let maxY = Number.NEGATIVE_INFINITY;
  for (const id of args.selectedComponentIds) {
    const view = args.views.find((item) => item.instanceKey === id || item.component.id === physicalComponentId(id));
    const pos = args.componentPositions[id] ?? args.componentPositions[physicalComponentId(id)];
    if (!view || !pos) {
      continue;
    }
    const rotation = args.componentRotations[id] ?? args.componentRotations[physicalComponentId(id)] ?? 0;
    const bounds = layoutBoundsAt(pos, view.layout, normalizeRotation(rotation));
    minX = Math.min(minX, bounds.left);
    minY = Math.min(minY, bounds.top);
    maxX = Math.max(maxX, bounds.right);
    maxY = Math.max(maxY, bounds.bottom);
  }
  if (!Number.isFinite(minX)) {
    return false;
  }
  const margin = args.margin ?? 12;
  return args.point.x >= minX - margin
    && args.point.x <= maxX + margin
    && args.point.y >= minY - margin
    && args.point.y <= maxY + margin;
}
