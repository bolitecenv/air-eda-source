import {usePublicReview} from '../project/PublicReview';
import type { MouseEvent } from 'react';
import { MovableRouteLabel } from './SheetNetLabels';
import type { SchematicNetLine, SchematicPoint } from './types';
import type { useCanvasInteraction } from './useCanvasInteraction';
import type { createSchematicConnectionInteractions } from './schematicConnectionInteractions';
import type { SchematicRenderRoute } from './schematicRenderTypes';
import type { useSheetSelection } from './useSheetSelection';
import type { SchematicSelectionFilter, SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<SchematicWorkspaceProps, 'selectedNetLineKey' | 'canEditCircuit' | 'onDeleteNetLine'> & {
  selectedWireKeys: string[];
  netRoutes: SchematicRenderRoute[];
  labelPositions: Record<string, SchematicPoint>;
  toolMode: ReturnType<typeof useCanvasInteraction>['toolMode'];
  selectionFilter: Pick<SchematicSelectionFilter, 'wires' | 'labels'>;
  sheetSelection: Pick<ReturnType<typeof useSheetSelection>, 'isSelected'>;
  onRouteHandleMouseDown: ReturnType<typeof useCanvasInteraction>['onRouteHandleMouseDown'];
  trackWireNameAtCursor: (line: SchematicNetLine, event: MouseEvent<SVGGElement>) => void;
  clearWireNameAtCursor: (key: string) => void;
  handleWireClick: ReturnType<typeof createSchematicConnectionInteractions>['handleWireClick'];
  addAuthoredWireDetour: ReturnType<typeof createSchematicConnectionInteractions>['addAuthoredWireDetour'];
  beginLabelDrag: ReturnType<typeof createSchematicConnectionInteractions>['beginLabelDrag'];
  selectWireFromRouteLabel: ReturnType<typeof createSchematicConnectionInteractions>['selectWireFromRouteLabel'];
};

export function SchematicWires(props: Props) {
  const review=usePublicReview();
  const {
    netRoutes, labelPositions, toolMode, selectionFilter, sheetSelection, onRouteHandleMouseDown,
    trackWireNameAtCursor, clearWireNameAtCursor, handleWireClick, addAuthoredWireDetour, beginLabelDrag,
    selectWireFromRouteLabel,
  } = props;
  return <>
    {netRoutes.map(({ line, route }) => {
      const selectedWire = review ? !!review.net && review.net === line.name : props.selectedNetLineKey === line.key || props.selectedWireKeys.includes(`wire:${line.key}`);
      const handleA = route.points[1];
      const handleB = route.points[2];
      // The common L-shaped authored line has three points. Its
      // first bend drag turns it into a four-point shape that
      // preserves both pin endpoints.  Once a route has more
      // corners, every selected *interior run* gets a handle:
      // dragging that run moves its pair of vertices together
      // and keeps the whole authored polyline orthogonal.
      const editableAuthoredBend = selectionFilter.wires && line.authored
        && props.canEditCircuit
        && route.points.length === 3;
      return (
        <g
          key={line.key}
          data-route-key={line.key} data-net={review?line.name:undefined}
          // The class reveals this wire's name in place while it
          // is the selection; under the pointer it is drawn at
          // the cursor instead, which is what these track.
          className={`schematic-route ${selectedWire ? 'schematic-route-selected' : ''}`}
          aria-label={`Wire ${line.name || line.key}`}
          onMouseMove={(event) => trackWireNameAtCursor(line, event)}
          onMouseLeave={() => clearWireNameAtCursor(line.key)}
        >
          <path
            d={route.d}
            className="schematic-wire-hit"
            onClick={(event) => review?review.selectNet(line.name || null):handleWireClick(line, event)}
            onDoubleClick={(event) => addAuthoredWireDetour(line, event)}
            pointerEvents={selectionFilter.wires ? 'stroke' : 'none'}
          />
          <path
            d={route.d}
            className={`schematic-net-line ${selectedWire ? 'schematic-net-line-selected' : ''}`}
            strokeLinejoin="round"
            strokeLinecap="round"
            pointerEvents="none"
          />
          {editableAuthoredBend ? <line
            x1={handleA?.x}
            y1={handleA?.y}
            x2={handleB?.x}
            y2={handleB?.y}
            className={`wire-handle ${route.mode === 'hvh' ? 'wire-handle-vertical' : 'wire-handle-horizontal'}`}
            onMouseDown={(event) => onRouteHandleMouseDown(line.key, route.mode, route.mid, event)}
            // Stopping the press is not enough: the click that
            // follows is its own event, and it reaches the canvas,
            // whose handler clears the selection the press just
            // made. Taking the click here is what makes selecting
            // the middle of a wire stick.
            onClick={(event) => review?review.selectNet(line.name || null):handleWireClick(line, event)}
          /> : null}
          <MovableRouteLabel
            line={line}
            position={labelPositions[`net-label:${line.key}`] ?? { x: route.labelX, y: route.labelY }}
            pin={line.fromPin || undefined}
            selected={sheetSelection.isSelected(`net-label:${line.key}`)}
            labelsSelectable={selectionFilter.labels}
            deleteMode={toolMode === 'delete'}
            onBeginLabelDrag={beginLabelDrag}
            onDeleteWire={props.onDeleteNetLine}
            onSelectWire={selectWireFromRouteLabel}
          />
        </g>
      );
    })}

  </>;
}
