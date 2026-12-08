import { useRef, useState, type MouseEvent } from 'react';
import { snapToGrid } from '../common/canvas';
import type { RouteMode } from './netRouting';
import type { NetRoute, ToolMode, WireEditIntent } from './schematicInteractionHelpers';
import type { SchematicPoint } from './types';

type Params = {
  readOnly?: boolean;
  toolMode: ToolMode;
  gridStepPx: number;
  netRoutes: NetRoute[];
  toCanvasPoint: (clientX: number, clientY: number) => SchematicPoint | null;
  selectNetLine: (netKey: string, event: MouseEvent<SVGElement>) => void;
  onBeginRouteEdit: () => void;
  onCommitWireEdit?: (key: string, intent: WireEditIntent) => void;
};

/** Manages dragging schematic wire bend handles and authored orthogonal segments. */
export function useWireSegmentDrag(params: Params) {
  const [routeDragState, setRouteDragState] = useState<{ key: string; mode: RouteMode; offset: number } | null>(null);
  const routeDragIntentRef = useRef<{ key: string; intent: WireEditIntent } | null>(null);
  const [authoredSegmentDragState, setAuthoredSegmentDragState] = useState<{
    key: string;
    segmentIndex: number;
    horizontal: boolean;
    offset: number;
  } | null>(null);
  const authoredSegmentDragRef = useRef<typeof authoredSegmentDragState>(null);
  const authoredSegmentDragIntentRef = useRef<{ key: string; intent: WireEditIntent } | null>(null);
  const onCommitWireEditRef = useRef(params.onCommitWireEdit);
  onCommitWireEditRef.current = params.onCommitWireEdit;

  /// The press lands on a bend handle and the release lands wherever the cursor
  /// ended up, so the browser reports the click on their common ancestor — the
  /// canvas — whose handler would drop the selection the press had just made.
  const routeDragJustEndedRef = useRef(false);

  function consumeRouteDragGesture(): boolean {
    const ended = routeDragJustEndedRef.current;
    routeDragJustEndedRef.current = false;
    return ended;
  }

  function discardAuthoredSegmentDrag() {
    authoredSegmentDragRef.current = null;
    authoredSegmentDragIntentRef.current = null;
    setAuthoredSegmentDragState(null);
  }

  function cancelAll() {
    setRouteDragState(null);
    routeDragIntentRef.current = null;
    discardAuthoredSegmentDrag();
  }

  function finishAuthoredSegmentDrag() {
    const drag = authoredSegmentDragRef.current;
    const pending = authoredSegmentDragIntentRef.current;
    if (drag && pending) {
      routeDragJustEndedRef.current = true;
      onCommitWireEditRef.current?.(pending.key, pending.intent);
    }
    authoredSegmentDragRef.current = null;
    authoredSegmentDragIntentRef.current = null;
    setAuthoredSegmentDragState(null);
  }

  function finishRouteDrag() {
    const pending = routeDragIntentRef.current;
    if (pending) {
      routeDragJustEndedRef.current = true;
      onCommitWireEditRef.current?.(pending.key, pending.intent);
    }
    routeDragIntentRef.current = null;
    setRouteDragState(null);
  }

  function finishAll() {
    finishRouteDrag();
    finishAuthoredSegmentDrag();
  }

  function handlePointerMove(hoveredPoint: SchematicPoint | null): boolean {
    if (routeDragState) {
      if (hoveredPoint) {
        const rawMid = routeDragState.mode === 'hvh'
          ? hoveredPoint.x - routeDragState.offset
          : hoveredPoint.y - routeDragState.offset;
        const mid = snapToGrid(rawMid, params.gridStepPx);
        routeDragIntentRef.current = {
          key: routeDragState.key,
          intent: { kind: 'move_segment', segment_index: 1, coordinate: mid },
        };
      }
      return true;
    }

    const authoredDrag = authoredSegmentDragRef.current;
    if (authoredDrag) {
      if (hoveredPoint) {
        const rawCoordinate = authoredDrag.horizontal
          ? hoveredPoint.y - authoredDrag.offset
          : hoveredPoint.x - authoredDrag.offset;
        const coordinate = snapToGrid(rawCoordinate, params.gridStepPx);
        authoredSegmentDragIntentRef.current = {
          key: authoredDrag.key,
          intent: { kind: 'move_segment', segment_index: authoredDrag.segmentIndex, coordinate },
        };
      }
      return true;
    }

    return false;
  }

  function onRouteHandleMouseDown(lineKey: string, mode: RouteMode, mid: number, event: MouseEvent<SVGElement>) {
    if (event.button !== 0) {
      return;
    }
    if (
      params.readOnly
      || (params.toolMode !== 'wire' && params.toolMode !== 'move' && params.toolMode !== 'select')
    ) {
      return;
    }

    const route = params.netRoutes.find(({ line }) => line.key === lineKey);
    if (!route?.line.authored || route.route.points.length !== 3) {
      return;
    }

    const point = params.toCanvasPoint(event.clientX, event.clientY);
    if (!point) {
      return;
    }

    event.preventDefault();
    event.stopPropagation();
    params.selectNetLine(lineKey, event);
    params.onBeginRouteEdit();
    setRouteDragState({
      key: lineKey,
      mode,
      offset: mode === 'hvh' ? point.x - mid : point.y - mid,
    });
    routeDragIntentRef.current = null;
  }

  function onAuthoredSegmentHandleMouseDown(lineKey: string, segmentIndex: number, event: MouseEvent<SVGElement>) {
    if (event.button !== 0) {
      return;
    }
    if (
      params.readOnly
      || (params.toolMode !== 'wire' && params.toolMode !== 'move' && params.toolMode !== 'select')
    ) {
      return;
    }

    const route = params.netRoutes.find(({ line }) => line.key === lineKey)?.route;
    const start = route?.points[segmentIndex];
    const end = route?.points[segmentIndex + 1];
    if (!route || !start || !end || segmentIndex <= 0 || segmentIndex >= route.points.length - 2) {
      return;
    }
    const horizontal = Math.abs(start.y - end.y) <= 1e-9;
    const vertical = Math.abs(start.x - end.x) <= 1e-9;
    if (!horizontal && !vertical) {
      return;
    }
    const point = params.toCanvasPoint(event.clientX, event.clientY);
    if (!point) {
      return;
    }

    event.preventDefault();
    params.selectNetLine(lineKey, event);
    params.onBeginRouteEdit();
    const drag = {
      key: lineKey,
      segmentIndex,
      horizontal,
      offset: horizontal ? point.y - start.y : point.x - start.x,
    };
    authoredSegmentDragRef.current = drag;
    authoredSegmentDragIntentRef.current = null;
    setAuthoredSegmentDragState(drag);
  }

  return {
    routeDragState,
    authoredSegmentDragState,
    isActive: routeDragState !== null || authoredSegmentDragState !== null,
    consumeRouteDragGesture,
    cancelAll,
    finishAll,
    handlePointerMove,
    onRouteHandleMouseDown,
    onAuthoredSegmentHandleMouseDown,
  };
}
