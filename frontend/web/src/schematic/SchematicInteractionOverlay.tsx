import type { SchematicRenderRoute } from './schematicRenderTypes';
import type { useCanvasInteraction } from './useCanvasInteraction';
import type { useSheetSelection } from './useSheetSelection';
import type { SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<SchematicWorkspaceProps, 'selectedNetLineKey'> & {
  netRoutes: SchematicRenderRoute[];
  toolMode: ReturnType<typeof useCanvasInteraction>['toolMode'];
  onPinMouseClick: ReturnType<typeof useCanvasInteraction>['onPinMouseClick'];
  sheetSelection: Pick<ReturnType<typeof useSheetSelection>, 'isSelected'>;
  pinHitTargetsActive: boolean;
  pinAnchors: Parameters<typeof useCanvasInteraction>[0]['pinAnchors'];
  instanceKeyOfPin: (pin: string) => string;
  wireNameAtCursor: { key: string; name: string; x: number; y: number } | null;
};

export function SchematicInteractionOverlay(props: Props) {
  const {
    netRoutes, toolMode, onPinMouseClick, sheetSelection, pinHitTargetsActive, pinAnchors,
    instanceKeyOfPin, wireNameAtCursor,
  } = props;
  return <>
    {/* Pin ends take the click before anything else on the sheet. A
        label sitting on a pin, or the part's own hit area, used to
        swallow it — so a click aimed at a pin selected the label or
        the part. The visible pin marks stay inside each symbol; these
        are invisible targets at the live pin positions.
    */}
    {pinHitTargetsActive ? (
      <g className={`schematic-pin-hit-layer schematic-pin-hit-layer-${toolMode}`}>
        {pinAnchors.map((anchor) => (
          <circle
            key={anchor.pin}
            cx={anchor.x}
            cy={anchor.y}
            r={7}
            className="pin-node-hit"
            data-pin-hit={anchor.pin}
            onMouseDown={(event) => event.stopPropagation()}
            onClick={(event) => onPinMouseClick(anchor.pin, instanceKeyOfPin(anchor.pin), event)}
          />
        ))}
      </g>
    ) : null}
    {/* The name of the wire under the pointer, drawn at the pointer.
        Last in the sheet so it is never buried under a symbol the
        wire passes behind, and never hit-tested — this is a readout,
        not an object. The name that can be grabbed and moved is the
        one on the wire itself, which the selection reveals in place.
    */}
    {(() => {
      const hovered = wireNameAtCursor;
      if (!hovered) return null;
      // Already readable in place for these, and a copy at the
      // cursor would only say it twice.
      if (hovered.key === props.selectedNetLineKey) return null;
      if (sheetSelection.isSelected(`net-label:${hovered.key}`)) return null;
      // A wire deleted under the pointer never fires its leave.
      if (!netRoutes.some(({ line }) => line.key === hovered.key)) return null;
      return (
        <text
          x={hovered.x + 12}
          y={hovered.y - 12}
          className="schematic-wire-name-cursor"
          pointerEvents="none"
        >
          {hovered.name}
        </text>
      );
    })()}
  </>;
}

export function SchematicJunctions({ netJunctions }: { netJunctions: SchematicWorkspaceProps['sheetJunctions'] }) {
  return <>
    {/* Junction dots, drawn last so they sit on top of pin markers they land on. */}
    {netJunctions.map((junction) => (
      <circle
        key={junction.key}
        cx={junction.x}
        cy={junction.y}
        r={3.5}
        className="net-junction"
      >
        <title>{junction.net}</title>
      </circle>
    ))}
  </>;
}
