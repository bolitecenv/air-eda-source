import { toPath } from './schematicHelpers';
import type { useCanvasInteraction } from './useCanvasInteraction';
import type { useHeldConnection } from './useHeldConnection';
import type { HierarchyCanvasModel } from './hierarchyCanvas';

type Interaction = ReturnType<typeof useCanvasInteraction>;

type Props = {
  toolMode: Interaction['toolMode'];
  wireStartPoint: Interaction['wireStartPoint'];
  wireCursor: Interaction['wireCursor'];
  wirePreviewPoints: Interaction['wirePreviewPoints'];
  wireSnapPin: Interaction['wireSnapPin'];
  selectionBox: Interaction['selectionBox'];
  heldConnection: Pick<ReturnType<typeof useHeldConnection>, 'heldPort' | 'heldNetLabel' | 'heldPinLabel'>;
  hierarchyCanvas: Pick<HierarchyCanvasModel, 'labels'>;
  pinAnchors: Parameters<typeof useCanvasInteraction>[0]['pinAnchors'];
};

export function SchematicGesturePreview(props: Props) {
  const {
    toolMode, wireStartPoint, wireCursor, wirePreviewPoints, wireSnapPin, selectionBox,
    heldConnection, hierarchyCanvas, pinAnchors,
  } = props;
  return <>
    {toolMode === 'wire' && wireStartPoint && wireCursor && !heldConnection.heldPort && !heldConnection.heldNetLabel && wirePreviewPoints.length >= 2
      ? <path d={toPath(wirePreviewPoints)} className="wire-preview" />
      : null}

    {toolMode === 'wire' && (heldConnection.heldPort || heldConnection.heldNetLabel) && wirePreviewPoints.length >= 2
      ? <path d={toPath(wirePreviewPoints)} className="wire-preview" />
      : null}

    {toolMode === 'wire' && heldConnection.heldPinLabel ? (() => {
      const held = heldConnection.heldPinLabel;
      const label = hierarchyCanvas.labels.find((candidate) => candidate.key === held.key);
      if (!label) return null;
      const target = wireCursor ?? { x: label.pin_x, y: label.pin_y };
      // This is only a one-frame pointer tether. The actual intent
      // is submitted to the server, which supplies the orthogonal
      // preview and stored route for ordinary wire runs.
      return <path d={toPath([{ x: label.x, y: label.y }, target])} className="wire-preview" />;
    })() : null}

    {toolMode === 'wire' && wireSnapPin ? (() => {
      const snapped = pinAnchors.find((anchor) => anchor.pin === wireSnapPin);
      if (!snapped) {
        return null;
      }
      return <circle cx={snapped.x} cy={snapped.y} r="6" className="wire-snap-indicator" />;
    })() : null}

    {selectionBox ? (
      <rect
        x={Math.min(selectionBox.x1, selectionBox.x2)}
        y={Math.min(selectionBox.y1, selectionBox.y2)}
        width={Math.abs(selectionBox.x2 - selectionBox.x1)}
        height={Math.abs(selectionBox.y2 - selectionBox.y1)}
        className="schematic-marquee-box"
      />
    ) : null}

  </>;
}

/** Custom grid-snapped crosshair rendered on top of all sheet layers. */
export function SchematicSnapCursor({
  toolMode,
  snapCursorPoint,
}: {
  toolMode: Interaction['toolMode'];
  snapCursorPoint: Interaction['snapCursorPoint'];
}) {
  if (!snapCursorPoint) {
    return null;
  }
  return (
    <g className={`schematic-snap-cursor schematic-snap-cursor-${toolMode}`} pointerEvents="none">
      <line x1={snapCursorPoint.x - 7} y1={snapCursorPoint.y} x2={snapCursorPoint.x + 7} y2={snapCursorPoint.y} />
      <line x1={snapCursorPoint.x} y1={snapCursorPoint.y - 7} x2={snapCursorPoint.x} y2={snapCursorPoint.y + 7} />
      <circle cx={snapCursorPoint.x} cy={snapCursorPoint.y} r="1.8" />
    </g>
  );
}
