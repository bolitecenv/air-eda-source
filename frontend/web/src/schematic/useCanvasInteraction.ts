import { useEffect, useRef, useState, type MouseEvent, type RefObject } from 'react';
import { svgPointAt } from '../common/canvas';
import { useKeyShortcut } from '../common/keyboard';
import { layoutBoundsAt } from './layoutBounds';
import type { RouteMode } from './netRouting';
import type { SymbolGraphic } from './symbolGraphics';
import { physicalComponentId } from './symbolUnits';
import { normalizeRotation } from './pinGeometry';
import { useWireRun } from './useWireRun';
import type { SheetSymbol } from './useSchematicSheet';
import type { SchematicGroupMove, SchematicNetLine, SchematicPoint } from './types';

type ComponentDto = {
  id: string;
  refdes: string;
  value: string;
  footprint_ref: string | null;
  symbol_ref?: string | null;
};

type ProjectDto = {
  schematic: {
    components: ComponentDto[];
    nets: Array<{
      name: string;
      pins: string[];
    }>;
  };
};

export type RoutePoint = { x: number; y: number };
export type WireEditIntent =
  | { kind: 'move_segment'; segment_index: number; coordinate: number }
  | { kind: 'remove_segment'; segment_index: number };
export type ToolMode = 'select' | 'move' | 'wire' | 'delete' | 'label' | 'hierlabel' | 'noconnect' | 'rect' | 'text';

/// A box dragged out on the sheet, in sheet units.
export type RectDraft = { x1: number; y1: number; x2: number; y2: number };

type DragState =
  | {
      mode: 'move';
      ids: string[];
      startX: number;
      startY: number;
      origins: Record<string, SchematicPoint>;
      group?: SchematicGroupMove;
      /// Started from the keyboard (`M`): follows pointer motion until clicked to place or Esc to cancel.
      keyboard?: boolean;
      /// Cursor was off-canvas when `M` was pressed; capture the anchor on the first pointer move without jumping.
      anchorPending?: boolean;
    }
  | {
      mode: 'select';
      startX: number;
      startY: number;
      currentX: number;
      currentY: number;
      /// Shift held at the press: the box adds to the parts already selected.
      additive: boolean;
    }
  | null;

type NetRoute = {
  line: SchematicNetLine;
  route: {
    points: RoutePoint[];
    mode: RouteMode;
    mid: number;
  };
};

type Params = {
  projectId: string | null | undefined;
  moduleId: string | null | undefined;
  canvasRef: RefObject<SVGSVGElement | null>;
  readOnly?: boolean;
  canEditCircuit?: boolean;
  viewport: { x: number; y: number; width: number; height: number };
  gridStepPx: number;
  project: ProjectDto | null;
  componentPositions: Record<string, SchematicPoint>;
  componentRotations: Record<string, number>;
  symbolGraphics: Record<string, SymbolGraphic>;
  /// Cell geometry per component, as the backend resolved it.
  symbolOf: (componentId: string) => SheetSymbol;
  componentViews?: Array<{component: ComponentDto; instanceKey: string; layout: SheetSymbol}>;
  selectedComponentIds: string[];
  selectableWires: () => { key: string; points: SchematicPoint[] }[];
  selectedLabelOrigins: Record<string, SchematicPoint>;
  onPreviewGroupMove: (move: SchematicGroupMove | null) => void;
  onCommitGroupMove: (move: SchematicGroupMove) => Promise<void>;
  /// The labels a marquee covers, and where to put them: a marquee selects
  /// labels alongside parts.
  labelsInBox?: (box: { x1: number; y1: number; x2: number; y2: number }) => string[];
  onSelectLabels?: (keys: string[]) => void;
  schematicNetLines: SchematicNetLine[];
  pinAnchors: Array<{ pin: string; x: number; y: number }>;
  netRoutes: NetRoute[];
  onBeginRouteEdit: () => void;
  onCommitWireEdit?: (key: string, intent: WireEditIntent) => void;
  onBeginComponentDrag: () => void;
  /// The gesture is over: the pending layout write can go out now instead of
  /// waiting out a debounce that was only throttling the drag.
  onEndComponentDrag: () => void;
  onTogglePinSelection: (pin: string) => void;
  onClearSelectedPins: () => void;
  onConnectPins: (pinA: string | null, pinB: string | null, points: RoutePoint[]) => void;
  onWirePinClick?: (pin: string) => boolean;
  /// Label tool: the operator picked a spot to name a net.
  ///
  /// `pin` is what the name will attach to — a label names the net a pin is on,
  /// so a click in open sheet takes the nearest pin within reach, and `null`
  /// means there was none. `at` is where the text should sit: the point that
  /// was clicked, or `null` when the click landed on the pin itself and the
  /// sheet's own placement should stand.
  onPlaceLabel: (pin: string | null, at: SchematicPoint | null) => void;
  /// Hierarchical label tool: the operator picked a pin to expose as a module
  /// port — a new terminal on this module's block wherever it is instantiated.
  /// Same targeting rules as `onPlaceLabel`; `at` is unused (a port's terminal
  /// sits on the sheet boundary, not wherever it was clicked) but kept for
  /// symmetry with the label tool's pin-snap plumbing.
  onPlaceHierLabel: (pin: string | null, at: SchematicPoint | null) => void;
  /// A wire run was ended in open sheet, with no pin to join. The run is
  /// handed over as it was drawn — start pin point, waypoints, end point — so
  /// the canvas can commit exactly the line it was previewing.
  onDrawLooseWire: (start: SchematicPoint, waypoints: RoutePoint[], end: SchematicPoint) => void;
  /// The canvas owner retains the semantic identity of a non-pin source (for
  /// example a module terminal), while this hook owns the geometric run.
  /// `onFinishHeldConnection` returns whether such a source is active.
  ///
  /// They are routed through here rather than handled by the owner's own key
  /// handler because only the *first* Escape listener registered on the window
  /// gets to run: this one fires, updates state, and React re-registers the
  /// owner's listener mid-dispatch — where a listener added during a dispatch
  /// is never called for it. One handler, one place.
  onFinishHeldConnection: (point: SchematicPoint) => boolean;
  onAbandonHeldConnection: () => void;
  /// Rectangle tool: a box was dragged out on the sheet.
  onDrawRect: (rect: { x: number; y: number; width: number; height: number }) => void;
  /// Text tool: the operator picked where a note should go.
  onPlaceText: (at: SchematicPoint) => void;
  onDeleteComponent: (id: string) => void;
  /// No-connect tool: a pin was clicked.
  onToggleNoConnect: (pin: string) => void;
  onDeleteNetLine: (key: string) => void;
  onSelectComponent: (id: string | null) => void;
  onSelectComponents: (ids: string[]) => void;
  onSelectNetLine: (key: string | null) => void;
  onMoveComponent: (id: string, x: number, y: number) => void;
};

/// How far from a pin the label tool will still reach to name its net. A label
/// may be placed anywhere, but it names the net a pin sits on, so a click has
/// to find one — generous enough to click beside a symbol rather than exactly
/// on a 3px pin dot, tight enough that it cannot grab a pin across the sheet.
/// How far from a pin a label or hierarchical port may be dropped and still
/// name it. Exported because the canvas draws the pin that is in reach while a
/// port is in hand — a preview of a rule the interaction owns is only honest if
/// both read the same number.
/// Smaller than this in either direction and the gesture was a click, not a
/// box. Without the guard a stray press leaves an all-but-invisible rectangle
/// on the sheet that still catches selections.
const MIN_RECT_SIZE = 8;

/// Past this much movement a press-drag-release is a marquee rather than a
/// click that wobbled.
const MARQUEE_MIN_EXTENT = 3;

function snapToGrid(value: number, gridSize: number): number {
  if (gridSize <= 1) {
    return value;
  }
  return Math.round(value / gridSize) * gridSize;
}

export function buildSchematicMovePayload(args: {
  movingIds: string[];
  includeGroupExtras: boolean;
  componentPositions: Record<string, SchematicPoint>;
  componentRotations: Record<string, number>;
  selectedWireKeys: string[];
  selectableWires: () => { key: string; points: SchematicPoint[] }[];
  selectedLabelOrigins: Record<string, SchematicPoint>;
}): { origins: Record<string, SchematicPoint>; group: SchematicGroupMove | undefined } {
  const positionOf = (id: string) =>
    args.componentPositions[id] ?? args.componentPositions[physicalComponentId(id)];
  const rotationOf = (id: string) =>
    args.componentRotations[id] ?? args.componentRotations[physicalComponentId(id)] ?? 0;

  const origins: Record<string, SchematicPoint> = {};
  for (const id of args.movingIds) {
    const origin = positionOf(id);
    if (origin) {
      origins[id] = origin;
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
  const group = hasGroupExtras ? {
    loose_wire_origins: looseWires,
    components: Object.fromEntries(
      Object.entries(origins).map(([id, origin]) => [
        physicalComponentId(id),
        { ...origin, rotation: rotationOf(id) },
      ]),
    ),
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

export function useCanvasInteraction(params: Params) {
  /// One geometric run for every source type. The owner only remembers whether
  /// a non-pin source needs terminal-placement bookkeeping before commit.
  const wireRun = useWireRun({
    projectId: params.projectId,
    moduleId: params.moduleId,
    pinAnchors: params.pinAnchors,
    gridStepPx: params.gridStepPx,
    onClearSelectedPins: params.onClearSelectedPins,
    onTogglePinSelection: params.onTogglePinSelection,
    onConnectPins: params.onConnectPins,
    onDrawLooseWire: params.onDrawLooseWire,
  });
  const {
    startPin: wireStartPin,
    cursor: wireCursor,
    snapPin: wireSnapPin,
    waypoints: wireWaypoints,
    previewPoints: wirePreviewPoints,
  } = wireRun;
  const [toolMode, setToolMode] = useState<ToolMode>('select');
  /// The wire tool was picked up by clicking a pin with the select tool, so it
  /// is put down again when that run ends.
  const autoStartedWireRef = useRef(false);

  useEffect(() => {
    if (autoStartedWireRef.current && toolMode === 'wire' && !wireRun.startPoint) {
      autoStartedWireRef.current = false;
      setToolMode('select');
    }
  }, [toolMode, wireRun.startPoint]);

  const [snapCursorPoint, setSnapCursorPoint] = useState<SchematicPoint | null>(null);
  const [dragState, setDragState] = useState<DragState>(null);
  const dragStateRef = useRef<DragState>(null);
  dragStateRef.current = dragState;
  const [selectionBox, setSelectionBox] = useState<{ x1: number; y1: number; x2: number; y2: number } | null>(null);
  const [rectDraft, setRectDraft] = useState<RectDraft | null>(null);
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

  useEffect(() => {
    if (!params.readOnly) {
      return;
    }
    setToolMode('select');
    setDragState(null);
    setRouteDragState(null);
    routeDragIntentRef.current = null;
    discardAuthoredSegmentDrag();
    wireRun.clear();
    setRectDraft(null);
  }, [params.readOnly]);

  /// Set once a drag has actually moved a part. Releasing then flushes the
  /// pending layout write; a plain click, which moved nothing, must not post the
  /// sheet.
  const [selectedWireKeys, setSelectedWireKeys] = useState<string[]>([]);
  const pendingGroup = useRef<SchematicGroupMove | null>(null);
  const groupMoved = useRef(false);
  const groupHandlers = useRef(params);
  groupHandlers.current = params;

  useEffect(() => {
    setSelectedWireKeys([]);
    pendingGroup.current = null;
    componentMovedRef.current = false;
    setDragState(null);
    groupHandlers.current.onPreviewGroupMove(null);
  }, [params.projectId, params.moduleId, params.readOnly]);

  const componentMovedRef = useRef(false);
  const onEndComponentDragRef = useRef(params.onEndComponentDrag);
  onEndComponentDragRef.current = params.onEndComponentDrag;

  function componentPositionOf(id: string): SchematicPoint | undefined {
    return params.componentPositions[id] ?? params.componentPositions[physicalComponentId(id)];
  }

  function buildMovePayload(movingIds: string[], includeGroupExtras: boolean) {
    return buildSchematicMovePayload({
      movingIds,
      includeGroupExtras,
      componentPositions: params.componentPositions,
      componentRotations: params.componentRotations,
      selectedWireKeys,
      selectableWires: params.selectableWires,
      selectedLabelOrigins: params.selectedLabelOrigins,
    });
  }

  function isPointInSelectedComponentsBounds(point: SchematicPoint): boolean {
    const views = params.componentViews ?? (params.project?.schematic.components ?? []).map((component, index) => ({
      component,
      instanceKey: `${component.id}#${index}`,
      layout: params.symbolOf(component.id),
    }));
    return pointInSelectionBounds({
      point,
      selectedComponentIds: params.selectedComponentIds,
      views,
      componentPositions: params.componentPositions,
      componentRotations: params.componentRotations,
    });
  }

  /// Every way a drag can end funnels through here — released over the canvas,
  /// released anywhere else in the window, or the pointer leaving the sheet.
  function endComponentDragGesture() {
    if (pendingGroup.current) {
      const move = pendingGroup.current;
      pendingGroup.current = null;
      groupMoved.current = true;
      void groupHandlers.current.onCommitGroupMove(move);
      return;
    }
    if (!componentMovedRef.current) {
      return;
    }
    componentMovedRef.current = false;
    // Suppress the synthetic click that follows mouseup on a dragged symbol so
    // a multi-component drag never collapses the selection down to one part.
    groupMoved.current = true;
    onEndComponentDragRef.current();
  }

  function startKeyboardMove(): boolean {
    if (params.readOnly) {
      return false;
    }
    const movingIds = params.selectedComponentIds;
    const { origins, group } = buildMovePayload(movingIds, true);
    if (Object.keys(origins).length === 0 && !group) {
      return false;
    }
    groupMoved.current = false;
    componentMovedRef.current = false;
    pendingGroup.current = null;
    params.onAbandonHeldConnection();
    wireRun.end();
    rectDraftRef.current = null;
    setRectDraft(null);
    params.onBeginComponentDrag();
    const anchor = snapCursorPoint;
    setDragState({
      mode: 'move',
      ids: movingIds,
      group,
      startX: anchor?.x ?? 0,
      startY: anchor?.y ?? 0,
      origins,
      keyboard: true,
      anchorPending: anchor === null,
    });
    return true;
  }

  function commitKeyboardMove() {
    if (dragStateRef.current?.mode !== 'move' || !dragStateRef.current.keyboard) {
      return;
    }
    endComponentDragGesture();
    // Always swallow the click that places a keyboard move so the selection stays intact.
    groupMoved.current = true;
    setDragState(null);
  }

  function cancelKeyboardMove() {
    const active = dragStateRef.current;
    if (!active || active.mode !== 'move' || !active.keyboard) {
      return;
    }
    if (active.group) {
      pendingGroup.current = null;
      groupHandlers.current.onPreviewGroupMove(null);
    } else if (componentMovedRef.current) {
      for (const [id, origin] of Object.entries(active.origins)) {
        groupHandlers.current.onMoveComponent(id, origin.x, origin.y);
      }
      componentMovedRef.current = false;
    }
    setDragState(null);
  }

  function discardAuthoredSegmentDrag() {
    authoredSegmentDragRef.current = null;
    authoredSegmentDragIntentRef.current = null;
    setAuthoredSegmentDragState(null);
  }

  function finishAuthoredSegmentDrag() {
    const drag = authoredSegmentDragRef.current;
    const pending = authoredSegmentDragIntentRef.current;
    if (drag && pending) {
      // The browser emits a click after mouseup.  Keep the selection the
      // handle made instead of letting the canvas clear it immediately.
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

  /// Set when a marquee has just finished, and read once by the canvas's click
  /// handler so it can tell "clicked empty sheet, drop the selection" from "let
  /// go of a selection box, keep what it caught".
  const marqueeJustEndedRef = useRef(false);

  function consumeMarqueeGesture(): boolean {
    const ended = marqueeJustEndedRef.current;
    marqueeJustEndedRef.current = false;
    return ended;
  }

  /// The same trap for a wire's bend handle. The press lands on the handle and
  /// the release lands wherever the cursor ended up, so the browser reports the
  /// click on their common ancestor — the canvas — whose handler would drop the
  /// selection the press had just made. Bending a wire selects it, and it has
  /// to stay selected once the drag is let go.
  const routeDragJustEndedRef = useRef(false);

  function consumeRouteDragGesture(): boolean {
    const ended = routeDragJustEndedRef.current;
    routeDragJustEndedRef.current = false;
    return ended;
  }

  /// The box being dragged out, mirrored into a ref so the window-level mouseup
  /// — registered once, and therefore holding the first render's closures — can
  /// still finish a gesture released off the canvas.
  const rectDraftRef = useRef(rectDraft);
  rectDraftRef.current = rectDraft;
  const onDrawRectRef = useRef(params.onDrawRect);
  onDrawRectRef.current = params.onDrawRect;

  function endRectGesture() {
    const draft = rectDraftRef.current;
    if (!draft) {
      return;
    }
    rectDraftRef.current = null;
    setRectDraft(null);
    const width = Math.abs(draft.x2 - draft.x1);
    const height = Math.abs(draft.y2 - draft.y1);
    if (width < MIN_RECT_SIZE || height < MIN_RECT_SIZE) {
      return;
    }
    onDrawRectRef.current({
      x: Math.min(draft.x1, draft.x2),
      y: Math.min(draft.y1, draft.y2),
      width,
      height,
    });
  }

  useEffect(() => {
    const onWindowMouseUp = () => {
      if (dragStateRef.current?.mode === 'move' && dragStateRef.current.keyboard) {
        return;
      }
      endComponentDragGesture();
      endRectGesture();
      setDragState(null);
      finishRouteDrag();
      finishAuthoredSegmentDrag();
    };

    window.addEventListener('mouseup', onWindowMouseUp);
    return () => {
      window.removeEventListener('mouseup', onWindowMouseUp);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const isKeyboardMoving = dragState?.mode === 'move' && Boolean(dragState.keyboard);

  useKeyShortcut({
    enabled:
      isKeyboardMoving
      || toolMode === 'wire'
      || rectDraft !== null
      || routeDragState !== null
      || authoredSegmentDragState !== null,
    key: 'Escape',
    onTrigger: () => {
      if (document.querySelector('[aria-modal="true"]')) return;
      if (isKeyboardMoving) {
        cancelKeyboardMove();
        return;
      }
      const hadActiveGesture =
        wireRun.startPin !== null
        || wireRun.startPoint !== null
        || rectDraft !== null
        || routeDragState !== null
        || authoredSegmentDragState !== null;
      params.onAbandonHeldConnection();
      wireRun.end();
      setRouteDragState(null);
      routeDragIntentRef.current = null;
      discardAuthoredSegmentDrag();
      // Abandoned rather than finished: the box goes away instead of landing.
      rectDraftRef.current = null;
      setRectDraft(null);
      params.onClearSelectedPins();
      if (toolMode === 'wire' && !hadActiveGesture) {
        setToolMode('select');
      }
    },
  });

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (toolMode !== 'wire' || wireWaypoints.length === 0) {
        return;
      }
      const target = event.target as HTMLElement | null;
      if (target) {
        const tag = target.tagName.toLowerCase();
        if (tag === 'input' || tag === 'textarea' || target.isContentEditable) {
          return;
        }
      }

      if (event.key !== 'Backspace' && event.key !== 'Delete') {
        return;
      }

      event.preventDefault();
      wireRun.dropLastWaypoint();
    };

    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [toolMode, wireWaypoints.length]);

  function toCanvasPoint(clientX: number, clientY: number) {
    const raw = svgPointAt(params.canvasRef.current, clientX, clientY);
    if (!raw) {
      return null;
    }

    return {
      x: snapToGrid(raw.x, params.gridStepPx),
      y: snapToGrid(raw.y, params.gridStepPx),
    };
  }

  function onPinClick(pin: string, event?: MouseEvent<SVGElement>) {
    if (toolMode === 'delete') {
      return;
    }

    if (toolMode === 'label') {
      // Clicked the pin itself, so the sheet's own placement stands.
      params.onPlaceLabel(pin, null);
      return;
    }

    if (toolMode === 'hierlabel') {
      // A hierarchical label is a real terminal on the sheet. Keep the point
      // the operator chose and draw the eventual wire to the snapped pin from
      // there; snapping the terminal itself onto the pin would erase that
      // geometry before the solver ever sees it.
      const at = event
        ? toCanvasPoint(event.clientX, event.clientY)
        : null;
      params.onPlaceHierLabel(pin, at);
      return;
    }

    if (toolMode !== 'wire') {
      params.onTogglePinSelection(pin);
      return;
    }

    // A terminal or a label held by the wire tool takes this pin instead.
    if (params.onWirePinClick?.(pin)) {
      return;
    }

    wireRun.clickPin(pin);
  }

  function onPinMouseClick(pinId: string, instanceKey: string, event: MouseEvent<SVGElement>) {
    event.stopPropagation();
    if (params.readOnly) {
      return;
    }
    // KiCad's "auto-start wire on pin": a click on a pin end with the select
    // tool means "wire from here", never "select the part behind it". The tool
    // goes back to select once the run is over.
    if (toolMode === 'select') {
      if (!params.canEditCircuit) {
        return;
      }
      autoStartedWireRef.current = true;
      setToolMode('wire');
      params.onAbandonHeldConnection();
      wireRun.clickPin(pinId);
      return;
    }
    if (toolMode === 'delete') {
      params.onDeleteComponent(instanceKey);
      return;
    }
    if (toolMode === 'noconnect') {
      params.onToggleNoConnect(pinId);
      return;
    }
    // Second press of a double-click on a pin: the first already connected to
    // it, so this one ends the run instead of starting the next leg from here.
    if (toolMode === 'wire' && event.detail >= 2 && wireStartPin) {
      wireRun.end();
      return;
    }
    onPinClick(pinId, event);
  }

  function onStartDrag(componentId: string | null, event: MouseEvent<SVGElement>) {
    if (event.button !== 0) {
      return;
    }
    if (params.readOnly) {
      return;
    }
    // Select tool drags a part directly too, not just the dedicated Move tool.
    if (toolMode !== 'move' && toolMode !== 'select') {
      return;
    }

    const point = toCanvasPoint(event.clientX, event.clientY);
    if (!point || (componentId && !componentPositionOf(componentId))) {
      return;
    }

    event.preventDefault();
    event.stopPropagation();
    groupMoved.current = false;
    componentMovedRef.current = false;
    params.onSelectNetLine(null);
    // Shift toggles the part in or out of the selection. An added part can be
    // dragged straight away and carries the group; a removed one stays put.
    const inGroup = componentId === null || params.selectedComponentIds.includes(componentId);
    let movingIds = componentId && !inGroup ? [componentId] : params.selectedComponentIds;
    if (!inGroup && !event.shiftKey) setSelectedWireKeys([]);
    if (event.shiftKey && componentId) {
      const wasSelected = params.selectedComponentIds.includes(componentId);
      const next = wasSelected
        ? params.selectedComponentIds.filter((id) => id !== componentId)
        : [...params.selectedComponentIds, componentId];
      params.onSelectComponents(next);
      params.onSelectComponent(next.length === 1 ? next[0] : null);
      if (wasSelected) {
        return;
      }
      movingIds = next;
    }
    const { origins, group } = buildMovePayload(movingIds, inGroup);
    params.onBeginComponentDrag();
    setDragState({
      mode: 'move',
      ids: movingIds,
      group,
      startX: point.x,
      startY: point.y,
      origins,
    });
    params.onSelectComponents(movingIds);
    params.onSelectComponent(movingIds.length === 1 ? movingIds[0] : null);
  }

  function onCanvasMouseDown(event: MouseEvent<SVGSVGElement>) {
    // A new press starts a new gesture: never let a flag left over from a
    // marquee whose click was swallowed elsewhere suppress this one.
    marqueeJustEndedRef.current = false;
    groupMoved.current = false;

    if (toolMode === 'rect') {
      if (event.button !== 0) {
        return;
      }
      const point = toCanvasPoint(event.clientX, event.clientY);
      if (!point) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      setRectDraft({ x1: point.x, y1: point.y, x2: point.x, y2: point.y });
      return;
    }

    if (toolMode === 'text') {
      if (event.button !== 0) {
        return;
      }
      const point = toCanvasPoint(event.clientX, event.clientY);
      if (!point) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      params.onPlaceText(point);
      return;
    }

    if (toolMode === 'delete') {
      params.onSelectComponent(null);
      params.onSelectComponents([]);
      params.onSelectNetLine(null);
      return;
    }

    if (toolMode === 'label') {
      const target = event.target as Element | null;
      if (target?.closest('.pin-node, .pin-node-hit')) {
        // The pin node's own handler takes it, and places the label at the pin.
        return;
      }
      const point = toCanvasPoint(event.clientX, event.clientY);
      if (!point) return;
      event.preventDefault();
      event.stopPropagation();
      void wireRun.resolveWireTarget(point, 'net_label').then((target) => {
        params.onPlaceLabel(target?.kind === 'pin' ? target.pin : null, point);
      });
      return;
    }

    if (toolMode === 'hierlabel') {
      const target = event.target as Element | null;
      if (target?.closest('.pin-node, .pin-node-hit')) {
        return;
      }
      const point = toCanvasPoint(event.clientX, event.clientY);
      if (!point) return;
      event.preventDefault();
      event.stopPropagation();
      void wireRun.resolveWireTarget(point, 'hier_label').then((target) => {
        params.onPlaceHierLabel(target?.kind === 'pin' ? target.pin : null, point);
      });
      return;
    }

    if (toolMode === 'wire') {
      const target = event.target as Element | null;
      const clickedPinNode = Boolean(target?.closest('.pin-node, .pin-node-hit'));
      if (clickedPinNode) {
        return;
      }
      const point = toCanvasPoint(event.clientX, event.clientY);
      if (!point) {
        return;
      }

      // Second press of a double-click: finish the run rather than dropping yet
      // another waypoint at the same spot.
      //
      // This is checked *before* the guard below, which only lets presses on
      // the canvas element itself through. A run is ended wherever the operator
      // double-clicks — over the sheet background, a page border, an annotation
      // — and all of those are elements in front of the canvas, so the guard
      // used to swallow the second press and leave the wire still following the
      // cursor with no way to put it down but Escape.
      if (event.detail >= 2) {
        // A non-pin source owns semantic state as well as the geometric run,
        // and must clear that state when it is put down.
        if (params.onFinishHeldConnection(point)) {
          return;
        }
        if (wireRun.startPoint) {
          wireRun.finish(point);
          return;
        }
      }

      if (event.target !== event.currentTarget && !wireSnapPin) {
        return;
      }

      // A click close enough to a pin but not on its SVG hit target closes a
      // held terminal/label run through the same snapped endpoint as a normal
      // pin-origin run. Without this, the canvas would start a second pin run
      // and lose the held source's intermediate corners.
      if (wireSnapPin && params.onWirePinClick?.(wireSnapPin)) {
        return;
      }

      wireRun.pressOnSheet(point);
      return;
    }

    if (toolMode !== 'move' && toolMode !== 'select') {
      return;
    }

    const point = toCanvasPoint(event.clientX, event.clientY);
    if (!point) {
      return;
    }

    // In Move mode, dragging inside the bounding box of selected parts moves
    // the whole group directly rather than clearing the selection for a marquee.
    if (
      toolMode === 'move'
      && !event.shiftKey
      && isPointInSelectedComponentsBounds(point)
    ) {
      onStartDrag(null, event);
      return;
    }

    setDragState({
      mode: 'select',
      startX: point.x,
      startY: point.y,
      currentX: point.x,
      currentY: point.y,
      additive: event.shiftKey,
    });
    setSelectionBox({ x1: point.x, y1: point.y, x2: point.x, y2: point.y });
    params.onSelectNetLine(null);
    if (!event.shiftKey) {
      setSelectedWireKeys([]);
      params.onSelectComponent(null);
      params.onSelectComponents([]);
    }
  }

  function selectNetLine(netKey: string, event: MouseEvent<SVGElement>) {
    event.stopPropagation();
    if (toolMode === 'delete') {
      params.onDeleteNetLine(netKey);
      return;
    }

    setSelectedWireKeys([]);
    params.onSelectNetLine(netKey);
    params.onSelectComponent(null);
    params.onSelectComponents([]);
  }

  function onDragMove(event: MouseEvent<SVGSVGElement>) {
    const hoveredPoint = toCanvasPoint(event.clientX, event.clientY);
    setSnapCursorPoint(hoveredPoint);

    if (rectDraft) {
      if (hoveredPoint) {
        setRectDraft({ ...rectDraft, x2: hoveredPoint.x, y2: hoveredPoint.y });
      }
      return;
    }

    if (toolMode === 'wire' && hoveredPoint) {
      wireRun.trackCursor(hoveredPoint);
    }

    if (routeDragState) {
      const point = hoveredPoint;
      if (point) {
        const rawMid = routeDragState.mode === 'hvh'
          ? point.x - routeDragState.offset
          : point.y - routeDragState.offset;
        // Snap the bend itself, not just the cursor delta, so a route whose
        // stored mid was already off-grid does not stay off-grid forever.
        const mid = snapToGrid(rawMid, params.gridStepPx);
        // This is semantic gesture state only. The server moves the stored
        // middle segment and canonicalizes its surrounding elbows on release.
        routeDragIntentRef.current = {
          key: routeDragState.key,
          intent: { kind: 'move_segment', segment_index: 1, coordinate: mid },
        };
      }
      return;
    }

    const authoredDrag = authoredSegmentDragRef.current;
    if (authoredDrag) {
      const point = hoveredPoint;
      if (point) {
        const rawCoordinate = authoredDrag.horizontal
          ? point.y - authoredDrag.offset
          : point.x - authoredDrag.offset;
        // A legacy off-grid run can carry an off-grid grab offset even though
        // the cursor is snapped. Snap the resulting coordinate as well so a
        // drag repairs that geometry instead of perpetuating it.
        const coordinate = snapToGrid(rawCoordinate, params.gridStepPx);
        authoredSegmentDragIntentRef.current = {
          key: authoredDrag.key,
          intent: { kind: 'move_segment', segment_index: authoredDrag.segmentIndex, coordinate },
        };
      }
      return;
    }

    if (!dragState) {
      return;
    }

    const point = hoveredPoint;
    if (!point) {
      return;
    }

    if (dragState.mode === 'select') {
      setDragState({
        ...dragState,
        currentX: point.x,
        currentY: point.y,
      });
      setSelectionBox({ x1: dragState.startX, y1: dragState.startY, x2: point.x, y2: point.y });
      return;
    }

    if (dragState.mode === 'move' && dragState.anchorPending) {
      setDragState({
        ...dragState,
        startX: point.x,
        startY: point.y,
        anchorPending: false,
      });
      return;
    }

    const dx = point.x - dragState.startX;
    const dy = point.y - dragState.startY;
    if (dragState.group) {
      const translate = <T extends SchematicPoint>(entries: Record<string, T>) => Object.fromEntries(
        Object.entries(entries).map(([key, p]) => [key, { ...p, x: p.x + dx, y: p.y + dy }]),
      );
      const move = dx || dy ? {
        components: translate(dragState.group.components),
        loose_wire_origins: translate(dragState.group.loose_wire_origins),
        wire_origins: translate(dragState.group.wire_origins),
        labels: translate(dragState.group.labels),
      } : null;
      pendingGroup.current = move;
      params.onPreviewGroupMove(move);
      return;
    }
    if (dx === 0 && dy === 0 && !componentMovedRef.current) {
      return;
    }
    for (const id of dragState.ids) {
      const origin = dragState.origins[id];
      if (!origin) {
        continue;
      }
      // Snap the resulting position itself, not just the delta — otherwise a
      // part whose stored position was already off-grid stays off-grid forever.
      params.onMoveComponent(
        id,
        snapToGrid(origin.x + dx, params.gridStepPx),
        snapToGrid(origin.y + dy, params.gridStepPx),
      );
      componentMovedRef.current = true;
    }
  }

  function finalizeSelection(releasePoint?: SchematicPoint) {
    if (!dragState || dragState.mode !== 'select') {
      return;
    }

    const rawX1 = dragState.startX;
    const rawY1 = dragState.startY;
    const rawX2 = releasePoint?.x ?? dragState.currentX;
    const rawY2 = releasePoint?.y ?? dragState.currentY;

    // A drag with extent is a marquee, not a click. The browser still delivers
    // a click when the press and the release both land on the canvas, and the
    // canvas answers a click by clearing the selection — so the gesture has to
    // announce itself or it would undo its own result. See
    // `consumeMarqueeGesture`.
    if (Math.abs(rawX2 - rawX1) > MARQUEE_MIN_EXTENT || Math.abs(rawY2 - rawY1) > MARQUEE_MIN_EXTENT) {
      marqueeJustEndedRef.current = true;
    }

    const x1 = Math.min(rawX1, rawX2);
    const y1 = Math.min(rawY1, rawY2);
    const x2 = Math.max(rawX1, rawX2);
    const y2 = Math.max(rawY1, rawY2);

    const selectedIds = (params.componentViews ?? (params.project?.schematic.components ?? [])
      .map((component, index) => ({
        component,
        index,
        instanceKey: `${component.id}#${index}`,
        layout: params.symbolOf(component.id),
      })))
      .filter(({ component, instanceKey, layout }) => {
        const point = params.componentPositions[instanceKey] ?? params.componentPositions[component.id];
        if (!point) {
          return false;
        }

        const rotation = normalizeRotation(params.componentRotations[instanceKey] ?? params.componentRotations[component.id] ?? 0);
        const bounds = layoutBoundsAt(point, layout, rotation);
        const bx1 = bounds.left;
        const by1 = bounds.top;
        const bx2 = bounds.right;
        const by2 = bounds.bottom;
        return bx1 <= x2 && bx2 >= x1 && by1 <= y2 && by2 >= y1;
      })
      .map(({ instanceKey }) => instanceKey);

    const nextIds = dragState.additive
      ? [...params.selectedComponentIds, ...selectedIds.filter((id) => !params.selectedComponentIds.includes(id))]
      : selectedIds;
    params.onSelectComponents(nextIds);
    params.onSelectComponent(nextIds.length === 1 ? nextIds[0] : null);
    if (marqueeJustEndedRef.current) {
      const wireKeys = params.selectableWires().filter(({ points }) =>
        points.every(p => p.x >= x1 && p.x <= x2 && p.y >= y1 && p.y <= y2)
      ).map(wire => wire.key);
      setSelectedWireKeys(previous => dragState.additive ? [...new Set([...previous, ...wireKeys])] : wireKeys);
      params.onSelectLabels?.(params.labelsInBox?.({ x1, y1, x2, y2 }) ?? []);
    }
    setSelectionBox(null);
  }

  function onCanvasMouseUp(event: MouseEvent<SVGSVGElement>) {
    if (dragStateRef.current?.mode === 'move' && dragStateRef.current.keyboard) {
      return;
    }
    const point = toCanvasPoint(event.clientX, event.clientY);
    finalizeSelection(point ?? undefined);
    endRectGesture();
    endComponentDragGesture();
    finishRouteDrag();
    finishAuthoredSegmentDrag();
    setDragState(null);
  }

  function onCanvasMouseLeave() {
    if (dragStateRef.current?.mode === 'move' && dragStateRef.current.keyboard) {
      setSnapCursorPoint(null);
      return;
    }
    finalizeSelection();
    endRectGesture();
    endComponentDragGesture();
    finishRouteDrag();
    finishAuthoredSegmentDrag();
    setDragState(null);
    setSnapCursorPoint(null);
    if (toolMode === 'wire') {
      wireRun.clearCursor();
    }
  }

  function onRouteHandleMouseDown(lineKey: string, mode: RouteMode, mid: number, event: MouseEvent<SVGElement>) {
    if (event.button !== 0) {
      return;
    }
    if (
      params.readOnly
      || (toolMode !== 'wire' && toolMode !== 'move' && toolMode !== 'select')
    ) {
      return;
    }

    const route = params.netRoutes.find(({ line }) => line.key === lineKey);
    if (!route?.line.authored || route.route.points.length !== 3) {
      return;
    }

    const point = toCanvasPoint(event.clientX, event.clientY);
    if (!point) {
      return;
    }

    event.preventDefault();
    event.stopPropagation();
    // The bend handle covers the middle stretch of every wire — the widest,
    // most obvious part of it, and where an operator aims to pick the wire up.
    // It swallowed the press and only ever started a bend drag, so clicking the
    // middle of a wire selected nothing at all. Selecting here costs the drag
    // nothing and makes the whole length of the wire selectable.
    selectNetLine(lineKey, event);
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
      || (toolMode !== 'wire' && toolMode !== 'move' && toolMode !== 'select')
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
    const point = toCanvasPoint(event.clientX, event.clientY);
    if (!point) {
      return;
    }

    event.preventDefault();
    selectNetLine(lineKey, event);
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

  function activateTool(nextTool: ToolMode) {
    if (params.readOnly && nextTool !== 'select') {
      return;
    }
    if (!params.canEditCircuit && (nextTool === 'wire' || nextTool === 'label' || nextTool === 'hierlabel' || nextTool === 'delete' || nextTool === 'noconnect')) {
      return;
    }
    cancelKeyboardMove();
    autoStartedWireRef.current = false;
    setToolMode(nextTool);
    params.onAbandonHeldConnection();
    wireRun.end();
    rectDraftRef.current = null;
    setRectDraft(null);
  }

  return {
    toolMode,
    snapCursorPoint,
    wireStartPin,
    wireStartPoint: wireRun.startPoint,
    wireWaypoints,
    wirePreviewPoints,
    wireCursor,
    wireSnapPin,
    dragState,
    isKeyboardMoving,
    selectionBox,
    rectDraft,
    routeDragState,
    activateTool,
    startKeyboardMove,
    commitKeyboardMove,
    cancelKeyboardMove,
    consumeMarqueeGesture,
    consumeRouteDragGesture,
    selectedWireKeys,
    consumeGroupClick: () => {
      const moved = groupMoved.current;
      groupMoved.current = false;
      return moved;
    },
    clearWireGroup: () => setSelectedWireKeys([]),
    resetWireInteraction: wireRun.end,
    beginWireAt: wireRun.beginAt,
    closeWireAt: wireRun.closeAt,
    finishWireRun: wireRun.finish,
    resolveWireTarget: wireRun.resolveWireTarget,
    onPinMouseClick,
    onStartDrag,
    onCanvasMouseDown,
    selectNetLine,
    onDragMove,
    onCanvasMouseUp,
    onCanvasMouseLeave,
    onRouteHandleMouseDown,
    onAuthoredSegmentHandleMouseDown,
  };
}
