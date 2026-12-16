import type { SchematicPoint } from './types';
import type { ModuleInstancePlacementDto } from './types';
import type { HierarchyNetLabel, HierarchyPinLabel, HierarchySheet } from './useSchematicSheet';

// A split port view already carries its bit or range in the display name.
export function portCaption(port: { id: string; name: string; width: number }): string {
  const suffix = port.id.match(/\[\d+(?::\d+)?\]$/)?.[0];
  return suffix && port.name.endsWith(suffix) ? port.name : `${port.name}[${port.width}]`;
}

const GRID = 20;
/// How close to the top or bottom of a block one of its ports may be dragged.
/// Mirrors `sheet/hierarchy.rs`: a port rides the block's edge like a KiCad
/// sheet pin, so it moves along that edge and never off it.
const PORT_EDGE_MARGIN = 20;

/// Key a moved block port is filed under in `layout.labels`. The value is an
/// offset from the block's own origin, not a sheet position, so a port stays
/// where it was put when the block is dragged somewhere else.
export function instancePortPlacementKey(instanceId: string, portId: string): string {
  return `instance-port:${instanceId}:${portId}`;
}

/// Which edge a port dropped at `offsetX` belongs to, and how far down that
/// edge it sits. The one place this rule lives on the client; the backend
/// applies the same one when it resolves the sheet.
export function resolveInstancePortPlacement(
  offset: SchematicPoint,
  width: number,
  height: number,
): { side: 'left' | 'right' | 'top' | 'bottom'; offsetX: number; offsetY: number } {
  // Horizontal edges exclude corners so existing left/right offsets remain unambiguous.
  const nearX = Math.min(Math.abs(offset.x), Math.abs(width - offset.x));
  const top = offset.y <= height / 2;
  if (nearX > Math.abs(offset.y - (top ? 0 : height)) && offset.x > 0 && offset.x < width) {
    return {
      side: top ? 'top' : 'bottom',
      offsetX: Math.max(PORT_EDGE_MARGIN, Math.min(width - PORT_EDGE_MARGIN, snap(offset.x))),
      offsetY: top ? 0 : height,
    };
  }
  const left = offset.x <= width / 2;
  return {
    side: left ? 'left' : 'right',
    offsetX: left ? 0 : width,
    offsetY: Math.max(PORT_EDGE_MARGIN, Math.min(height - PORT_EDGE_MARGIN, snap(offset.y))),
  };
}

/// Prefix a free-standing net label is filed under in `layout.labels`. Kept
/// distinct from legacy pin-bound `label:<net>:<pin>` migration input and the
/// `module-port:<id>` entries, which share that map. Mirrors `sheet/hierarchy.rs`.
const NET_LABEL_PREFIX = 'netlabel:';

/// Key for a free-standing label. The index is what lets one sheet carry
/// several labels of the same net — they are joined by the name they share, so
/// the key needs something else to tell them apart.
export function netLabelKey(index: number, net: string): string {
  return `${NET_LABEL_PREFIX}${index}:${net}`;
}

/// The net a free-standing label names, or null if the key is not one. Only the
/// first segment after the prefix is the index; everything after it is the
/// name, which may itself contain a colon.
export function netLabelName(key: string): string | null {
  if (!key.startsWith(NET_LABEL_PREFIX)) {
    return null;
  }
  const rest = key.slice(NET_LABEL_PREFIX.length);
  const separator = rest.indexOf(':');
  if (separator <= 0) {
    return null;
  }
  const index = rest.slice(0, separator);
  const name = rest.slice(separator + 1);
  if (!/^\d+$/.test(index) || name === '') {
    return null;
  }
  return name;
}

/// The next free index for a label naming `net`, so a second label of the same
/// name does not overwrite the first one's placement.
export function nextNetLabelKey(placements: Record<string, SchematicPoint>, net: string): string {
  let index = 0;
  while (placements[netLabelKey(index, net)]) {
    index += 1;
  }
  return netLabelKey(index, net);
}

export type HierarchyCanvasModel = {
  instances: HierarchySheet['instances'];
  terminals: HierarchySheet['terminals'];
  labels: HierarchyPinLabel[];
  netLabels: HierarchyNetLabel[];
  boxes: HierarchySheet['boxes'];
};

function snap(value: number): number {
  return Math.round(value / GRID) * GRID;
}

/// The server owns a hierarchy label's pin, default placement and text anchor.
/// While a label drag is in flight, reflect only its saved-coordinate delta so
/// the text stays beneath the pointer until the next resolved sheet arrives.
export function applyLivePinLabelPlacements(
  model: HierarchySheet,
  placements: Record<string, SchematicPoint>,
): HierarchySheet {
  const existing = model.pin_labels ?? [];
  const pinLabels = existing.map((label) => {
    const local = placements[label.key];
    if (!local || (local.x === label.x && local.y === label.y)) {
      return label;
    }
    return {
      ...label,
      x: local.x,
      y: local.y,
    };
  });
  if (!pinLabels.some((label, index) => label !== existing[index])) {
    return model;
  }
  return { ...model, pin_labels: pinLabels };
}

/// The backend owns the hierarchy layout; the editor only re-positions an
/// instance while it is being dragged, before the write-back reaches the server
/// and the sheet re-resolves. Mirrors how the backend placed the instance, so
/// the box, its ports and any wire touching them follow the cursor until then.
export function applyLiveInstancePositions(
  model: HierarchySheet,
  live: Record<string, ModuleInstancePlacementDto>,
): HierarchySheet {
  const instances = model.instances.map((instance) => {
    const local = live[instance.id];
    if (!local) {
      return instance;
    }
    const x = snap(local.x);
    const y = snap(local.y);
    const ports = instance.ports.map((port) => ({
      ...port,
      x: x + (port.x - instance.x),
      y: y + (port.y - instance.y),
    }));
    return { ...instance, x, y, ports };
  });

  const boxes = instances.map((instance) => ({
    left: instance.x,
    top: instance.y,
    right: instance.x + instance.width,
    bottom: instance.y + instance.height,
  }));

  return { ...model, instances, boxes };
}

/// A port dragged along its block's edge, for the same reason as the two
/// passes around it: the backend owns the resolved sheet, so without this the
/// port would not move until the write-back had round-tripped.
export function applyLiveInstancePortPlacements(
  model: HierarchySheet,
  placements: Record<string, SchematicPoint>,
): HierarchySheet {
  const instances = model.instances.map((instance) => {
    let touched = false;
    const ports = instance.ports.map((port) => {
      const local = placements[instancePortPlacementKey(instance.id, port.id)];
      if (!local) {
        return port;
      }
      const { side, offsetX, offsetY } = resolveInstancePortPlacement(local, instance.width, instance.height);
      const x = instance.x + offsetX;
      const y = instance.y + offsetY;
      if (x === port.x && y === port.y && side === port.side) {
        return port;
      }
      touched = true;
      return { ...port, x, y, side };
    });
    return touched ? { ...instance, ports } : instance;
  });
  if (!instances.some((instance, index) => instance !== model.instances[index])) {
    return model;
  }

  return { ...model, instances };
}

/// The same for the module's own port terminals, which the backend places from
/// `layout.labels` and so only moves once a drag has been written back and the
/// sheet re-fetched — a second of the terminal sitting still under the cursor
/// and then jumping to where it was let go. Reading the local placement here
/// makes the drag continuous, the way a symbol's is, and takes the wires
/// attached to the terminal along with it.
export function applyLiveTerminalPlacements(
  model: HierarchySheet,
  placements: Record<string, SchematicPoint>,
): HierarchySheet {
  const terminals = model.terminals.map((terminal) => {
    const local = placements[terminal.key];
    if (!local || (local.x === terminal.x && local.y === terminal.y)) {
      return terminal;
    }
    return { ...terminal, x: local.x, y: local.y };
  });
  if (!terminals.some((terminal, index) => terminal !== model.terminals[index])) {
    return model;
  }

  return { ...model, terminals };
}

/// The same again for free-standing net labels, and for the same reason: the
/// backend places them from `layout.labels`, so without this a dragged label
/// would sit still under the cursor until the write-back had round-tripped.
///
/// This one also has to add labels the backend has not seen yet. A label is
/// placed straight into the layout with no changeset behind it — there is no
/// net to create until something is wired to it — so between the drop and the
/// next sheet resolve the only record of it is the local placement.
export function applyLiveNetLabelPlacements(
  model: HierarchySheet,
  placements: Record<string, SchematicPoint>,
): HierarchySheet {
  const known = new Map((model.net_labels ?? []).map((label) => [label.key, label]));

  const netLabels: HierarchyNetLabel[] = Object.keys(placements)
    .sort()
    .flatMap((key) => {
      const net = netLabelName(key);
      if (net === null) {
        return [];
      }
      const point = placements[key];
      const existing = known.get(key);
      if (existing && existing.x === point.x && existing.y === point.y) {
        return [existing];
      }
      return [{ key, net, x: point.x, y: point.y, connected: existing?.connected ?? false }];
    });

  const existingLabels = model.net_labels ?? [];
  const unchanged = netLabels.length === existingLabels.length
    && netLabels.every((label, index) =>
      label.key === existingLabels[index]?.key
      && label.x === existingLabels[index]?.x
      && label.y === existingLabels[index]?.y,
    );
  if (unchanged) {
    return model;
  }

  return { ...model, net_labels: netLabels };
}
