import type { MouseEvent } from 'react';
import { instancePortPlacementKey, type HierarchyCanvasModel } from './hierarchyCanvas';
import { modulePortMarkerPath, truncateLabel } from './schematicHelpers';
import type { SchematicPoint } from './types';
import type { ToolMode } from './schematicInteractionHelpers';
import type { useInstancePortPlacementDrag } from './useInstancePortPlacementDrag';
import type { useSheetSelection } from './useSheetSelection';
import type { SchematicSelectionFilter, SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<SchematicWorkspaceProps,
  | 'selectedComponentIds' | 'onSelectComponents' | 'onSelectComponent'
  | 'activeModule' | 'onSelectModule' | 'canEditLayout' | 'onBeginComponentDrag'
> & {
  instances: HierarchyCanvasModel['instances'];
  toolMode: ToolMode;
  selectionFilter: Pick<SchematicSelectionFilter, 'instances' | 'labels'>;
  canvasPoint: (event: MouseEvent<SVGElement>) => SchematicPoint | null;
  setInstanceDrag: (drag: { id: string; offsetX: number; offsetY: number }) => void;
  sheetSelection: Pick<ReturnType<typeof useSheetSelection>, 'isSelected' | 'select'>;
  beginInstancePortConnection: (
    instance: { id: string },
    port: { id: string; name: string; x: number; y: number },
    event: MouseEvent<SVGGElement>,
  ) => void;
  beginInstancePortDrag: ReturnType<typeof useInstancePortPlacementDrag>['beginInstancePortDrag'];
};

export function SchematicModuleInstances(props: Props) {
  const {
    instances, toolMode, selectionFilter, canvasPoint, setInstanceDrag,
    sheetSelection, beginInstancePortConnection, beginInstancePortDrag,
  } = props;
  return <>
    {instances.map((instance) => (
      <g
        key={instance.id}
        className={`module-instance-symbol ${props.selectedComponentIds.includes(`module-instance:${instance.id}`) ? 'comp-box-selected' : ''}`}
        pointerEvents={selectionFilter.instances ? 'auto' : 'none'}
        onClick={(event) => {
          event.stopPropagation();
          props.onSelectComponents([`module-instance:${instance.id}`]);
          props.onSelectComponent(`module-instance:${instance.id}`);
        }}
        onDoubleClick={(event) => {
          event.stopPropagation();
          const moduleId = props.activeModule?.instances.find((inst) => inst.id === instance.id)?.module_id;
          if (moduleId) {
            props.onSelectModule(moduleId);
          }
        }}
        onMouseDown={(event) => {
          if (event.button !== 0) return;
          if (!props.canEditLayout || (toolMode !== 'select' && toolMode !== 'move')) return;
          const point = canvasPoint(event);
          if (!point) return;
          event.preventDefault();
          event.stopPropagation();
          props.onBeginComponentDrag();
          props.onSelectComponents([`module-instance:${instance.id}`]);
          props.onSelectComponent(`module-instance:${instance.id}`);
          setInstanceDrag({ id: instance.id, offsetX: point.x - instance.x, offsetY: point.y - instance.y });
        }}
      >
        <rect x={instance.x} y={instance.y} width={instance.width} height={instance.height} rx="4" />
        <text x={instance.x + 10} y={instance.y + 18} className="module-instance-ref">
          {truncateLabel(instance.refdes, 12)}
        </text>
        <text x={instance.x + instance.width - 10} y={instance.y + 18} textAnchor="end" className="module-instance-name">
          {truncateLabel(instance.name, 18)}
        </text>
        {instance.ports.map((port) => {
          const placementKey = instancePortPlacementKey(instance.id, port.id);
          // A port slid up to the top of the block would write its
          // name over the refdes and module name on the header row,
          // so up there it hangs its name below the marker instead.
          const nameY = port.y - instance.y < 30 ? port.y + 16 : port.y - 8;
          return (
            <g
              key={port.id}
              className={`module-instance-port module-instance-port-${port.side} ${sheetSelection.isSelected(placementKey) ? 'module-instance-port-selected' : ''}`}
              pointerEvents={selectionFilter.labels ? 'auto' : 'none'}
              onMouseDown={(event) => {
                if (toolMode === 'wire') {
                  beginInstancePortConnection(instance, port, event);
                  return;
                }
                beginInstancePortDrag(instance, port, event);
              }}
              onClick={(event) => {
                event.stopPropagation();
                if (toolMode === 'wire') {
                  return;
                }
                sheetSelection.select(placementKey);
              }}
            >
              {/* Grab area: the marker and its name are both small,
                  and the block underneath answers a press by moving.
                  Kept to a short strip at the edge so the middle of
                  the block still picks up the block itself. */}
              <rect
                x={port.side === 'left' ? port.x - 8 : port.x - 48}
                y={nameY < port.y ? port.y - 15 : port.y - 5}
                width={56}
                height={20}
                className="schematic-label-hit-target"
              />
              <path d={modulePortMarkerPath(port.x, port.y, port.side, port.direction)} className="module-port-direction" />
              {/* Same connection dot the terminal inside the module
                  draws, so the point a wire meets is the same mark on
                  both sides of the hierarchy. */}
              <circle
                cx={port.x}
                cy={port.y}
                r={3.2}
                className={`module-port-anchor ${port.connected ? '' : 'module-port-anchor-open'}`}
              />
              <text
                x={port.side === 'left' ? port.x + 14 : port.x - 14}
                y={nameY}
                textAnchor={port.side === 'left' ? 'start' : 'end'}
              >
                {truncateLabel(`${port.name}[${port.width}]`, 14)}
              </text>
              <title>{port.direction} · {port.signal_type} · {port.width} bit</title>
            </g>
          );
        })}
      </g>
    ))}


  </>;
}
