import { useLabel } from '../common/labels';
import { SmartLayout } from './SmartLayout';
import { useText } from '../common/language';
import { MouseEvent, useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from 'react';
import { svgPointAt } from '../common/canvas';
import { EditorToolbar, ToolbarButton, ToolbarGroup, toolbarIcons } from '../common/EditorToolbar';
import { useKeyBinding, useKeyShortcut } from '../common/keyboard';
import { useCanvasViewport } from '../common/useCanvasViewport';
import { CreateModuleModal } from './CreateModuleModal';
import { DesignCheckPanel } from './DesignCheckPanel';
import { OperatingPointOverlay } from '../simulation/OperatingPointOverlay';
import { SimulationPanel } from '../simulation/SimulationPanel';
import { useCircuitSimulation } from '../simulation/useCircuitSimulation';
import {
  applyLiveInstancePortPlacements,
  applyLiveInstancePositions,
  applyLiveNetLabelPlacements,
  applyLivePinLabelPlacements,
  applyLiveTerminalPlacements,
  netLabelName,
  type HierarchyCanvasModel
} from './hierarchyCanvas';
import { ModuleSwitcher } from './ModuleSwitcher';
import {
  routeFromPoints,
} from './netRouting';
import { createSchematicAnnotationCommands } from './schematicAnnotationCommands';
import { SchematicAnnotations } from './SchematicAnnotations';
import { SchematicCanvasBackground } from './SchematicCanvasBackground';
import { createSchematicConnectionInteractions } from './schematicConnectionInteractions';
import { SchematicEditDialogs } from './SchematicEditDialogs';
import { SchematicGesturePreview, SchematicSnapCursor } from './SchematicGesturePreview';
import { SchematicInteractionOverlay, SchematicJunctions } from './SchematicInteractionOverlay';
import { createSchematicLabelCommands } from './schematicLabelCommands';
import { SchematicLabels } from './SchematicLabels';
import { SchematicLibraryDialogs } from './SchematicLibraryDialogs';
import { SchematicModuleInstances } from './SchematicModuleInstances';
import { SchematicPlacementPreview } from './SchematicPlacementPreview';
import { SchematicSymbols } from './SchematicSymbols';
import { SchematicToolPalette } from './SchematicToolPalette';
import { SchematicWireHandles } from './SchematicWireHandles';
import { SchematicWires } from './SchematicWires';
import { physicalComponentId } from './symbolUnits';
import { liveSheetJunctions } from './schematicInteractionHelpers';
import { ToolSettingsPanel } from './ToolSettingsPanel';
import { SchematicPoint, type SchematicGroupMove, type DesignCheckIssueDto } from './types';
import { useCanvasInteraction } from './useCanvasInteraction';
import { useDesignCheck } from './useDesignCheck';
import { useFootprintMap } from './useFootprintMap';
import { useHeldConnection } from './useHeldConnection';
import { useInstancePortPlacementDrag } from './useInstancePortPlacementDrag';
import { useSchematicDialogs } from './useSchematicDialogs';
import { useSchematicFocus } from './useSchematicFocus';
import { useSchematicOverlayPersistence } from './useSchematicOverlayPersistence';
import { useSchematicPlacementTools } from './useSchematicPlacementTools';
import { useSchematicWireHover } from './useSchematicWireHover';
import { useSheetAnnotations } from './useSheetAnnotations';
import { useSheetLabelPlacements } from './useSheetLabelPlacements';
import { useSheetSelection } from './useSheetSelection';
import { DEFAULT_SCHEMATIC_GRID_SIZE, useSheetViewPreferences } from './useSheetViewPreferences';
import { useSymbolGeometry } from './useSymbolGeometry';
import type { SchematicWorkspaceProps as Props, SchematicSelectionFilter } from './workspaceTypes';
export type { ModulePlacementDraft } from './workspaceTypes';

/// Where the sheet's view preferences live. Not per project: an operator who
/// likes a 50 mil grid and a paper tint likes it in every project.

const SCHEMATIC_WIDTH = 1600;
const SCHEMATIC_HEIGHT = 900;

const MIN_CANVAS_ZOOM = 0.35;
const MAX_CANVAS_ZOOM = 3;
const ZOOM_WHEEL_SENSITIVITY = 0.0015;

/// Compose sheet editing, persistence, tools, and the independently drawn layers.
export function SchematicWorkspace(props: Props) {
  const labelText = useLabel();
  const uiText = useText();
  const [sheetDock,setSheetDock]=useState<HTMLDivElement|null>(null);
  const [smartOpen, setSmartOpen] = useState(false);
  const canvasRef = useRef<SVGSVGElement | null>(null);
  const { wireNameAtCursor, trackWireNameAtCursor, clearWireNameAtCursor } = useSchematicWireHover(rawCanvasPoint);
  const [groupPreview, setGroupPreview] = useState<SchematicGroupMove | null>(null);
  const componentPositions = useMemo(() => {
    if (!groupPreview) return props.componentPositions;
    const positions = { ...props.componentPositions, ...groupPreview.components };
    for (const key of Object.keys(props.componentPositions)) {
      const moved = groupPreview.components[physicalComponentId(key)];
      if (moved) positions[key] = moved;
    }
    return positions;
  }, [props.componentPositions, groupPreview]);
  const [showSelectionFilter, setShowSelectionFilter] = useState(true);
  const [showDesignCheck, setShowDesignCheck] = useState(false);
  const [showSimulation, setShowSimulation] = useState(false);
  const [pendingModuleRect, setPendingModuleRect] = useState<{ x: number; y: number; width: number; height: number } | null>(null);
  const nextModuleRefdes = useMemo(() => {
    const used = new Set((props.hierarchy?.instances ?? []).map((inst) => inst.refdes.toUpperCase()));
    let n = 1;
    while (used.has(`M${n}`)) n += 1;
    return `M${n}`;
  }, [props.hierarchy]);
  const [designCheckSeverity, setDesignCheckSeverity] = useState<'all' | 'error' | 'warning' | 'info'>('all');
  const [activeDesignIssue, setActiveDesignIssue] = useState<number | null>(null);
  /// Which footprint each part is mapped to, and the dialog that fixes the ones
  /// that have none.
  const footprintMap = useFootprintMap({
    components: props.project?.schematic.components ?? [],
    onAssignSymbol: props.onAssignSymbol,
    onAssignFootprintToComponents: props.onAssignFootprintToComponents,
  });
  const [selectionFilter, setSelectionFilter] = useState<SchematicSelectionFilter>({
    components: true,
    instances: true,
    labels: true,
    annotations: true,
    wires: true,
    pins: true,
  });
  const {
    viewport,
    setViewport,
    onWheel: onSchematicWheel,
    beginPan,
    updatePan,
    endPan,
  } = useCanvasViewport({
    baseWidth: SCHEMATIC_WIDTH,
    fitPage: props.project?.schematic.layout?.page,
    baseHeight: SCHEMATIC_HEIGHT,
    minZoom: MIN_CANVAS_ZOOM,
    maxZoom: MAX_CANVAS_ZOOM,
    wheelSensitivity: ZOOM_WHEEL_SENSITIVITY,
  });
  const placementTools = useSchematicPlacementTools(props, (tool) => activateTool(tool));
  const {
    placingSymbol, takeSymbolInHand, dropSymbolInHand, dropModuleInHand, setLabelTarget, setLabelDraft,
    setLabelHint, hierLabelPromptOpen, setHierLabelPromptOpen, setHierLabelDraft, placingHierLabelName,
    setPlacingHierLabelName, commitHierLabelPlacement,
  } = placementTools;

  const insideModule = Boolean(
    props.activeModuleId && props.hierarchy && props.activeModuleId !== props.hierarchy.top_module_id,
  );
  // Every design edit hands down a new project object; that is the cue to
  // re-netlist and to mark an earlier result stale.
  const simulation = useCircuitSimulation(props.projectId, showSimulation, props.project);
  const operatingPoint = showSimulation && !insideModule && simulation.outcome?.settings.analysis.kind === 'operating_point'
    ? simulation.outcome.processed.voltages
    : null;

  /// How the sheet is presented — grid, tint, and how the next rectangle or
  /// note will be drawn. Browser-local: none of it is part of the design.
  const viewPreferences = useSheetViewPreferences();
  const {
    gridStepMil,
    gridStepPx,
    sheetColors,
    rectStyle,
    textStyle,
  } = viewPreferences;

  /// Where the operator has put the sheet's labels, for the ones they have
  /// moved. Everything else about a label — its name, what it is on, where the
  /// drawing would otherwise place it — belongs to the sheet the backend
  /// resolves; this is only the exceptions.
  const {
    labelPositions,
    labelPositionsRef,
    hydrate: hydrateLabelPlacements,
    adopt: adoptLabelPlacements,
    staged: stageLabelPlacement,
    dropped: dropLabelPlacement,
    place: placeLabelPlacement,
    placeIfUnplaced,
    clearLabelPlacement,
    beginLabelDrag: beginLabelPlacementDrag,
    moveDraggedLabel,
    finishDraggedLabel,
  } = useSheetLabelPlacements({
    layoutEndpoint: props.layoutEndpoint ?? null,
    gridStepPx,
    rawCanvasPoint,
    // Read at drag-release time, by which point the model below is built.
    defaultPlacementOf: (key) => {
      const label = hierarchyCanvas.labels.find((candidate) => candidate.key === key);
      return label ? { x: label.default_x, y: label.default_y } : null;
    },
  });

  /// What is selected among the things the layout owns, and the order Delete
  /// consults the sheet's selections in. The wire selection is the controller's
  /// — it names a net — so the two have to be arbitrated somewhere, and this is
  /// where.
  const sheetSelection = useSheetSelection({
    canEditCircuit: props.canEditCircuit,
    canEditLayout: props.canEditLayout,
    selectedNetLineKey: props.selectedNetLineKey,
    deleteSelectedAnnotation: () => deleteSelectedAnnotation(),
    pinOfLabel: (key) => hierarchyCanvas.labels.find((candidate) => candidate.key === key)?.pin ?? null,
    netOfLabel: (key) => netLabelName(key),
    hasPlacement: (key) => key in labelPositions,
    onBeginLayoutChange: props.onBeginLayoutChange,
    onLabelPin: (pin, netName) => { void props.onLabelPin(pin, netName); },
    clearLabelPlacement: (key) => { void clearLabelPlacement(key); },
    removeNetLabel: (key) => removeNetLabel(key),
    deleteLabels: (keys) => deleteLabelSet(keys),
  });

  const noConnectPins = useMemo(
    () => new Set(props.project?.schematic?.layout?.no_connects ?? []),
    [props.project],
  );

  const projectId = props.project?.id ?? null;
  const { page, applyPage, labelMirrors, setLabelMirrors, flushLabels } = useSchematicOverlayPersistence({
    props, labelPositions, labelPositionsRef, hydrateLabelPlacements, adoptLabelPlacements,
    // Annotation tools are composed below; these callbacks are read only after render.
    hydrateAnnotations: (incoming, switchedScope) => hydrateAnnotations(incoming, switchedScope),
    adoptAnnotations: (incoming) => adoptAnnotations(incoming),
    captureAnnotations: () => annotationsRef.current,
    clearSelection: () => sheetSelection.clear(),
  });

  /// Un-draw a wire: take back the line the operator drew, and the place they
  /// chose for the name it carried. The netlist half — which pins come off
  /// which net — belongs to the controller and follows.
  ///
  /// Both halves are done here rather than left to the prune below, which stands
  /// down when the sheet has no wires left at all: deleting the only wire is
  /// exactly the case that would slip through it.
  /// Where the symbols are, what they cover, and where their pins land — the
  /// chain everything else on the sheet is built on, and the one whose
  /// memoisation a drag depends on.
  const {
    entries: componentRenderEntries,
    anchors: pinAnchors,
  } = useSymbolGeometry({
    components: props.project?.schematic.components ?? [],
    symbolUnits: props.project?.schematic.layout?.symbol_units,
    symbolGraphics: props.symbolGraphics,
    symbolGraphicsVersion: props.symbolGraphicsVersion,
    symbolOf: props.symbolOf,
    componentPositions,
    componentRotations: props.componentRotations,
    serverPinAnchors: props.sheetPinAnchors,
  });

  // Connection state is calculated with the saved sheet by the server. Drag
  // deltas may move how a label is drawn, but never change its electrical state.
  const connectedPins = useMemo(
    () => new Set(props.sheetPinAnchors.filter((anchor) => anchor.connected).map((anchor) => anchor.pin)),
    [props.sheetPinAnchors],
  );

  const liveLabelPositions = useMemo(
    () => (groupPreview ? { ...labelPositions, ...groupPreview.labels } : labelPositions),
    [labelPositions, groupPreview],
  );

  const liveInstancePositions = useMemo(
    () => (groupPreview?.instances ? { ...props.instancePositions, ...groupPreview.instances } : props.instancePositions),
    [props.instancePositions, groupPreview],
  );

  const hierarchyCanvas = useMemo<HierarchyCanvasModel>(() => {
    // The server is the only hierarchy layout authority. Until its sheet has
    // arrived, show no hierarchy geometry rather than inventing a fallback
    // placement. The three local passes below are display-only drag deltas.
    if (!props.hierarchySheet) {
      return { instances: [], terminals: [], labels: [], netLabels: [], boxes: [] };
    }
    const placed = applyLiveInstancePositions(props.hierarchySheet, liveInstancePositions);
    const ported = applyLiveInstancePortPlacements(placed, liveLabelPositions);
    const terminalled = applyLiveTerminalPlacements(ported, liveLabelPositions);
    const pinLabelled = applyLivePinLabelPlacements(terminalled, liveLabelPositions);
    const base = applyLiveNetLabelPlacements(pinLabelled, liveLabelPositions);
    return { ...base, labels: base.pin_labels ?? [], netLabels: base.net_labels ?? [] };
  }, [liveInstancePositions, liveLabelPositions, props.hierarchySheet]);

  // Wire paths are the saved geometry. A local drag draft is the only
  // short-lived exception, and it becomes one polyline update on release.
  const netRoutes = useMemo(
    () =>
      props.schematicNetLines.flatMap((line) => {
        const routed = props.sheetWires.find((wire) => wire.key === line.key);
        // A wire is drawable only once the sheet has resolved and returned its
        // saved polyline. Never substitute a browser dogleg for a response
        // that is missing or still loading.
        if (!routed || routed.points.length < 2) {
          return [];
        }
        const origin = groupPreview?.wire_origins[line.key];
        const dx = origin ? origin.x - routed.points[0][0] : 0;
        const dy = origin ? origin.y - routed.points[0][1] : 0;
        const points = routed.points.map(([x, y]) => ({ x: x + dx, y: y + dy }));
        return [{ line, route: routeFromPoints(points) }];
      }),
    [props.schematicNetLines, props.sheetWires, groupPreview],
  );

  // A label's open/closed marker describes its own anchor, not a cached net
  // name.  In particular, a wire that has just been committed must fill the
  // marker at the label it touches, and removing that wire must open it again.
  const {
    unDrawWire, dropStaleWireNamePlacements, removeNetLabel, labelsInBox, deleteLabelSet,
    selectedFreeLabelKey, toggleSelectedLabelMirror, renameLabel,
  } = createSchematicLabelCommands({
    props, hierarchyCanvas, sheetSelection, selectionFilter, labelPositionsRef, dropLabelPlacement,
    clearLabelPlacement, placeLabelPlacement, labelMirrors, setLabelMirrors,
  });

  const netLabelIsConnected = useCallback(
    (label: { connected: boolean }) => label.connected,
    [],
  );

  useEffect(() => {
    if (!props.project) {
      return;
    }

    if (props.schematicNetLines.length === 0) {
      return;
    }

    const valid = new Set(props.schematicNetLines.map((line) => line.key));

    // The name drawn on a wire goes with it, the way KiCad's does: a label
    // there is an object the operator placed and outlives everything it touches,
    // but a wire's own net name is not an object — it is how the wire says which
    // net it is. So a position chosen for one belongs to that wire, and leaving
    // it behind means the next wire to take the key inherits a placement nobody
    // made for it. Labels proper (`label:`, `module-port:`, a free-standing
    // label's own key) are untouched here.
    dropStaleWireNamePlacements(valid);
  }, [props.schematicNetLines]);

  const schematicZoom = useMemo(() => SCHEMATIC_WIDTH / viewport.width, [viewport.width]);

  const {
    toolMode,
    snapCursorPoint,
    wireStartPin,
    wireStartPoint,
    wirePreviewPoints,
    wireCursor,
    wireSnapPin,
    dragState,
    isKeyboardMoving,
    selectionBox,
    rectDraft,
    activateTool,
    startKeyboardMove,
    commitKeyboardMove,
    cancelKeyboardMove,
    consumeMarqueeGesture,
    consumeRouteDragGesture,
    selectedWireKeys, clearWireGroup, consumeGroupClick,
    resetWireInteraction,
    beginWireAt,
    closeWireAt,
    finishWireRun,
    resolveWireTarget,
    onPinMouseClick,
    onStartDrag,
    onCanvasMouseDown,
    selectNetLine,
    onDragMove,
    onCanvasMouseUp,
    onCanvasMouseLeave,
    onRouteHandleMouseDown,
    onAuthoredSegmentHandleMouseDown,
  } = useCanvasInteraction({
    projectId: props.project?.id,
    moduleId: props.activeModule?.id,
    canvasRef,
    readOnly: !props.canEditLayout,
    canEditCircuit: props.canEditCircuit,
    viewport,
    gridStepPx,
    project: props.project,
    componentViews: selectionFilter.components ? componentRenderEntries : [],
    moduleInstances: selectionFilter.instances ? hierarchyCanvas.instances : [],
    instancePositions: props.instancePositions,
    componentPositions: props.componentPositions,
    componentRotations: props.componentRotations,
    symbolGraphics: props.symbolGraphics,
    symbolOf: props.symbolOf,
    selectedComponentIds: props.selectedComponentIds,
    selectableWires: () => [
      ...(selectionFilter.wires && props.canEditCircuit ? netRoutes.filter(r => r.line.authored)
        .map(({ line, route }) => ({ key: `wire:${line.key}`, points: route.points })) : []),
      ...(selectionFilter.annotations ? Object.entries(annotations).flatMap(([id, item]) =>
        item.kind === 'wire' && item.points.length >= 2 ? [{ key: `loose:${id}`, points: item.points }] : []) : []),
    ],
    selectedLabelOrigins: Object.fromEntries([
      ...hierarchyCanvas.netLabels, ...hierarchyCanvas.labels, ...hierarchyCanvas.terminals,
    ].filter(label => selectionFilter.labels && sheetSelection.isSelected(label.key))
      .map(label => [label.key, { x: label.x, y: label.y }])),
    onPreviewGroupMove: setGroupPreview,
    onCommitGroupMove: async (move) => {
      try {
        await props.onMoveGroup(move);
      } finally {
        setGroupPreview(current => current === move ? null : current);
      }
    },
    labelsInBox: (box) => labelsInBox(box),
    onSelectLabels: (keys) => sheetSelection.selectMany(keys),
    schematicNetLines: props.schematicNetLines,
    pinAnchors,
    netRoutes,
    onBeginRouteEdit: props.onBeginLayoutChange,
    onCommitWireEdit: (wireId, intent) => { void props.onEditSchematicWire(wireId, intent); },
    onBeginComponentDrag: props.onBeginComponentDrag,
    onEndComponentDrag: props.onEndComponentDrag,
    onTogglePinSelection: props.onTogglePinSelection,
    onClearSelectedPins: props.onClearSelectedPins,
    onConnectPins: (_pinA: string | null, _pinB: string | null, points: SchematicPoint[]) => {
      props.onAddSchematicWire(points);
    },
    // A terminal or a label held by the wire tool takes the next pin, wherever
    // the click reached it from — the pin itself, or a net label sitting on it.
    onWirePinClick: (pin: string) => heldConnection.closeOnPin(pin),
    // A drop with a pin in reach names that pin's net, as it always has. One
    // with nothing in reach is no longer a dead end: it puts a label of its own
    // on the sheet, which can be wired afterwards the way a hierarchical label
    // can. The modal is the same either way; only `pin` says which it will be.
    onPlaceLabel: (pin: string | null, at: SchematicPoint | null) => {
      setLabelHint(null);
      setLabelTarget({ pin, at });
      setLabelDraft(pin ? props.netNameOfPin(pin) ?? '' : '');
    },
    // The name was already asked for when the port was taken in hand; a
    // click here just decides where it lands, the same as a part drop.
    onPlaceHierLabel: (pin: string | null, at: SchematicPoint | null) => {
      void commitHierLabelPlacement(pin, at);
    },
    // The run ended in open sheet: keep the line that was drawn. Same geometry
    // as the preview above it, so the wire that lands is the one the operator
    // was looking at when they double-clicked.
    onDrawLooseWire: (start, waypoints, end) => {
      // A loose wire is an annotation, not electrical geometry. Preserve the
      // gesture points directly; all electrical wire commits are canonicalized
      // by the server in `onAddSchematicWire`.
      const points = [start, ...waypoints, end];
      if (keepDrawnRun(points)) {
        // The line may already cross something on its way, in which case it is
        // not loose at all and becomes the connection it depicts.
      }
    },
    onFinishHeldConnection: (end) => heldConnection.finishInOpenSheet(end),
    onAbandonHeldConnection: () => heldConnection.abandon(),
    onDrawRect: (rect) => {
      addAnnotation({
        kind: 'rect',
        ...rect,
        stroke: rectStyle.stroke,
        stroke_width: rectStyle.strokeWidth,
      });
    },
    onDrawModuleRect: (rect) => {
      setPendingModuleRect(rect);
    },
    onPlaceText: (at) => {
      setTextTarget({ id: null, at });
      setTextDraft('');
    },
    onDeleteComponent: props.onDeleteComponent,
    onToggleNoConnect: (pin: string) => { void props.onToggleNoConnect(pin); },
    // A wire drawn to a free-standing label exists because that label is on the
    // sheet: it is how the name attaches to its net, not a connection of its
    // own. So deleting it takes the label off, which is the only thing that can
    // make the line go away — the net keeps every endpoint it had. Without this
    // the key matched no delete path at all and the wire simply would not go.
    onDeleteNetLine: (key: string) => {
      unDrawWire(key);
      props.onDeleteNetLine(key);
    },
    onSelectComponent: props.onSelectComponent,
    onSelectComponents: props.onSelectComponents,
    // Selecting a wire puts down whatever label was selected before it. The two
    // are separate selections but Delete consults the label first, so a label
    // left selected from an earlier click was destroyed by a Delete meant for
    // the wire — the wire survived and the label vanished. Only a real
    // selection clears it: `null` is also passed to deselect, and clearing on
    // that would wipe the label selection a label click had just made.
    onSelectNetLine: (key: string | null) => {
      if (key !== null) {
        sheetSelection.clear();
      }
      props.onSelectNetLine(key);
    },
    onMoveComponent: props.onMoveComponent,
    onMoveModuleInstance: props.onMoveModuleInstance,
  });

  /// Semantic data for a non-pin source — module terminal, free-standing
  /// label, or a label being re-pointed. Its geometry uses the same wire run
  /// returned above.
  const heldConnection = useHeldConnection({
    canEditCircuit: props.canEditCircuit,
    wireStartPin,
    resetWireRun: resetWireInteraction,
    pinPoint: (pin) => {
      const anchor = pinAnchors.find((candidate) => candidate.pin === pin);
      return anchor ? { x: anchor.x, y: anchor.y } : null;
    },
    ensureTerminalPlaced,
    clearLabelPlacement,
    onBeginLayoutChange: props.onBeginLayoutChange,
    reconnectLabel: props.onReconnectLabel,
    beginWireAt,
    closeWireAt,
    finishWireRun,
  });

  const {
    beginInstancePortDrag,
    moveDraggedInstancePort,
    finishDraggedInstancePort,
  } = useInstancePortPlacementDrag({
    canEditLayout: props.canEditLayout,
    labelsSelectable: selectionFilter.labels,
    toolMode,
    rawCanvasPoint,
    instances: hierarchyCanvas.instances,
    labels: hierarchyCanvas.netLabels,
    wires: props.sheetWires,
    onBeginLayoutChange: props.onBeginLayoutChange,
    onSelectPort: (key) => {
      sheetSelection.select(key);
      props.onSelectComponent(null);
      props.onSelectComponents([]);
      props.onSelectNetLine(null);
    },
    stagePlacement: stageLabelPlacement,
  });

  /// Rectangles, notes, and lines that join nothing. A layer of its own: it is
  /// on the drawing and out of the netlist, and nothing in it can change what
  /// the circuit is.
  const annotationTools = useSheetAnnotations({
    canEditLayout: props.canEditLayout,
    layoutEndpoint: props.layoutEndpoint ?? null,
    toolMode,
    gridStepPx,
    rawCanvasPoint,
    textFontSize: textStyle.fontSize,
    onBeginLayoutChange: props.onBeginLayoutChange,
    onTakeSelection: () => {
      sheetSelection.clear();
      props.onSelectComponent(null);
      props.onSelectComponents([]);
      props.onSelectNetLine(null);
    },
  });
  const {
    annotations,
    annotationsRef,
    selectedAnnotationId,
    setSelectedAnnotationId,
    setTextTarget,
    setTextDraft,
    hydrate: hydrateAnnotations,
    adopt: adoptAnnotations,
    addAnnotation,
    deleteSelectedAnnotation,
    moveDraggedAnnotation,
    finishDraggedAnnotation,
    } = annotationTools;

  const {
    keepDrawnRun, applyRectStyle, applyTextStyle,
  } = createSchematicAnnotationCommands(annotationTools, viewPreferences);

  // Loose-annotation contact is a server DTO. SVG paths remain visual only;
  // they never decide whether a pin or label appears electrically attached.
  const annotationConnectedPins = useMemo(
    () => new Set(props.sheetAnnotationContacts.flatMap((contact) => contact.pins)),
    [props.sheetAnnotationContacts],
  );
  const annotationConnectedLabels = useMemo(
    () => new Set(props.sheetAnnotationContacts.flatMap((contact) => contact.label_keys)),
    [props.sheetAnnotationContacts],
  );

  useEffect(() => {
    if (toolMode !== 'wire') {
      heldConnection.abandon();
    }
    // Reaching for a tool is a new intent, and the tool panel shows a selected
    // object in preference to the tool. Keeping the selection would leave the
    // panel editing the last rectangle while the operator is set up to draw the
    // next one.
    setSelectedAnnotationId(null);
  }, [toolMode]);


  // Junctions are connectivity results from the same resolved sheet as the
  // wires. During an in-flight drag, translate junctions whose touching wires
  // all move together and hide split junctions until the server resolves them.
  const netJunctions = useMemo(
    () => liveSheetJunctions({
      junctions: props.sheetJunctions,
      sheetWires: props.sheetWires,
      groupPreview,
      sheetPinAnchors: props.sheetPinAnchors,
      componentPositions,
    }),
    [props.sheetJunctions, props.sheetWires, groupPreview, props.sheetPinAnchors, componentPositions],
  );

  const designCheck = useDesignCheck(projectId);
  const { run: runDesignCheck } = designCheck;

  // Results are a snapshot of the sheet the backend has stored, so re-run them
  // whenever the panel is opened rather than showing a stale list.
  useEffect(() => {
    if (!showDesignCheck) {
      return;
    }
    setActiveDesignIssue(null);
    void runDesignCheck();
  }, [showDesignCheck, runDesignCheck]);

  // Fit once on opening a paper sheet. Leave ongoing drags, pans and
  // cross-probe navigation alone when the live project is refreshed.
  const fittedSheet = useRef('');
  const sheetScope = JSON.stringify([props.projectId, props.activeModuleId]);
  const hasPaper = !!props.project?.schematic.layout?.page;
  useEffect(() => {
    if (!hasPaper || fittedSheet.current === sheetScope) return;
    fittedSheet.current = sheetScope;
    if (!props.focusRequest) window.dispatchEvent(new CustomEvent('air-desktop:zoom', { detail: 'fit' }));
  }, [hasPaper, sheetScope, props.focusRequest]);

  const crossProbeKey = useSchematicFocus(props, componentRenderEntries, setViewport);

  /// Select what an issue is about and bring it into view.
  function focusDesignIssue(issue: DesignCheckIssueDto, index: number) {
    setActiveDesignIssue(index);
    const location = issue.location;
    if (!location) {
      return;
    }

    if (location.net_line_key) {
      props.onSelectComponents([]);
      props.onSelectComponent(null);
      props.onSelectNetLine(location.net_line_key);
    } else if (location.component_id) {
      const entry = componentRenderEntries.find((item) => item.component.id === location.component_id);
      if (entry) {
        props.onSelectNetLine(null);
        props.onSelectComponents([entry.instanceKey]);
        props.onSelectComponent(entry.instanceKey);
      }
    }

    const { x, y } = location;
    if (typeof x === 'number' && typeof y === 'number') {
      setViewport((previous) => ({
        ...previous,
        x: x - previous.width / 2,
        y: y - previous.height / 2,
      }));
    }
  }

  /// Chosen from the library: the part comes out of the dialog and onto the
  /// cursor rather than onto the sheet. Nothing is added to the circuit until
  /// it is dropped, so backing out costs nothing — which is the point, since
  /// where a part sits is most of what a schematic says.
  /// Keep a line the operator drew, as a drawing rather than a connection.
  /// Returns whether it was long enough to be one — a run that never left where
  /// it started is a stray double-click, not a wire.
  const moveToolKey = useKeyBinding('schematic.move');
  const hasMoveSelection = props.selectedComponentIds.length > 0 || selectedWireKeys.length > 0;
  useKeyShortcut({
    enabled: props.canEditLayout
      && !placingSymbol
      && !props.placingModule
      && !isKeyboardMoving
      && (toolMode !== 'move' || hasMoveSelection),
    key: moveToolKey,
    onTrigger: () => {
      if (document.querySelector('[aria-modal="true"]')) return;
      if (!startKeyboardMove()) {
        activateTool('move');
      }
    },
  });
  const wireToolKey = useKeyBinding('schematic.wire');
  useKeyShortcut({
    enabled: props.canEditCircuit && toolMode !== 'wire' && !placingSymbol && !props.placingModule,
    key: wireToolKey,
    onTrigger: () => activateTool('wire'),
  });
  const labelToolKey = useKeyBinding('schematic.label');
  useKeyShortcut({
    enabled: props.canEditCircuit && toolMode !== 'label' && !placingSymbol && !props.placingModule,
    key: labelToolKey,
    onTrigger: () => activateTool('label'),
  });
  const addPartKey = useKeyBinding('schematic.addPart');
  useKeyShortcut({
    enabled: props.canEditCircuit && !props.busy && !placingSymbol && !props.placingModule,
    key: addPartKey,
    onTrigger: () => props.onOpenAddParts(),
  });
  const fitSheetKey = useKeyBinding('schematic.fit');
  useKeyShortcut({
    enabled: true,
    key: fitSheetKey,
    onTrigger: () => window.dispatchEvent(new CustomEvent('air-desktop:zoom', { detail: 'fit' })),
  });
  const noConnectToolKey = useKeyBinding('schematic.noConnectTool');
  useKeyShortcut({
    enabled: props.canEditCircuit && toolMode !== 'noconnect',
    key: noConnectToolKey,
    onTrigger: () => activateTool('noconnect'),
  });
  useKeyShortcut({
    enabled: toolMode !== 'select' && toolMode !== 'wire' && !wireStartPin && !placingSymbol && !props.placingModule && !isKeyboardMoving,
    key: 'Escape',
    onTrigger: () => {
      if (!document.querySelector('[aria-modal="true"]')) activateTool('select');
    },
  });

  const mirrorLabelKey = useKeyBinding('schematic.mirrorLabel');
  useKeyShortcut({
    enabled: selectedFreeLabelKey !== null && props.canEditLayout,
    key: mirrorLabelKey,
    onTrigger: toggleSelectedLabelMirror,
  });


  const dialogs = useSchematicDialogs({ props, hierarchyCanvas, sheetSelection, flushLabels, setViewport });
  const { showSheetSettings, setShowSheetSettings, setUnitTarget, setShowStaleValues } = dialogs;

  /// Which tools click pins. With the select tool a pin click starts a wire,
  /// so it only needs the targets when the circuit may be edited.
  const pinHitTargetsActive = selectionFilter.pins && (
    toolMode === 'wire' || toolMode === 'label' || toolMode === 'hierlabel'
    || toolMode === 'delete' || toolMode === 'noconnect'
    || (toolMode === 'select' && props.canEditCircuit)
  );

  function instanceKeyOfPin(pin: string): string {
    const componentId = pin.split(':')[0];
    return componentRenderEntries.find((entry) => entry.component.id === componentId && entry.layout.pins.some(p=>p.number===pin.slice(componentId.length+1)))?.instanceKey ?? componentId;
  }

  function canvasPoint(event: MouseEvent<SVGElement>): SchematicPoint | null {
    const point = rawCanvasPoint(event);
    if (!point) return null;
    return {
      x: Math.round(point.x / DEFAULT_SCHEMATIC_GRID_SIZE) * DEFAULT_SCHEMATIC_GRID_SIZE,
      y: Math.round(point.y / DEFAULT_SCHEMATIC_GRID_SIZE) * DEFAULT_SCHEMATIC_GRID_SIZE,
    };
  }

  function rawCanvasPoint(event: MouseEvent<SVGElement>): SchematicPoint | null {
    return svgPointAt(canvasRef.current, event.clientX, event.clientY);
  }

  useEffect(() => {
    props.onRegisterDeleteHandler(() => {
      if (sheetSelection.deleteSelection()) {
        // A marquee can hold parts as well as labels: those are the
        // controller's to delete, so hand Delete on to it too.
        return props.selectedComponentIds.length === 0;
      }
      // Not this sheet's to finish — the controller takes the connection off
      // the net — but the drawn line is its own: a wire is an object, so
      // deleting it deletes it rather than leaving a record for whatever next
      // joins the same two pins.
      if (props.selectedNetLineKey) {
        unDrawWire(props.selectedNetLineKey);
      }
      return false;
    });
  });

  const selectionFilterRows: Array<{ key: keyof SchematicSelectionFilter; label: string }> = [
    { key: 'components', label: uiText('部品', 'Components') },
    { key: 'instances', label: uiText('モジュール', 'Module instances') },
    { key: 'labels', label: uiText('ラベル', 'Labels') },
    { key: 'annotations', label: uiText('注記', 'Annotations') },
    { key: 'wires', label: uiText('配線', 'Wires') },
    { key: 'pins', label: uiText('ピン', 'Pins') },
  ];
  const selectionFilterValues = Object.values(selectionFilter);
  const allSelectable = selectionFilterValues.every(Boolean);
  const noneSelectable = selectionFilterValues.every((value) => !value);

  /// File a terminal at where it is currently drawn, if it has never been
  /// placed. A port that has only ever sat on the sheet boundary is drawn as
  /// names written at its pins rather than as wires — reasonable for a terminal
  /// out at the edge, wrong the moment the operator draws a wire to it, which
  /// is a request for that wire and nothing else. Recording the position it
  /// already occupies changes nothing on screen and settles which of the two
  /// drawings this net gets. A terminal that has been placed already keeps the
  /// placement it has.
  async function ensureTerminalPlaced(portId: string, x: number, y: number) {
    await placeIfUnplaced(`module-port:${portId}`, { x, y });
  }

  const {
    beginLabelDrag, beginPortConnection, beginInstancePortConnection, beginNetLabelConnection,
    handleWireClick, addAuthoredWireDetour, removeAuthoredWireSegment, selectWireFromRouteLabel,
  } = createSchematicConnectionInteractions({
    props, toolMode, wireStartPin, wireStartPoint, heldConnection, sheetSelection, selectionFilter,
    onPinMouseClick, resetWireInteraction, clearLabelPlacement, rawCanvasPoint, canvasPoint,
    beginLabelPlacementDrag, resolveWireTarget, closeWireAt, beginWireAt, selectNetLine, setLabelTarget,
    setLabelDraft, commitHierLabelPlacement,
    canStartGroupDrag: (labelKey) => (
      sheetSelection.isSelected(labelKey)
      && (props.selectedComponentIds.length > 0 || selectedWireKeys.length > 0 || sheetSelection.selectedLabelKeys.length > 1)
    ),
    onStartGroupDrag: (event) => onStartDrag(null, event),
  });

  return (
    <section className="schematic-panel">
      {smartOpen && <SmartLayout key={props.projectId} {...props} close={()=>setSmartOpen(false)} />}
      <SchematicEditDialogs
        dialogs={dialogs}
        placementTools={placementTools}
        annotationTools={annotationTools}
        viewPreferences={viewPreferences}
        page={page}
        applyPage={applyPage}
        schematicZoom={schematicZoom}
        renameLabel={renameLabel}
        onResizeModuleInstance={(instanceId, x, y, size) => {
          props.onBeginComponentDrag();
          props.onMoveModuleInstance(instanceId, x, y, size);
          props.onEndComponentDrag();
        }}
        activateTool={activateTool}
        activeModuleId={props.activeModuleId}
        availableFootprints={props.availableFootprints}
        busy={props.busy}
        canEditCircuit={props.canEditCircuit}
        canEditLayout={props.canEditLayout}
        onApplyStaleValueFixes={props.onApplyStaleValueFixes}
        onRenameModule={props.onRenameModule}
        onUpdateModulePort={props.onUpdateModulePort}
        onUpdateComponentProperties={props.onUpdateComponentProperties}
        projectId={props.projectId}
        staleValueFixes={props.staleValueFixes}
      />
      <div className="schematic-layout">
        <EditorToolbar label={uiText('回路図コマンド', 'Schematic toolbar')}>
          <ToolbarGroup>
            <ModuleSwitcher
              key={props.projectId}
              projectId={props.projectId}
              project={props.project}
              flush={props.onFlushForSymbolUnits}
              canEditLayout={props.canEditLayout}
              dock={sheetDock}
              hierarchy={props.hierarchy}
              activeModuleId={props.activeModuleId}
              canEditCircuit={props.canEditCircuit}
              busy={props.busy}
              onSelectModule={props.onSelectModule}
              onRemoveModule={props.onRemoveModule}
            />
          </ToolbarGroup>
          <ToolbarGroup compact>
            <ToolbarButton label={uiText('回路図を整理','Organize schematic')} icon={toolbarIcons.module}
              title={uiText('配置の比較と信号グループの確認','Compare layouts and inspect interfaces')}
              disabled={props.busy || !props.project} onClick={()=>setSmartOpen(true)} />
            <ToolbarButton label={uiText('ユニット分割', 'Split units')} title={uiText('選択した部品のライブラリーユニットを定義・配置', 'Define and place units of the selected part')}
              icon={toolbarIcons.module}
              disabled={props.busy || !props.canEditCircuit || !props.selectedComponentId || !props.project?.schematic.components.some(c=>c.id===physicalComponentId(props.selectedComponentId!))}
              onClick={()=>{if(props.selectedComponentId)setUnitTarget(physicalComponentId(props.selectedComponentId));}} />
          </ToolbarGroup>
          <ToolbarGroup label={uiText('編集履歴', 'History')}>
            <ToolbarButton iconOnly label={uiText('元に戻す', 'Undo')} title={uiText('元に戻す（Ctrl/Cmd+Z）', 'Undo (Ctrl/Cmd+Z)')} icon={toolbarIcons.undo} onClick={props.onUndo} />
            <ToolbarButton iconOnly label={uiText('やり直す', 'Redo')} title={uiText('やり直す（Ctrl+Y / Ctrl/Cmd+Shift+Z）', 'Redo (Ctrl+Y / Ctrl/Cmd+Shift+Z)')} icon={toolbarIcons.redo} onClick={props.onRedo} />
          </ToolbarGroup>
          <ToolbarGroup compact>
            <ToolbarButton
              label={uiText('シート設定', 'Sheet')}
              title={uiText('表示言語・用紙サイズ・グリッド・色合い', 'Display language, page size, grid and colors')}
              icon={toolbarIcons.sheet}
              active={showSheetSettings}
              onClick={() => setShowSheetSettings((previous) => !previous)}
            >
              <span className="editor-toolbar-note">
                {page ? page.name : uiText('無限', 'Infinite')} · {Math.round(gridStepMil)} mil
              </span>
            </ToolbarButton>
          </ToolbarGroup>
          <ToolbarGroup>
            <ToolbarButton
              label={uiText('設計チェック', 'Check')}
              title={uiText('デザインチェック（ERC）', 'Electrical rules check (ERC)')}
              icon={toolbarIcons.check}
              active={showDesignCheck}
              onClick={() => {
                setShowDesignCheck((previous) => !previous);
                setShowSimulation(false);
              }}
            >
              {designCheck.hasRun ? (
                <span className="editor-toolbar-badges">
                  {designCheck.counts.errors > 0 ? (
                    <span className="schematic-check-count schematic-check-count-error">
                      {designCheck.counts.errors}
                    </span>
                  ) : null}
                  {designCheck.counts.warnings > 0 ? (
                    <span className="schematic-check-count schematic-check-count-warning">
                      {designCheck.counts.warnings}
                    </span>
                  ) : null}
                  {designCheck.counts.errors === 0 && designCheck.counts.warnings === 0 ? (
                    <span className="schematic-check-count schematic-check-count-clean">OK</span>
                  ) : null}
                </span>
              ) : null}
            </ToolbarButton>
          </ToolbarGroup>
          <ToolbarGroup>
            <ToolbarButton
              label={uiText('シミュレーション', 'Simulate')}
              title={uiText('回路シミュレーション(SPICE)', 'Circuit simulation (SPICE)')}
              icon={toolbarIcons.waveform}
              active={showSimulation}
              onClick={() => {
                setShowSimulation((previous) => !previous);
                setShowDesignCheck(false);
              }}
            />
            <ToolbarButton label={uiText('フットプリント', 'Footprints')} title={uiText('フットプリントの割り当て', 'Assign footprints')} icon={toolbarIcons.footprint} onClick={footprintMap.openOverlay} />
            {props.canEditCircuit && props.staleValueFixes.length > 0 ? (
              <ToolbarButton
                label={uiText('部品値', 'Values')}
                title={uiText('ライブラリIDのままの Value を整理', 'Review values that still use a library ID')}
                icon={toolbarIcons.tag}
                onClick={() => setShowStaleValues(true)}
              >
                <span className="editor-toolbar-badges">
                  <span className="schematic-check-count schematic-check-count-warning">{props.staleValueFixes.length}</span>
                </span>
              </ToolbarButton>
            ) : null}
          </ToolbarGroup>
        </EditorToolbar>
        <div className="schematic-content">
        <div className="sheet-dock project-light" ref={setSheetDock} />
        <div className="schematic-stage">
          <SchematicToolPalette
            toolMode={toolMode}
            hierLabelPromptOpen={hierLabelPromptOpen}
            canEditCircuit={props.canEditCircuit}
            canEditLayout={props.canEditLayout}
            busy={props.busy}
            insideModule={insideModule}
            showSelectionFilter={showSelectionFilter}
            onActivateTool={activateTool}
            onOpenHierarchicalLabel={() => {
              setPlacingHierLabelName(null);
              setHierLabelDraft('');
              setHierLabelPromptOpen(true);
            }}
            onOpenAddParts={props.onOpenAddParts}
            onToggleSelectionFilter={() => setShowSelectionFilter((previous) => !previous)}
            onFitView={() => window.dispatchEvent(new CustomEvent('air-desktop:zoom', { detail: 'fit' }))}
          />

          <ToolSettingsPanel
            toolMode={toolMode}
            canEdit={props.canEditLayout}
            selectedAnnotation={selectedAnnotationId ? annotations[selectedAnnotationId] ?? null : null}
            rectStyle={rectStyle}
            textStyle={textStyle}
            onSetRectStyle={applyRectStyle}
            onSetTextStyle={applyTextStyle}
            selectedLabel={selectedFreeLabelKey
              ? { name: netLabelName(selectedFreeLabelKey) ?? '', mirrored: labelMirrors.has(selectedFreeLabelKey) }
              : null}
            canEditLabel={props.canEditLayout}
            onToggleLabelMirror={toggleSelectedLabelMirror}
          />

          {/*
              The chosen tint reaches the drawing as custom properties rather than
              as props threaded through every shape: the sheet's colours are set
              in one stylesheet, so one variable per colour is all the wiring the
              rules need.
          */}
          <div
            className="canvas-wrap schematic-canvas-full"
            style={{
              '--schematic-sheet-bg': sheetColors.background,
              '--schematic-grid': sheetColors.grid,
              '--schematic-wire': sheetColors.wire,
            } as CSSProperties}
          >
            <svg
              ref={canvasRef}
              className="cad-canvas"
              style={isKeyboardMoving ? { cursor: 'move' } : undefined}
              viewBox={`${viewport.x} ${viewport.y} ${viewport.width} ${viewport.height}`}
              role="img"
              aria-label={labelText('schematicCanvas')}
              onContextMenu={(event) => {
                if (isKeyboardMoving) {
                  event.preventDefault();
                }
              }}
              onWheel={onSchematicWheel}
              onClickCapture={(event) => {
                if (consumeGroupClick()) {
                  event.stopPropagation();
                } else if (!event.shiftKey && (event.target as Element).closest('.comp-box, .module-instance-symbol, [data-route-key], .schematic-annotation')) {
                  clearWireGroup();
                }
              }}
              onClick={(event) => {
                // The click that ends a selection box would otherwise clear
                // what the box just caught: press and release both land on the
                // canvas, so the browser reports a click on it either way.
                // A Shift-click on empty sheet adds nothing and drops nothing.
                if (consumeMarqueeGesture() || consumeRouteDragGesture() || event.shiftKey) {
                  return;
                }
                props.onSelectComponent(null);
                props.onSelectComponents([]);
                props.onSelectNetLine(null);
                sheetSelection.clear();
                clearWireGroup();
                setSelectedAnnotationId(null);
              }}
              // A part or a module block in hand is dropped by the press,
              // whatever tool is selected and whatever the press lands on — it
              // has to land before anything else can be done. Hence the capture
              // phase: dropped onto an existing symbol, the symbol's own
              // handler would start dragging *it* and stop the press from ever
              // reaching the canvas, leaving the part stuck to the cursor with
              // nothing placed.
              onMouseDownCapture={(event) => {
                if (isKeyboardMoving) {
                  if (event.button === 0) {
                    event.preventDefault();
                    event.stopPropagation();
                    commitKeyboardMove();
                  } else if (event.button === 2) {
                    event.preventDefault();
                    event.stopPropagation();
                    cancelKeyboardMove();
                  }
                  return;
                }
                if (event.button !== 0) {
                  return;
                }
                const inHand = placingSymbol ? 'symbol' : props.placingModule ? 'module' : null;
                if (!inHand) {
                  const target = event.target as Element;
                  const key = target.closest('[data-route-key]')?.getAttribute('data-route-key');
                  const loose = target.closest('[data-loose-wire]')?.getAttribute('data-loose-wire');
                  const selected = (key && selectionFilter.wires && selectedWireKeys.includes(`wire:${key}`))
                    || (loose && selectionFilter.annotations && selectedWireKeys.includes(`loose:${loose}`));
                  if (selected && !event.shiftKey) {
                    onStartDrag(null, event);
                  }
                  return;
                }
                const point = canvasPoint(event);
                if (!point) {
                  return;
                }
                event.preventDefault();
                event.stopPropagation();
                if (inHand === 'symbol') {
                  dropSymbolInHand(point);
                } else {
                  dropModuleInHand(point);
                }
              }}
              onMouseDown={(event) => {
                if (beginPan(event)) {
                  return;
                }
                onCanvasMouseDown(event);
              }}
              onMouseMove={(event) => {
                if (updatePan(event)) {
                  return;
                }
                onDragMove(event);
                moveDraggedLabel(event);
                moveDraggedInstancePort(event);
                moveDraggedAnnotation(event);
              }}
              onMouseUp={(event) => {
                if (event.button === 1) {
                  event.preventDefault();
                  endPan();
                  return;
                }
                onCanvasMouseUp(event);
                finishDraggedLabel();
                finishDraggedInstancePort();
                finishDraggedAnnotation();
              }}
              onMouseLeave={() => {
                endPan();
                onCanvasMouseLeave();
                finishDraggedLabel();
                finishDraggedInstancePort();
                finishDraggedAnnotation();
              }}
            >
              <SchematicCanvasBackground project={props.project}
                viewport={viewport}
                page={page}
                gridStepPx={gridStepPx}
                sheetColors={sheetColors}
              />

              <SchematicWires
                selectedWireKeys={selectionFilter.wires ? selectedWireKeys : []}
                netRoutes={netRoutes}
                labelPositions={liveLabelPositions}
                toolMode={toolMode}
                selectionFilter={selectionFilter}
                sheetSelection={sheetSelection}
                onRouteHandleMouseDown={onRouteHandleMouseDown}
                trackWireNameAtCursor={trackWireNameAtCursor}
                clearWireNameAtCursor={clearWireNameAtCursor}
                handleWireClick={handleWireClick}
                addAuthoredWireDetour={addAuthoredWireDetour}
                beginLabelDrag={beginLabelDrag}
                selectWireFromRouteLabel={selectWireFromRouteLabel}
                selectedNetLineKey={props.selectedNetLineKey}
                canEditCircuit={props.canEditCircuit}
                onDeleteNetLine={props.onDeleteNetLine}
              />

              <SchematicGesturePreview
                toolMode={toolMode}
                wireStartPoint={wireStartPoint}
                wireCursor={wireCursor}
                wirePreviewPoints={wirePreviewPoints}
                wireSnapPin={wireSnapPin}
                selectionBox={selectionBox}
                heldConnection={heldConnection}
                hierarchyCanvas={hierarchyCanvas}
                pinAnchors={pinAnchors}
              />

              <SchematicSymbols
                componentPositions={componentPositions}
                componentRotations={props.componentRotations}
                selectedComponentIds={props.selectedComponentIds}
                selectedComponentId={props.selectedComponentId}
                selectedPins={props.selectedPins}
                onDeleteComponent={props.onDeleteComponent}
                onSelectNetLine={props.onSelectNetLine}
                onSelectComponents={props.onSelectComponents}
                onSelectComponent={props.onSelectComponent}
                componentRenderEntries={componentRenderEntries}
                toolMode={toolMode}
                dragState={dragState}
                selectionFilter={selectionFilter}
                sheetSelection={sheetSelection}
                onStartDrag={onStartDrag}
                wireStartPin={wireStartPin}
                noConnectPins={noConnectPins}
                connectedPins={connectedPins}
                annotationConnectedPins={annotationConnectedPins}
                crossProbeKey={crossProbeKey}
              />

              <SchematicModuleInstances
                selectedComponentIds={props.selectedComponentIds}
                onSelectComponents={props.onSelectComponents}
                onSelectComponent={props.onSelectComponent}
                onDeleteComponent={props.onDeleteComponent}
                onSelectNetLine={props.onSelectNetLine}
                activeModule={props.activeModule}
                onSelectModule={props.onSelectModule}
                instances={hierarchyCanvas.instances}
                toolMode={toolMode}
                dragState={dragState}
                onStartDrag={onStartDrag}
                selectionFilter={selectionFilter}
                sheetSelection={sheetSelection}
                beginInstancePortConnection={beginInstancePortConnection}
                beginInstancePortDrag={beginInstancePortDrag}
              />

              <SchematicLabels
                beginInstancePortDrag={beginInstancePortDrag}
                hierarchyCanvas={hierarchyCanvas}
                sheetSelection={sheetSelection}
                heldConnection={heldConnection}
                selectionFilter={selectionFilter}
                toolMode={toolMode}
                annotationConnectedLabels={annotationConnectedLabels}
                labelMirrors={labelMirrors}
                netLabelIsConnected={netLabelIsConnected}
                beginLabelDrag={beginLabelDrag}
                beginPortConnection={beginPortConnection}
                beginNetLabelConnection={beginNetLabelConnection}
                removeNetLabel={removeNetLabel}
                labelPositions={liveLabelPositions}
                onSelectComponent={props.onSelectComponent}
                onSelectComponents={props.onSelectComponents}
                onSelectNetLine={props.onSelectNetLine}
                sheetLabels={props.sheetLabels}
              />

              <SchematicAnnotations
                selectedWireKeys={selectedWireKeys}
                wireOrigins={groupPreview?.loose_wire_origins}
                annotationTools={annotationTools}
                selectionFilter={selectionFilter}
                toolMode={toolMode}
                rawCanvasPoint={rawCanvasPoint}
                canEditLayout={props.canEditLayout}
              />

              <SchematicPlacementPreview
                toolMode={toolMode}
                placingSymbol={placingSymbol}
                placingHierLabelName={placingHierLabelName}
                snapCursorPoint={snapCursorPoint}
                rectDraft={rectDraft}
                placingModule={props.placingModule}
                symbolGraphics={props.symbolGraphics}
              />

              <SchematicJunctions netJunctions={netJunctions} />

              {operatingPoint ? (
                <OperatingPointOverlay
                  netRoutes={netRoutes}
                  labels={[
                    ...hierarchyCanvas.labels.map((label) => ({ net: label.name, x: label.x, y: label.y, anchor: label.anchor })),
                    ...hierarchyCanvas.netLabels.map((label) => ({ net: label.net, x: label.x, y: label.y })),
                  ]}
                  voltages={operatingPoint}
                  stale={simulation.stale}
                />
              ) : null}

              <SchematicWireHandles
                netRoutes={netRoutes}
                onAuthoredSegmentHandleMouseDown={onAuthoredSegmentHandleMouseDown}
                handleWireClick={handleWireClick}
                removeAuthoredWireSegment={removeAuthoredWireSegment}
                selectedNetLineKey={props.selectedNetLineKey}
                canEditCircuit={props.canEditCircuit}
              />

              <SchematicInteractionOverlay
                netRoutes={netRoutes}
                toolMode={toolMode}
                onPinMouseClick={onPinMouseClick}
                sheetSelection={sheetSelection}
                pinHitTargetsActive={pinHitTargetsActive}
                pinAnchors={pinAnchors}
                instanceKeyOfPin={instanceKeyOfPin}
                wireNameAtCursor={wireNameAtCursor}
                selectedNetLineKey={props.selectedNetLineKey}
              />

              <SchematicSnapCursor toolMode={toolMode} snapCursorPoint={snapCursorPoint} />

            </svg>

            {showSelectionFilter ? (
              <div className="schematic-select-filter" role="group" aria-label={labelText('schematicSelectionFilter')}>
                <span className="pcb-select-filter-title">{uiText('選択フィルター', 'Selection Filter')}</span>
                <label className="pcb-select-filter-row pcb-select-filter-all">
                  <input
                    type="checkbox"
                    checked={allSelectable}
                    ref={(element) => {
                      if (element) element.indeterminate = !allSelectable && !noneSelectable;
                    }}
                    onChange={(event) => {
                      const value = event.target.checked;
                      setSelectionFilter({ components: value, instances: value, labels: value, annotations: value, wires: value, pins: value });
                    }}
                  />
                  <span>{uiText('すべて', 'All')}</span>
                </label>
                {selectionFilterRows.map((row) => (
                  <label key={row.key} className="pcb-select-filter-row">
                    <input
                      type="checkbox"
                      checked={selectionFilter[row.key]}
                      onChange={() => setSelectionFilter((previous) => ({ ...previous, [row.key]: !previous[row.key] }))}
                    />
                    <span>{row.label}</span>
                  </label>
                ))}
              </div>
            ) : null}
          </div>

          <DesignCheckPanel
            open={showDesignCheck}
            issues={designCheck.issues}
            counts={designCheck.counts}
            running={designCheck.running}
            hasRun={designCheck.hasRun}
            error={designCheck.error}
            severityFilter={designCheckSeverity}
            activeIndex={activeDesignIssue}
            onSetSeverityFilter={setDesignCheckSeverity}
            onSelectIssue={focusDesignIssue}
            onRerun={() => void runDesignCheck()}
            onClose={() => setShowDesignCheck(false)}
          />

          <SimulationPanel
            open={showSimulation}
            canEdit={props.canEditCircuit}
            simulation={simulation}
            onClose={() => setShowSimulation(false)}
            onFocusComponent={props.onShowComponentPath
              ? (path) => props.onShowComponentPath?.(path, '')
              : undefined}
          />

          <CreateModuleModal
            open={pendingModuleRect !== null}
            rect={pendingModuleRect}
            defaultRefdes={nextModuleRefdes}
            busy={props.busy}
            onConfirm={async ({ name, refdes, openAfterCreate }) => {
              if (!pendingModuleRect) return;
              const moduleId = `module-${Date.now().toString(36)}`;
              const placed = await props.onPlaceModuleInstance(
                {
                  moduleId,
                  moduleName: name,
                  description: null,
                  instanceId: `inst-${moduleId}`,
                  refdes,
                },
                pendingModuleRect,
                { openAfterCreate },
              );
              if (placed !== false) {
                setPendingModuleRect(null);
                activateTool('select');
              }
            }}
            onClose={() => setPendingModuleRect(null)}
          />

        </div>
        </div>
      </div>

      <SchematicLibraryDialogs
        footprintMap={footprintMap}
        takeSymbolInHand={takeSymbolInHand}
        availableFootprints={props.availableFootprints}
        availableSymbols={props.availableSymbols}
        busy={props.busy}
        onCloseAddParts={props.onCloseAddParts}
        onSearchKicadFootprints={props.onSearchKicadFootprints}
        onSearchSymbols={props.onSearchSymbols}
        showAddPartsOverlay={props.showAddPartsOverlay}
        symbolIndex={props.symbolIndex}
        symbolIndexState={props.symbolIndexState}
      />
    </section>
  );
}
