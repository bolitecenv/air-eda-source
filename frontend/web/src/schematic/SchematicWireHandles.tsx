import { useLabel } from '../common/labels';
import type { SchematicRenderRoute } from './schematicRenderTypes';
import type { useCanvasInteraction } from './useCanvasInteraction';
import type { createSchematicConnectionInteractions } from './schematicConnectionInteractions';
import type { SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<SchematicWorkspaceProps, 'selectedNetLineKey' | 'canEditCircuit'> & {
  netRoutes: SchematicRenderRoute[];
  onAuthoredSegmentHandleMouseDown: ReturnType<typeof useCanvasInteraction>['onAuthoredSegmentHandleMouseDown'];
  handleWireClick: ReturnType<typeof createSchematicConnectionInteractions>['handleWireClick'];
  removeAuthoredWireSegment: ReturnType<typeof createSchematicConnectionInteractions>['removeAuthoredWireSegment'];
};

export function SchematicWireHandles(props: Props) {
  const labelText = useLabel();
  const { netRoutes, onAuthoredSegmentHandleMouseDown, handleWireClick, removeAuthoredWireSegment } = props;
  return <>
    {/* The selected wire's run handles, above the symbols. Drawn
        inside the wire they sat under every part's hit area, so a
        run near a part could not be grabbed and the drag moved the
        part instead — pulling the wire off its pin.
    */}
    {netRoutes.map(({ line, route }) => {
      if (props.selectedNetLineKey !== line.key || !line.authored || !props.canEditCircuit) {
        return null;
      }
      const editableAuthoredSegments = Array.from(
        { length: Math.max(0, route.points.length - 3) },
        (_, offset) => offset + 1,
      );
      return (
        <g key={`${line.key}-run-handles`} className="schematic-run-handles">
          {editableAuthoredSegments.map((segmentIndex) => {
            const segmentStart = route.points[segmentIndex];
            const segmentEnd = route.points[segmentIndex + 1];
            const horizontal = Math.abs(segmentStart.y - segmentEnd.y) <= 1e-9;
            return (
              <line
                key={`${line.key}-segment-${segmentIndex}`}
                x1={segmentStart.x}
                y1={segmentStart.y}
                x2={segmentEnd.x}
                y2={segmentEnd.y}
                className={`wire-handle ${horizontal ? 'wire-handle-horizontal' : 'wire-handle-vertical'}`}
                aria-label={`Wire segment ${segmentIndex}`}
                data-wire-segment-index={segmentIndex}
                onMouseDown={(event) => {
                  // Do not let a right-button press begin a
                  // canvas marquee before its context menu gets
                  // a chance to remove this explicit run.
                  if (event.button === 2) {
                    event.stopPropagation();
                    return;
                  }
                  onAuthoredSegmentHandleMouseDown(line.key, segmentIndex, event);
                }}
                onClick={(event) => handleWireClick(line, event)}
                onContextMenu={(event) => removeAuthoredWireSegment(line, segmentIndex, event)}
              >
                <title>{labelText('dragToMoveThisRun')}</title>
              </line>
            );
          })}
        </g>
      );
    })}
  </>;
}
