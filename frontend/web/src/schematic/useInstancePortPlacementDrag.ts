import { useState, type MouseEvent } from 'react';
import type { SchematicPoint } from './types';
import type { ToolMode } from './schematicInteractionHelpers';
import { instancePortPlacementKey, resolveInstancePortPlacement } from './hierarchyCanvas';

type InstanceBox = {
  id: string;
  x: number;
  y: number;
  width: number;
  height: number;
  ports: InstancePort[];
};

type InstancePort = {
  id: string;
  x: number;
  y: number;
};

type PortDrag = {
  instanceId: string;
  portId: string;
  grabX: number;
  grabY: number;
  labels: string[];
};

/**
 * Dragging a child-instance port is distinct from dragging its block: it saves
 * the resolved offset on the block edge, so the port stays put when the backend
 * next rebuilds the hierarchy sheet.
 */
export function useInstancePortPlacementDrag({
  canEditLayout,
  labelsSelectable,
  toolMode,
  rawCanvasPoint,
  instances,
  labels,
  wires,
  onBeginLayoutChange,
  onSelectPort,
  stagePlacement,
}: {
  canEditLayout: boolean;
  labelsSelectable: boolean;
  toolMode: ToolMode;
  rawCanvasPoint: (event: MouseEvent<SVGElement>) => SchematicPoint | null;
  instances: InstanceBox[];
  labels: Array<SchematicPoint & { key: string }>;
  wires: Array<{ points: Array<[number, number]> }>;
  onBeginLayoutChange: () => void;
  onSelectPort: (key: string) => void;
  stagePlacement: (key: string, point: SchematicPoint) => void;
}) {
  const [drag, setDrag] = useState<PortDrag | null>(null);

  function touchesWire({ x, y }: SchematicPoint) {
    return wires.some(({ points }) =>
      points.some(([a, b], i) => {
        if (!i) return false;
        const [c, d] = points[i - 1];
        return (x - a) * (d - b) === (y - b) * (c - a) && (x - a) * (x - c) <= 0 && (y - b) * (y - d) <= 0;
      }),
    );
  }

  function beginInstancePortDrag(
    instance: InstanceBox,
    port: InstancePort,
    event: MouseEvent<SVGGElement>,
  ) {
    if (event.button !== 0) return;
    if (!canEditLayout || !labelsSelectable || (toolMode !== 'select' && toolMode !== 'move')) return;
    const point = rawCanvasPoint(event);
    if (!point) return;
    // The block below has its own drag; without this the box would come too.
    event.preventDefault();
    event.stopPropagation();
    // A free-standing label can follow its port as a single gesture. A wired
    // port must stay anchored unless its polyline is edited at the same time.
    if (touchesWire(port)) return;
    onBeginLayoutChange();
    onSelectPort(instancePortPlacementKey(instance.id, port.id));
    setDrag({
      instanceId: instance.id,
      portId: port.id,
      labels: labels.filter((l) => l.x === port.x && l.y === port.y).map((l) => l.key),
      grabX: point.x - port.x,
      grabY: point.y - port.y,
    });
  }

  function moveDraggedInstancePort(event: MouseEvent<SVGSVGElement>) {
    if (!drag) return;
    const point = rawCanvasPoint(event);
    if (!point) return;
    const instance = instances.find((candidate) => candidate.id === drag.instanceId);
    if (!instance) return;
    const offset = {
      x: point.x - drag.grabX - instance.x,
      y: point.y - drag.grabY - instance.y,
    };
    const { offsetX, offsetY } = resolveInstancePortPlacement(offset, instance.width, instance.height);
    const key = instancePortPlacementKey(drag.instanceId, drag.portId);
    // Store the offset the edge rule resolved to, not the raw cursor: what is
    // written is exactly what will be drawn on the next sheet refresh.
    const x = instance.x + offsetX,
      y = instance.y + offsetY;
    if (
      instance.ports.some((p) => p.id !== drag.portId && p.x === x && p.y === y) ||
      labels.some((l) => !drag.labels.includes(l.key) && l.x === x && l.y === y) ||
      touchesWire({ x, y })
    )
      return;
    stagePlacement(key, { x: offsetX, y: offsetY });
    for (const label of drag.labels) stagePlacement(label, { x, y });
  }

  function finishDraggedInstancePort() {
    if (drag) setDrag(null);
  }

  return { beginInstancePortDrag, moveDraggedInstancePort, finishDraggedInstancePort };
}
