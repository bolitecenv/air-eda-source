import { layoutBoundsAt } from './layoutBounds';
import type { RouteMode } from './netRouting';
import { normalizeRotation } from './pinGeometry';
import { physicalComponentId } from './symbolUnits';
import type { ModuleInstancePlacementDto, SchematicGroupMove, SchematicNetLine, SchematicPoint } from './types';
import type { SheetJunction, SheetPinAnchor, SheetSymbol, SheetWire } from './useSchematicSheet';

export const MODULE_INSTANCE_SELECTION_PREFIX = 'module-instance:';

export function moduleInstanceIdFromSelectionKey(id: string): string | null {
  return id.startsWith(MODULE_INSTANCE_SELECTION_PREFIX)
    ? id.slice(MODULE_INSTANCE_SELECTION_PREFIX.length)
    : null;
}

export type ModuleInstanceBounds = {
  id: string;
  x: number;
  y: number;
  width: number;
  height: number;
};

export type RoutePoint = { x: number; y: number };
export type WireEditIntent =
  | { kind: 'move_segment'; segment_index: number; coordinate: number }
  | { kind: 'remove_segment'; segment_index: number };
export type ToolMode = 'select' | 'move' | 'wire' | 'delete' | 'label' | 'hierlabel' | 'noconnect' | 'rect' | 'text' | 'module';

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
  moduleInstances?: ModuleInstanceBounds[];
  instancePositions?: Record<string, ModuleInstancePlacementDto>;
  selectedWireKeys: string[];
  selectableWires: () => { key: string; points: SchematicPoint[] }[];
  selectedLabelOrigins: Record<string, SchematicPoint>;
}): { origins: Record<string, SchematicPoint>; group: SchematicGroupMove | undefined } {
  const positionOf = (id: string) =>
    args.componentPositions[id] ?? args.componentPositions[physicalComponentId(id)];
  const rotationOf = (id: string) =>
    args.componentRotations[id] ?? args.componentRotations[physicalComponentId(id)] ?? 0;
  const instancePlacementOf = (instanceId: string): ModuleInstancePlacementDto | undefined => {
    const rendered = args.moduleInstances?.find((item) => item.id === instanceId);
    if (rendered) {
      return { x: rendered.x, y: rendered.y, width: rendered.width, height: rendered.height };
    }
    return args.instancePositions?.[instanceId];
  };

  const origins: Record<string, SchematicPoint> = {};
  const movingComponents: Record<string, { x: number; y: number; rotation?: number }> = {};
  const movingInstances: Record<string, ModuleInstancePlacementDto> = {};
  for (const id of args.movingIds) {
    const instanceId = moduleInstanceIdFromSelectionKey(id);
    if (instanceId !== null) {
      const placement = instancePlacementOf(instanceId);
      if (placement) {
        origins[id] = { x: placement.x, y: placement.y };
        movingInstances[instanceId] = { ...placement };
      }
      continue;
    }
    const origin = positionOf(id);
    if (origin) {
      origins[id] = origin;
      movingComponents[physicalComponentId(id)] = { ...origin, rotation: rotationOf(id) };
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
  const group: SchematicGroupMove | undefined = hasGroupExtras ? {
    loose_wire_origins: looseWires,
    components: movingComponents,
    ...(Object.keys(movingInstances).length > 0 ? { instances: movingInstances } : {}),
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
  moduleInstances?: ModuleInstanceBounds[];
  instancePositions?: Record<string, ModuleInstancePlacementDto>;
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
    const instanceId = moduleInstanceIdFromSelectionKey(id);
    if (instanceId !== null) {
      const rendered = args.moduleInstances?.find((item) => item.id === instanceId);
      const inst = rendered ?? args.instancePositions?.[instanceId];
      if (!inst) {
        continue;
      }
      minX = Math.min(minX, inst.x);
      minY = Math.min(minY, inst.y);
      maxX = Math.max(maxX, inst.x + (inst.width ?? 180));
      maxY = Math.max(maxY, inst.y + (inst.height ?? 80));
      continue;
    }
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

const JUNCTION_EPS = 1e-2;

function pointOnWirePolyline(x: number, y: number, points: Array<[number, number]>): boolean {
  for (let i = 0; i + 1 < points.length; i += 1) {
    const [ax, ay] = points[i];
    const [bx, by] = points[i + 1];
    const dx = bx - ax;
    const dy = by - ay;
    const lenSq = dx * dx + dy * dy;
    if (lenSq <= JUNCTION_EPS * JUNCTION_EPS) {
      if (Math.hypot(x - ax, y - ay) <= JUNCTION_EPS) return true;
      continue;
    }
    const t = Math.max(0, Math.min(1, ((x - ax) * dx + (y - ay) * dy) / lenSq));
    const px = ax + t * dx;
    const py = ay + t * dy;
    if (Math.hypot(x - px, y - py) <= JUNCTION_EPS) {
      return true;
    }
  }
  return false;
}

/// Adjust server-derived junction markers during an in-flight drag or M-move so
/// junctions never stay stranded at pre-drag coordinates:
/// - If every wire (and any pin) meeting at a junction moves by the same delta,
///   translate the junction dot right along with them.
/// - If a junction is split (some touching wires/pins move while others stay),
///   hide the stale marker until the server resolves the updated sheet on commit.
/// - Untouched junctions elsewhere on the sheet stay unchanged.
export function liveSheetJunctions(args: {
  junctions: SheetJunction[];
  sheetWires: SheetWire[];
  groupPreview: SchematicGroupMove | null;
  sheetPinAnchors: SheetPinAnchor[];
  componentPositions: Record<string, SchematicPoint>;
}): SheetJunction[] {
  const { junctions, sheetWires, groupPreview, sheetPinAnchors, componentPositions } = args;
  if (junctions.length === 0) return junctions;

  const movedWireDeltas = new Map<string, { dx: number; dy: number }>();
  if (groupPreview) {
    for (const wire of sheetWires) {
      if (wire.points.length < 2) continue;
      const origin = groupPreview.wire_origins[wire.key];
      if (!origin) continue;
      const dx = origin.x - wire.points[0][0];
      const dy = origin.y - wire.points[0][1];
      if (Math.abs(dx) > JUNCTION_EPS || Math.abs(dy) > JUNCTION_EPS) {
        movedWireDeltas.set(wire.key, { dx, dy });
      }
    }
  }

  const movedPinDeltas: Array<{ x: number; y: number; dx: number; dy: number }> = [];
  for (const anchor of sheetPinAnchors) {
    const live = componentPositions[anchor.view_id ?? anchor.component_id]
      ?? componentPositions[anchor.component_id];
    if (!live) continue;
    const dx = live.x - anchor.placement_x;
    const dy = live.y - anchor.placement_y;
    if (Math.abs(dx) > JUNCTION_EPS || Math.abs(dy) > JUNCTION_EPS) {
      movedPinDeltas.push({ x: anchor.x, y: anchor.y, dx, dy });
    }
  }

  if (movedWireDeltas.size === 0 && movedPinDeltas.length === 0) {
    return junctions;
  }

  const out: SheetJunction[] = [];
  for (const junction of junctions) {
    const deltas: Array<{ dx: number; dy: number }> = [];
    for (const wire of sheetWires) {
      if (wire.net !== junction.net || wire.points.length < 2) continue;
      if (pointOnWirePolyline(junction.x, junction.y, wire.points)) {
        deltas.push(movedWireDeltas.get(wire.key) ?? { dx: 0, dy: 0 });
      }
    }
    for (const pin of movedPinDeltas) {
      if (Math.hypot(pin.x - junction.x, pin.y - junction.y) <= JUNCTION_EPS) {
        deltas.push({ dx: pin.dx, dy: pin.dy });
      }
    }
    if (deltas.length === 0) {
      out.push(junction);
      continue;
    }
    const first = deltas[0];
    const allMatch = deltas.every(
      (d) => Math.abs(d.dx - first.dx) <= JUNCTION_EPS && Math.abs(d.dy - first.dy) <= JUNCTION_EPS,
    );
    if (!allMatch) {
      // Junction is temporarily pulled apart during the in-flight drag; hide it
      // until commit instead of leaving a stray dot behind.
      continue;
    }
    if (Math.abs(first.dx) <= JUNCTION_EPS && Math.abs(first.dy) <= JUNCTION_EPS) {
      out.push(junction);
    } else {
      out.push({
        ...junction,
        x: junction.x + first.dx,
        y: junction.y + first.dy,
      });
    }
  }
  return out;
}
