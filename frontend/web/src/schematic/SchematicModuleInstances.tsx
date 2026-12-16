import type { MouseEvent } from 'react';
import { instancePortPlacementKey, portCaption, type HierarchyCanvasModel } from './hierarchyCanvas';
import { modulePortMarkerPath, truncateLabel } from './schematicHelpers';
import type { useCanvasInteraction } from './useCanvasInteraction';
import type { useInstancePortPlacementDrag } from './useInstancePortPlacementDrag';
import type { useSheetSelection } from './useSheetSelection';
import type { SchematicSelectionFilter, SchematicWorkspaceProps } from './workspaceTypes';

type Interaction = ReturnType<typeof useCanvasInteraction>;
type Props = Pick<SchematicWorkspaceProps,
  | 'selectedComponentIds' | 'onSelectComponents' | 'onSelectComponent'
  | 'onDeleteComponent' | 'onSelectNetLine'
  | 'activeModule' | 'onSelectModule'
> & {
  instances: HierarchyCanvasModel['instances'];
  toolMode: Interaction['toolMode'];
  dragState: Interaction['dragState'];
  onStartDrag: Interaction['onStartDrag'];
  selectionFilter: Pick<SchematicSelectionFilter, 'instances' | 'labels'>;
  sheetSelection: Pick<ReturnType<typeof useSheetSelection>, 'isSelected' | 'select' | 'clear'>;
  beginInstancePortConnection: (
    instance: { id: string },
    port: { id: string; name: string; x: number; y: number },
    event: MouseEvent<SVGGElement>,
  ) => void;
  beginInstancePortDrag: ReturnType<typeof useInstancePortPlacementDrag>['beginInstancePortDrag'];
};

export function SchematicModuleInstances(props: Props) {
  const {
    instances, toolMode, dragState, onStartDrag, selectionFilter,
    sheetSelection, beginInstancePortConnection, beginInstancePortDrag,
  } = props;
  return <>
    {instances.map((instance) => {
      const headerY=instance.y+(instance.ports.some(p=>p.side==='top')?36:18);
      const moduleKey = `module-instance:${instance.id}`;
      return (
      <g
        key={instance.id}
        className={`module-instance-symbol ${props.selectedComponentIds.includes(moduleKey) ? 'comp-box-selected' : ''} ${dragState?.mode === 'move' && dragState.ids.includes(moduleKey) ? 'comp-box-dragging' : ''}`}
        pointerEvents={selectionFilter.instances ? 'auto' : 'none'}
        onClick={(event) => {
          event.stopPropagation();
          if (toolMode === 'delete') {
            props.onDeleteComponent(moduleKey);
            return;
          }
          // Shift-click toggled the module instance on the press already.
          if (event.shiftKey) {
            return;
          }
          props.onSelectNetLine(null);
          sheetSelection.clear();
          props.onSelectComponents([moduleKey]);
          props.onSelectComponent(moduleKey);
        }}
        onDoubleClick={(event) => {
          event.stopPropagation();
          const moduleId = props.activeModule?.instances.find((inst) => inst.id === instance.id)?.module_id;
          if (moduleId) {
            props.onSelectModule(moduleId);
          }
        }}
        onMouseDown={(event) => onStartDrag(moduleKey, event)}
      >
        <rect x={instance.x} y={instance.y} width={instance.width} height={instance.height} rx="4" />
        <text x={instance.x + 10} y={headerY} className="module-instance-ref">
          {truncateLabel(instance.refdes, 12)}
        </text>
        <text x={instance.x + instance.width - 10} y={headerY} textAnchor="end" className="module-instance-name">
          {truncateLabel(instance.name, 18)}
        </text>
        {instance.ports.map((port) => {
          const placementKey = instancePortPlacementKey(instance.id, port.id);
          // A port slid up to the top of the block would write its
          // name over the refdes and module name on the header row,
          // so up there it hangs its name below the marker instead.
          const vertical = port.side==='top'||port.side==='bottom';
          const nameY = vertical ? port.y+(port.side==='top'?14:-12) : port.y - instance.y < 30 ? port.y + 16 : port.y - 8;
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
                x={vertical ? port.x - 28 : port.side === 'left' ? port.x - 8 : port.x - 48}
                y={nameY < port.y ? port.y - 15 : port.y - 5}
                width={56}
                height={20}
                className="schematic-label-hit-target"
              />
              <path transform={vertical?`rotate(90 ${port.x} ${port.y})`:undefined}
                d={modulePortMarkerPath(port.x, port.y, port.side==='top'?'left':port.side==='bottom'?'right':port.side, port.direction)} className="module-port-direction" />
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
                x={vertical ? port.x : port.side === 'left' ? port.x + 14 : port.x - 14}
                y={nameY}
                textAnchor={vertical?'middle':port.side === 'left' ? 'start' : 'end'}
              >
                {truncateLabel(port.width === 1 ? port.name : portCaption(port), 14)}
              </text>
              <title>{port.name} · {port.direction} · {port.signal_type} · {port.width} bit</title>
            </g>
          );
        })}
      </g>
      );
    })}
  </>;
}
