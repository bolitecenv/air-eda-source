import { useNeckRepair } from './PcbNeckRepair';
import { usePcbPlacementRepair } from './placement/usePcbPlacementRepair';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useText } from '../common/language';
import { snapToGrid } from '../common/canvas';
import {
  buildPolylineSegments,
  resolvePolylineRoutingClick
} from '../common/routing';
import type { BoardDto } from './boardSync';
import {
  getFootprintGeometry,
  transformedFootprintAabb
} from './footprints';
import { resolveEffectiveRouteMode } from './pcbGeometry';
import { isBackSidePart } from './pcbHelpers';
import { pickSelectedSegmentEndpoint, resolveMoveTraceDragGroup } from './dragConnectedTrace';
import { createPcbSelectionCommands } from './pcbSelectionCommands';
import type {
  DrcIssue,
  PcbControllerParams,
  PcbLayerId,
  PcbNetSetting,
  PcbPart,
  PcbProjectInput,
  PcbSelected,
  PcbSelectionFilterKind
} from './types';
import { copperStackup, isCopperLayer, layerLongLabel } from './types';
import { usePcbAutoRoute } from './routing/usePcbAutoRoute';
import { usePcbBoardState } from './usePcbBoardState';
import { usePcbConnectivityGeometry, type NetAnchor } from './usePcbConnectivityGeometry';
import { usePcbDesignRules } from './usePcbDesignRules';
import { usePcbEditorPreferences } from './usePcbEditorPreferences';
import { usePcbFootprintGeometry } from './usePcbFootprintGeometry';
import { usePcbHistory } from './usePcbHistory';
import { usePcbLengthMatching } from './routing/usePcbLengthMatching';
import { usePcbLengthTuning } from './routing/usePcbLengthTuning';
import { usePcbOutlineTool } from './usePcbOutlineTool';
import { sBend, type Handles } from './routing/BezierHandles';
import { pickRouteStart, usePcbRouteInteraction } from './routing/usePcbRouteInteraction';
import { usePcbRoutingGestures } from './routing/usePcbRoutingGestures';
import { usePcbSchematicSync } from './usePcbSchematicSync';
import { usePcbSelectionDetails } from './usePcbSelectionDetails';
import { usePcbSelectionInteraction } from './usePcbSelectionInteraction';
import { usePcbTextTool } from './usePcbTextTool';
import { hitTestBoardOutline } from './boardOutline';
import { pickZone, usePcbZoneTool } from './usePcbZoneTool';
import { VIA_DISPLAY_DEFAULTS, isViaShown, loadViaDisplay, type ViaDisplaySettings } from './viaDisplay';
import { useUnconnectedCopper } from './routing/useUnconnectedCopper';

const PART_SIDES_KEY = 'air-eda:pcb:part-sides';
const VIA_DISPLAY_KEY = 'air-eda:pcb:via-display';
/// Screen-pixel tolerance around a zone outline for picking the zone.
const ZONE_PICK_SLACK_PX = 5;
/// Screen-pixel tolerance around a board outline edge or vertex for picking/dragging.
const OUTLINE_PICK_SLACK_PX = 8;

export function usePcbController({ projectId, project, libraryParts, setProject, autoSyncEnabled = true }: PcbControllerParams) {
  const uiText = useText();
  const {
    hydrated,
    layers,
    setLayers,
    layerCount,
    setLayerCount,
    activeLayer,
    setActiveLayer,
    activeTool,
    setActiveTool,
    routeMode,
    setRouteMode,
    traceWidth,
    setTraceWidth,
    viaDiameter,
    setViaDiameter,
    viaDrill,
    setViaDrill,
    gridSize,
    setGridSize,
    snapGridOverride,
    setSnapGridOverride,
    gridSnapEnabled,
    setGridSnapEnabled,
    gridVisible,
    setGridVisible,
    autoViaEnabled,
    setAutoViaEnabled,
    pourEntryMarkers,
    setPourEntryMarkers,
    solidActivePours,
    setSolidActivePours,
    selectionFilter,
    setSelectionFilter,
  } = usePcbEditorPreferences(projectId);
  const designRules = usePcbDesignRules(projectId);
  const [pendingDrawStart, setPendingDrawStart] = useState<{ x: number; y: number } | null>(null);
  const [drawChainStart, setDrawChainStart] = useState<{ x: number; y: number } | null>(null);
  const [cursor, setCursor] = useState<{ x: number; y: number } | null>(null);
  // Move mode draws its cursor directly. Keep the last position for
  // keyboard tool changes without scheduling a render per mouse event.
  const lastPointer = useRef<typeof cursor>(null);
  useLayoutEffect(() => {
    if (activeTool !== 'move') setCursor(lastPointer.current);
  }, [activeTool]);
  const [status, setStatus] = useState('PCB editor ready');
  const [drcIssues, setDrcIssues] = useState<DrcIssue[]>([]);
  const [drcHasRun, setDrcHasRun] = useState(false);
  // The routing gesture is initialized before the current server-derived
  // anchors are calculated below. Keep its callback identity stable so a
  // preview response render does not schedule the same request again.
  const nearestAnchorRef = useRef<(x: number, y: number, radius?: number) => NetAnchor | null>(() => null);
  const findNearestAnchor = useCallback(
    (x: number, y: number, radius?: number) => nearestAnchorRef.current(x, y, radius),
    [],
  );

  function clearDrcResults() {
    setDrcIssues([]);
    setDrcHasRun(false);
  }

  const boardState = usePcbBoardState({
    projectId,
    project,
    hydrated,
    layerCount,
    setLayerCount,
    clearDrcResults,
    setStatus,
  });
  const {
    parts,
    setParts,
    traces,
    setTraces,
    drawings,
    setDrawings,
    texts,
    setTexts,
    vias,
    setVias,
    zones,
    unfilledZones,
    netSettings,
    setNetSettings,
    applyServerBoard,
    mergeServerBoardParts,
    translateSelectedItem,
    moveSegmentEndpoint,
    loadFromProjectBoard,
    persistCurrentBoard,
    flushPendingWrite,
    saveToProjectBoard,
    boardRevision,
    serverBoardPartCount,
    connection,
    boardPads,
    pourRender,
    pourEntries,
    silkRender,
    silkRenderLive,
    copperGraphicsLive,
    maskRender,
    boardOutline,
    outlinePath,
  } = boardState;
  const soldermaskExpansion =
    boardState.serverBoard?.soldermask_expansion ?? project?.board?.soldermask_expansion ?? 0.5;
  const setSoldermaskExpansion = async (expansion: number) => {
    await flushPendingWrite();
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/changesets`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          id: `soldermask-${Date.now()}`,
          author: 'pcb-editor',
          rationale: 'Update board solder mask expansion',
          created_at: new Date().toISOString(),
          operations: [{ op: 'set_board_soldermask_expansion', expansion }],
        }),
      });
      if (!response.ok) {
        const body = await response.text().catch(() => '');
        let message = `HTTP ${response.status}`;
        try {
          const parsed = JSON.parse(body) as { error?: string };
          if (parsed.error) message = parsed.error;
        } catch {
          if (body) message = body;
        }
        setStatus(uiText(`ソルダーマスク拡張の更新に失敗しました: ${message}`, `Failed to update solder mask expansion: ${message}`));
        return;
      }
      const data = (await response.json()) as { project?: PcbProjectInput };
      if (data.project) {
        setProject?.(data.project);
        applyServerBoard(
          data.project.board ?? {},
          uiText(
            `ソルダーマスク拡張を ${(expansion / 10).toFixed(2)} mm に更新しました`,
            `Updated solder mask expansion to ${(expansion / 10).toFixed(2)} mm`,
          ),
          false,
        );
      }
    } catch (error) {
      setStatus(uiText(
        `ソルダーマスク拡張の更新に失敗しました: ${error instanceof Error ? error.message : String(error)}`,
        `Failed to update solder mask expansion: ${error instanceof Error ? error.message : String(error)}`,
      ));
    }
  };
  const outlineTool = usePcbOutlineTool({
    projectId,
    enabled: activeTool === 'outline',
    savedOutline: project?.board?.outline,
    flush: flushPendingWrite,
    onApplied: (next) => {
      setProject?.(next);
      applyServerBoard(next.board ?? {}, uiText('基板外形を更新しました', 'Updated board outline'), false);
    },
    setStatus,
  });
  const {
    cancelLengthMatching,
    matchLengths,
    lengthMatchBusy,
    lengthMatchNets,
    setLengthMatchNets,
    lengthMatchTarget,
    setLengthMatchTarget,
    lengthMatchTolerance,
    setLengthMatchTolerance,
    lengthMatchResult,
    diffPairs,
    setDiffPairs,
    diffPairManual,
    setDiffPairManual,
    diffPairOffset,
    setDiffPairOffset,
    diffPairTolerance,
    setDiffPairTolerance,
    diffPairBusy,
    diffPairResult,
    detectDiffPairs,
    matchDiffPairs,
  } = usePcbLengthMatching({
    projectId,
    routingRevision: boardRevision,
    persistCurrentBoard,
    applyServerBoard,
    setStatus,
  });
  const unroutedNets = useMemo(
    () => connection.netProgress.filter((n) => n.required_segments > n.connected_segments).map((n) => n.net_name),
    [connection.netProgress],
  );
  const {
    autoPlace,
    autoRoute,
    cancelAutoRoute,
    autoRouteMode,
    setAutoRouteMode,
    autoRouteMultiLayer,
    setAutoRouteMultiLayer,
    autoRouteOptimize,
    setAutoRouteOptimize,
    autoRouteUnroutedOnly,
    setAutoRouteUnroutedOnly,
    autoRouteTrials,
    setAutoRouteTrials,
    autoRouteRunning,
    autoRouteProgress,
    autoRoutePartial,
    autoRouteActiveNets,
    lengthTarget,
    setLengthTarget,
    lengthTargetNets,
    setLengthTargetNets,
  } = usePcbAutoRoute({
    projectId,
    project,
    traces,
    unroutedNets,
    activeLayer,
    persistCurrentBoard,
    applyServerBoard,
    setStatus,
  });

  /// Mark the start of an edit: the DRC result no longer describes the board,
  /// and the editor has diverged from what the server holds until the debounced
  /// board push lands.
  const { pushHistory, undo, redo } = usePcbHistory({
    projectId,
    setProject,
    markDirty: boardState.markDirty,
    flushPendingWrite,
    revertUnsavedBoard: boardState.revertUnsavedBoard,
    applyServerBoard,
    setStatus,
  });

  const effectiveGridSize = snapGridOverride ?? gridSize;

  const [curveMode, setCurveMode] = useState<'arc' | 'rounded' | 'bezier' | null>(null);
  // Curve gestures already snap in pointerPoint. A second grid pass would
  // move off-grid copper endpoints away from the preview and commit.
  const snappedCursor = useMemo(
    () => activeTool === 'route' && curveMode ? cursor :
      cursor
        ? {
            x: gridSnapEnabled ? snapToGrid(cursor.x, effectiveGridSize) : cursor.x,
            y: gridSnapEnabled ? snapToGrid(cursor.y, effectiveGridSize) : cursor.y,
          }
        : null,
    [cursor, effectiveGridSize, gridSnapEnabled, activeTool, curveMode],
  );

  const visibleLayers = useMemo(
    () => new Set(layers.filter((layer) => layer.visible).map((layer) => layer.id)),
    [layers],
  );
  // Any copper layer is visible (vias are drawn when at least one copper layer
  // is shown, and are selectable then too).
  const copperVisible = useMemo(
    () => layers.some((layer) => layer.visible && isCopperLayer(layer.id)),
    [layers],
  );
  // Which sides' parts are drawn (and pickable), KiCad's Footprints
  // Front/Back. A viewer preference, kept per browser.
  const [partSides, setPartSides] = useState<{ front: boolean; back: boolean }>(() => {
    try {
      const stored = JSON.parse(localStorage.getItem(PART_SIDES_KEY) ?? '{}') as Partial<{ front: boolean; back: boolean }>;
      return { front: stored.front !== false, back: stored.back !== false };
    } catch {
      return { front: true, back: true };
    }
  });
  useEffect(() => {
    try {
      localStorage.setItem(PART_SIDES_KEY, JSON.stringify(partSides));
    } catch {
      // Storage blocked: the choice lasts for this session.
    }
  }, [partSides]);
  const togglePartSide = (side: 'front' | 'back') =>
    setPartSides((previous) => ({ ...previous, [side]: !previous[side] }));
  const isPartShown = (part: PcbPart) => (isBackSidePart(part) ? partSides.back : partSides.front);
  // Which via kinds are drawn, and whether vias off the working layer dim.
  // A viewer preference, kept per browser like the part sides.
  const [viaDisplay, setViaDisplay] = useState<ViaDisplaySettings>(() => {
    try {
      return loadViaDisplay(localStorage.getItem(VIA_DISPLAY_KEY));
    } catch {
      return VIA_DISPLAY_DEFAULTS;
    }
  });
  useEffect(() => {
    try {
      localStorage.setItem(VIA_DISPLAY_KEY, JSON.stringify(viaDisplay));
    } catch {
      // Storage blocked: the choice lasts for this session.
    }
  }, [viaDisplay]);
  // The vias drawn and pickable: their kind is shown and they reach a
  // visible copper layer. A microvia between two hidden inner layers is gone.
  const shownVias = useMemo(
    () => vias.filter((via) => isViaShown(via, visibleLayers, viaDisplay)),
    [vias, visibleLayers, viaDisplay],
  );

  const {
    selected,
    selectedPartIds,
    selectedItems,
    selectionBox,
    clearSelection,
    clearPrimarySelection,
    selectOnly,
    retainSelectedPart,
    beginPointerSelection,
    hitTest: hitTestSelection,
    beginSegmentEndpointDrag,
    selectItems,
    movePointerSelection,
    finishPointerSelection,
    cancelPointerSelection,
  } = usePcbSelectionInteraction({
    parts,
    traces,
    drawings,
    texts,
    vias: shownVias,
    visibleLayers,
    activeLayer,
    copperVisible,
    selectionFilter,
    partBounds: partWorldBounds,
    isPartShown,
    markDirty: boardState.markDirty,
    finishBoardGesture: boardState.finishBoardGesture,
    translateSelectedItem,
    moveSegmentEndpoint,
    onLockedPartDrag: (lockedParts) => {
      const names = lockedParts.map((part) => part.refdes).join(', ');
      setStatus(uiText(
        `${names} はロック中のため移動できません（右パネルでロック解除できます）`,
        `${names} is locked and cannot be moved (unlock in the right panel)`,
      ));
    },
  });
  const textTool = usePcbTextTool({
    projectId, activeTool, setActiveTool, activeLayer, setActiveLayer, texts, selected, setTexts, selectOnly,
    markDirty: boardState.markDirty,
    showLayer: (id) => setLayers(all => all.some(layer => layer.id === id && !layer.visible)
      ? all.map(layer => layer.id === id ? { ...layer, visible: true } : layer) : all),
  });
  const {
    beginLengthTune,
    updateLengthTune,
    finishLengthTune,
    clearLengthTune,
    meander, setMeander,
    lengthTuneTarget,
    setLengthTuneTarget,
    lengthTuneTolerance,
    setLengthTuneTolerance,
    tuneRun,
    tunePreview,
    tuneHud,
  } = usePcbLengthTuning({
    routingRevision: boardRevision,
    projectId,
    flushPendingWrite,
    applyServerBoard,
    clearSelection,
    setStatus,
  });
  const routingRevision = useMemo(() => ({}), [
    project, boardState.boardRevision, parts, traces, vias, netSettings, layerCount, designRules.config, libraryParts, boardPads.pads, boardOutline,
  ]);
  const [bezierHandles, setBezierHandles] = useState<Handles>(sBend);
  const [arcSweep, setArcSweep] = useState(90);
  const [bendRadius, setBendRadius] = useState(5);
  const curve = useMemo(() => {
    if (curveMode === 'bezier') return { kind: 'bezier' as const, handles: bezierHandles };
    if (curveMode === 'arc') return { kind: 'arc' as const, sweep_deg: arcSweep };
    if (curveMode === 'rounded') return { kind: 'rounded' as const, radius_mm: bendRadius / 10 };
    return undefined;
  }, [curveMode, arcSweep, bendRadius, bezierHandles]);
  const routeInteraction = usePcbRouteInteraction({
    curve,
    routingRevision,
    projectId,
    previewCursor: snappedCursor,
    activeLayer,
    setActiveLayer,
    autoViaEnabled,
    layerCount,
    // Connectivity is derived below from the route start. This indirection is
    // evaluated only for a pointer gesture, after the current render has built
    // the anchor list.
    nearestAnchor: findNearestAnchor,
    vias,
    traces,
    viaSize: (netName) => {
      const netSetting = netName ? netSettings[netName] : undefined;
      return {
        diameter: netSetting?.viaDiameter ?? designRules.config?.default_via_diameter ?? 6,
        drill: netSetting?.viaDrill ?? designRules.config?.default_via_drill ?? 3,
      };
    },
    applyServerBoard,
    setStatus,
  });

  // Every zone the operator can pick and edit, filled or outline-only.
  const allZones = useMemo(() => [...zones, ...unfilledZones], [zones, unfilledZones]);
  const zoneTool = usePcbZoneTool({
    projectId,
    zones: allZones,
    applyServerBoard,
    setStatus,
    onDrawingFinished: () => setActiveTool('move'),
  });
  // A zone draft belongs to the active tool only.
  useEffect(() => {
    if (activeTool !== 'zone') zoneTool.cancel();
    else if (!zoneTool.draft) setActiveTool('move');
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeTool]);

  // Net names available to pour (schematic nets + any already on tracks).
  const netNames = useMemo(() => {
    const set = new Set<string>();
    for (const net of project?.schematic?.nets ?? []) set.add(net.name);
    for (const trace of traces) if (trace.netName) set.add(trace.netName);
    return Array.from(set).sort();
  }, [project, traces]);
  const {
    footprintModelMap,
    missingGeometryRefs,
    unassignedRefdes,
    geometryErrors,
    retryGeometry,
  } = usePcbFootprintGeometry(parts, libraryParts, projectId, project?.library?.footprints);

  // The project design rules own the default trace and via geometry, so a
  // change there reaches the next trace and via the editor creates. Only the
  // defaults that actually moved are pushed, leaving a width picked for the
  // route in hand alone when some unrelated rule is edited.
  const appliedDefaultsRef = useRef<{
    traceWidth: number;
    viaDiameter: number;
    viaDrill: number;
  } | null>(null);
  useEffect(() => {
    const config = designRules.config;
    if (!config) return;
    const previous = appliedDefaultsRef.current;
    const next = {
      traceWidth: config.default_track_width,
      viaDiameter: config.default_via_diameter,
      viaDrill: config.default_via_drill,
    };
    appliedDefaultsRef.current = next;
    if (!previous || previous.traceWidth !== next.traceWidth) setTraceWidth(next.traceWidth);
    if (!previous || previous.viaDiameter !== next.viaDiameter) setViaDiameter(next.viaDiameter);
    if (!previous || previous.viaDrill !== next.viaDrill) setViaDrill(next.viaDrill);
    // Only a new config should move the working values; the setters are stable.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [designRules.config]);

  function toggleLayer(id: PcbLayerId) {
    setLayers((previous) => previous.map((layer) => (layer.id === id ? { ...layer, visible: !layer.visible } : layer)));
  }

  function toggleSelectionFilter(kind: PcbSelectionFilterKind) {
    setSelectionFilter((previous) => ({ ...previous, [kind]: !previous[kind] }));
  }

  function setAllSelectionFilter(value: boolean) {
    setSelectionFilter({ footprints: value, tracks: value, vias: value, graphics: value });
  }

  // Reconciling the board against the schematic is a design decision — which
  // components become parts, whose placement survives, what copper is left
  // dangling — so the server does it and the editor adopts what comes back.
  // `apply: false` asks the same question without writing, which is how the
  // board on screen shows parts that are on the sheet but not yet placed.
  const { syncPartsFromSchematic } = usePcbSchematicSync({
    projectId, project, hydrated, applyServerBoard, mergeServerBoardParts, retainSelectedPart, setStatus, enabled: autoSyncEnabled
  });

  const {
    livePads,
    netAnchors,
    routingNetName,
    routingAnchors,
    ratsnestLines,
    ratsnestLabels,
    nearestAnchor,
  } = usePcbConnectivityGeometry({
    pads: boardPads.pads,
    parts,
    padTransforms: boardPads.partTransforms,
    connectionTransforms: connection.partTransforms,
    openConnections: connection.openConnections,
    pendingStart: routeInteraction.pendingStart,
    pendingRouteNetName: routeInteraction.pendingRouteNetName,
  });
  nearestAnchorRef.current = nearestAnchor;
  // Each placed pad's net, keyed as the part render names a pad, for the
  // net names KiCad writes inside pads.
  const padNets = useMemo(() => new Map(
    boardPads.pads.flatMap((pad) => (pad.net ? [[`${pad.component_path ?? pad.component_id}:${pad.pin.trim()}` as string, pad.net] as const] : [])),
  ), [boardPads.pads]);
  const {
    selectedPartNetNames, selectionFocus, selectConnected, selectedSegmentEndpoints, selectedPart,
    selectedPartPinPadMap,
  } = usePcbSelectionDetails({
    selected, selectedItems, selectedPartIds, selectItems, parts, traces, drawings, vias, livePads,
    activeTool, footprintModelMap, libraryParts, setStatus,
  });

  const netRouteProgress = connection.netProgress;

  // Routing draws copper, so the Route tool needs a copper layer active. If the
  // active layer is anything else (e.g. a mask/silk layer restored from a past
  // session), every routing click would be blocked with "Routing is available on
  // Front/Back Copper layers" — switch to the front copper layer automatically
  // so routing just works.
  useEffect(() => {
    if (activeTool === 'route' && !isCopperLayer(activeLayer)) {
      setActiveLayer('front_copper');
    }
  }, [activeTool, activeLayer]);

  /** Copper pours, including outline construction and clearance decisions, are
   * a server operation. The editor only submits the user's requested options. */
  async function applyPour(
    netName: string,
    layer: PcbLayerId,
    clearance: number,
    thermalRelief = true,
    spokeWidth = 2.5,
    edgeClearance = 2.5,
  ): Promise<boolean> {
    if (!netName) {
      setStatus(uiText('ベタを入れるネットを選んでください', 'Select a net to pour copper'));
      return false;
    }
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/board/pour`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          net: netName,
          layer,
          clearance,
          thermal_relief: thermalRelief,
          spoke_width: spokeWidth,
          edge_clearance: edgeClearance,
        }),
      });
      if (!response.ok) throw new Error(await response.text());
      const projectResponse = await fetch(`/api/v1/projects/${projectId}`);
      if (!projectResponse.ok) throw new Error(`project reload ${projectResponse.status}`);
      const projectData = await projectResponse.json() as PcbProjectInput;
      const board = projectData?.board;
      if (!board) throw new Error('server returned no board');
      applyServerBoard(board, `Poured ${netName} on ${layerLongLabel(layer)}`);
      return true;
    } catch (error) {
      setStatus(uiText(`ベタを作成できませんでした: ${(error as Error).message}`, `Failed to create copper pour: ${(error as Error).message}`));
      return false;
    }
  }

  async function removePour(zoneId: string) {
    const zone = zones.find((candidate) => candidate.id === zoneId);
    if (!zone) return;
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/board/pour/remove`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ net: zone.netName, layer: zone.layer }),
      });
      if (!response.ok) throw new Error(await response.text());
      const projectResponse = await fetch(`/api/v1/projects/${projectId}`);
      if (!projectResponse.ok) throw new Error(`project reload ${projectResponse.status}`);
      const projectData = await projectResponse.json() as PcbProjectInput;
      const board = projectData?.board;
      if (!board) throw new Error('server returned no board');
      applyServerBoard(board, 'Removed copper pour');
    } catch (error) {
      setStatus(uiText(`ベタを削除できませんでした: ${(error as Error).message}`, `Failed to remove copper pour: ${(error as Error).message}`));
    }
  }

  // Pressing U again on the selection U made widens it to the whole net.
  // World-space AABB of a placed part, honouring rotation/flip.
  function partWorldBounds(part: PcbPart): { x1: number; y1: number; x2: number; y2: number } {
    const geometry = getFootprintGeometry(part.footprint, footprintModelMap);
    if (!geometry) {
      // Geometry not loaded yet: report a degenerate box at the part origin so
      // overlap/selection heuristics stay well-defined without inventing a size.
      return { x1: part.x, y1: part.y, x2: part.x, y2: part.y };
    }
    const box = transformedFootprintAabb(geometry, part);
    return {
      x1: part.x + box.minX,
      y1: part.y + box.minY,
      x2: part.x + box.maxX,
      y2: part.y + box.maxY,
    };
  }

  const {
    deleteSelectedItem, setSelectedPartLock, rotateSelectedParts, flipSelectedParts,
  } = createPcbSelectionCommands({
    projectId, setProject, parts, selected, selectedPartIds, selectedItems, setParts, setTraces,
    setDrawings, setTexts, setVias, clearSelection, zoneTool, textTool, pushHistory, flushPendingWrite,
    applyServerBoard, setStatus, uiText,
  });

  const unconnectedCopper = useUnconnectedCopper(traces, vias, livePads, zones, parts.length > 0);
  const unconnectedCopperCount = unconnectedCopper.traceIds.length + unconnectedCopper.viaIds.length;

  function cleanupUnconnectedCopper() {
    if (unconnectedCopperCount === 0) return;
    const removedTraces = new Set(unconnectedCopper.traceIds);
    const removedVias = new Set(unconnectedCopper.viaIds);
    pushHistory();
    if (removedTraces.size > 0) {
      setTraces((previous) => previous.filter((trace) => !removedTraces.has(trace.id)));
    }
    if (removedVias.size > 0) {
      setVias((previous) => previous.filter((via) => !removedVias.has(via.id)));
    }
    if (
      (selected?.kind === 'trace' && removedTraces.has(selected.id))
      || (selected?.kind === 'via' && removedVias.has(selected.id))
      || selectedItems.some(
        (item) => (item.kind === 'trace' && removedTraces.has(item.id))
          || (item.kind === 'via' && removedVias.has(item.id)),
      )
    ) {
      clearSelection();
    }
    setStatus(uiText(
      `未接続の配線 ${removedTraces.size} 本・ビア ${removedVias.size} 個を消去しました`,
      `Removed ${removedTraces.size} unconnected trace(s) and ${removedVias.size} via(s)`,
    ));
  }

  function setNetSetting(netName: string, patch: Partial<PcbNetSetting>) {
    setNetSettings((previous) => {
      const merged: PcbNetSetting = { ...previous[netName], ...patch };
      // Drop empty/zeroed fields so a cleared input falls back to the default.
      const cleaned: PcbNetSetting = {};
      if (merged.traceWidth && merged.traceWidth > 0) {
        cleaned.traceWidth = merged.traceWidth;
      }
      if (merged.viaDiameter && merged.viaDiameter > 0) {
        cleaned.viaDiameter = merged.viaDiameter;
      }
      if (merged.viaDrill && merged.viaDrill > 0) {
        cleaned.viaDrill = merged.viaDrill;
      }
      const next = { ...previous };
      if (Object.keys(cleaned).length === 0) {
        delete next[netName];
      } else {
        next[netName] = cleaned;
      }
      return next;
    });
  }

  const routingGestures = usePcbRoutingGestures({
    routingRevision, projectId, activeTool, activeLayer, setActiveLayer,
    netSettings, traceWidth, netAnchors, snappedCursor,
    traces, vias, livePads, visibleLayers,
    selectedItems, selectItems, routeInteraction, flushPendingWrite,
    applyServerBoard, setStatus,
  });
  const neckRepair = useNeckRepair(projectId, boardRevision, persistCurrentBoard, applyServerBoard);
  const placementRepair = usePcbPlacementRepair({ projectId, revision: boardRevision, parts, selectedPartIds, persistCurrentBoard, applyServerBoard, setStatus });
  const { routeDragPreview, routeDragRemovedIds, busAnchors, busPreview } = routingGestures;

  function startSegmentEndpointDrag(target: { kind: 'trace' | 'drawing'; id: string; endpoint: 'start' | 'end' }) {
    if (target.kind === 'trace') {
      const trace = traces.find((item) => item.id === target.id);
      if (trace?.netName) {
        routingGestures.startEndpointDrag(trace, target.endpoint);
        return;
      }
    }
    beginSegmentEndpointDrag(target);
  }

  const curveTargets = useMemo(() => {
    const net = routeInteraction.pendingRouteNetName;
    if (!curveMode || !net) return null;
    return {
      net,
      traces: traces.filter(t => t.layer === activeLayer && t.netName === net),
      vias: vias.filter(v => v.netName === net),
    };
  }, [curveMode, routeInteraction.pendingRouteNetName, activeLayer, traces, vias]);

  function pointerPoint(x: number, y: number, unitsPerPixel: number) {
    if (activeTool === 'route' && curveTargets && gridSnapEnabled) {
      const slack = Math.min(2, 3 * unitsPerPixel);
      const anchor = findNearestAnchor(x, y, slack);
      const target = pickRouteStart({
        point: { x, y }, activeLayer, slack,
        traces: curveTargets.traces, vias: curveTargets.vias,
        anchor: anchor?.netName === curveTargets.net ? anchor : null,
      });
      if (target?.kind === 'trace_end') {
        const t = target.trace;
        return target.endpoint === 'start' ? { x: t.x1, y: t.y1 } : { x: t.x2, y: t.y2 };
      }
      if (target?.kind === 'via') return { x: target.via.x, y: target.via.y };
      if (target?.kind === 'pad') return { x: target.anchor.x, y: target.anchor.y };
    }
    return {
      x: gridSnapEnabled ? snapToGrid(x, effectiveGridSize) : x,
      y: gridSnapEnabled ? snapToGrid(y, effectiveGridSize) : y,
    };
  }

  /// `unitsPerPixel` is board units per screen pixel at the current zoom, so
  /// picking can allow a few pixels of slack whatever the zoom.
  /// `additive` is Shift held at the press: toggle-select / add-to marquee.
  function startPointerAction(x: number, y: number, clickCount = 1, unitsPerPixel = 1, additive = false) {
    const point = pointerPoint(x, y, unitsPerPixel);
    lastPointer.current = point;
    setCursor(point);

    if (activeTool === 'zone') {
      zoneTool.point(point.x, point.y, clickCount);
      return;
    }
    if (activeTool === 'outline') {
      if (!outlineTool.drawing && !outlineTool.busy) {
        const hit = hitTestBoardOutline(
          outlineTool.draft,
          [x, y],
          OUTLINE_PICK_SLACK_PX * unitsPerPixel,
          outlineTool.geometry?.polygon,
        );
        if (hit) {
          outlineTool.beginDrag(hit, [point.x, point.y]);
          return;
        }
      }
      outlineTool.point(point.x, point.y, clickCount);
      return;
    }
    if (activeTool === 'text') {
      textTool.place(point.x,point.y);
      return;
    }

    if (activeTool === 'length_match') {
      const hit = hitTestSelection(x, y, unitsPerPixel);
      const line = hit?.kind === 'trace' ? traces.find(t => t.id === hit.id)
        : hit?.kind === 'drawing' ? drawings.find(t => t.id === hit.id) : undefined;
      if (!line || line.layer === 'board_outline') {
        setStatus(uiText('銅層またはシルク層の線を選択してください', 'Pick a copper or silkscreen line'));
        return;
      }
      beginLengthTune(line, x, y);
      return;
    }

    if (activeTool === 'move') {
      if (!additive) {
        const activeHandles = selectedSegmentEndpoints.filter((h) => !routeDragRemovedIds.includes(h.id));
        const handleHit = pickSelectedSegmentEndpoint(activeHandles, traces, drawings, x, y, unitsPerPixel);
        if (handleHit) {
          if (zoneTool.editingZoneId) zoneTool.setEditingZoneId(null);
          startSegmentEndpointDrag({ kind: handleHit.kind, id: handleHit.id, endpoint: handleHit.endpoint });
          return;
        }
      }
      // Hit-test with the raw cursor, not the grid-snapped point: thin traces and
      // vias would otherwise fall outside the snapped location and never get picked.
      // A zone is picked only where no track, via, part or graphic is: on
      // its outline, or anywhere inside it on a double-click.
      // A full-board pour's edge lies on the board outline; the outline has
      // its own tool, so there the zone is what a click picks.
      const itemHit = hitTestSelection(x, y, unitsPerPixel);
      const isBoardOutlineDrawing = itemHit?.kind === 'drawing'
        && drawings.find((drawing) => drawing.id === itemHit.id)?.layer === 'board_outline';
      const blocksZone = itemHit !== null && (!isBoardOutlineDrawing || activeLayer === 'board_outline');
      const zoneHit = additive || blocksZone
        ? null
        : pickZone({
          zones: allZones,
          point: { x, y },
          visibleLayers,
          activeLayer,
          slack: ZONE_PICK_SLACK_PX * unitsPerPixel,
          inside: clickCount >= 2,
        });
      const outlineHit = !additive && project?.board?.outline && visibleLayers.has('board_outline')
        ? hitTestBoardOutline(project.board.outline, [x, y], OUTLINE_PICK_SLACK_PX * unitsPerPixel, boardOutline)
        : null;
      const zoneOnActiveLayer = zoneHit !== null
        && allZones.find((zone) => zone.id === zoneHit)?.layer === activeLayer;
      const pickNativeOutline = outlineHit !== null && (
        (activeLayer === 'board_outline' && !isBoardOutlineDrawing)
        || (itemHit === null && !zoneOnActiveLayer)
      );
      if (pickNativeOutline && project?.board?.outline) {
        clearSelection();
        if (zoneTool.editingZoneId) zoneTool.setEditingZoneId(null);
        setActiveTool('outline');
        outlineTool.beginDrag(outlineHit, [point.x, point.y], project.board.outline);
        return;
      }
      if (zoneHit) {
        clearSelection();
        zoneTool.setEditingZoneId(zoneHit);
        return;
      }
      if (zoneTool.editingZoneId) zoneTool.setEditingZoneId(null);
      if (!additive && itemHit?.kind === 'trace') {
        const pickedTrace = traces.find((t) => t.id === itemHit.id);
        if (pickedTrace) {
          const liveItemExists = (item: NonNullable<PcbSelected>): boolean => {
            switch (item.kind) {
              case 'part': return parts.some((p) => p.id === item.id);
              case 'trace': return traces.some((t) => t.id === item.id);
              case 'drawing': return drawings.some((d) => d.id === item.id);
              case 'via': return vias.some((v) => v.id === item.id);
              case 'text': return texts.some((txt) => txt.id === item.id);
            }
          };
          const plan = resolveMoveTraceDragGroup(pickedTrace, selectedItems, traces, liveItemExists);
          if (plan.mode === 'connected') {
            if (routingGestures.isDragBusy()) return;
            routingGestures.startMoveTraceDrag(pickedTrace, plan.group, point, { x, y }, unitsPerPixel, plan.selection);
            if (
              plan.selection.length === 1
              && !(selectedItems.length === 1 && selectedItems[0].kind === 'trace' && selectedItems[0].id === pickedTrace.id)
            ) {
              selectOnly(itemHit);
            }
            return;
          }
        }
      }
      beginPointerSelection(x, y, point, unitsPerPixel, additive);
      return;
    }

    if (activeTool === 'route') {
      if (routeInteraction.bezierEnd) return;
      routingGestures.start(point, { x, y }, unitsPerPixel, additive, clickCount);
      return;
    }

    if (activeTool === 'via_place') {
      if (!isCopperLayer(activeLayer)) {
        setStatus(uiText(
          `ビアは銅層で配置します（現在の層: ${layerLongLabel(activeLayer)}）`,
          `Place vias on a copper layer (current: ${layerLongLabel(activeLayer)})`,
        ));
        return;
      }
      void (async () => {
        try {
          const response = await fetch(`/api/v1/projects/${projectId}/board/via`, {
            method: 'POST', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ x: point.x, y: point.y }),
          });
          if (!response.ok) throw new Error(`${response.status}`);
          const result = await response.json() as { board: BoardDto };
          applyServerBoard(result.board, uiText('ビアを配置しました', 'Via placed'), false);
          clearPrimarySelection();
          routeInteraction.cancelRoute();
          setPendingDrawStart(null);
          setDrawChainStart(null);
        } catch (error) {
          setStatus(uiText(`ビアを配置できませんでした: ${(error as Error).message}`, `Failed to place via: ${(error as Error).message}`));
        }
      })();
      return;
    }

    if (activeTool === 'autoroute') {
      // Auto-Route is configured and launched from its panel, not by canvas gestures.
      setStatus(uiText('右のパネルで自動配線の設定を選び、Run Auto-Route を押してください', 'Configure autoroute settings in the right panel and click Run Auto-Route'));
      return;
    }

    if (activeLayer === 'board_outline' && project?.board?.outline) {
      setStatus(uiText('基板外形ツールで外形を編集してください', 'Use the Board Outline tool to edit the board outline'));setActiveTool('outline');return;
    }
    const effectiveMode = pendingDrawStart ? resolveEffectiveRouteMode(pendingDrawStart, point, routeMode) : routeMode;
    const clickResult = resolvePolylineRoutingClick({
      pendingStart: pendingDrawStart,
      drawChainStart,
      clickPoint: point,
      clickCount,
      mode: effectiveMode,
    });

    if (clickResult.segments.length === 0) {
      setPendingDrawStart(clickResult.pendingStart);
      setDrawChainStart(clickResult.drawChainStart);
      return;
    }

    const segmentDrafts = clickResult.segments;
    pushHistory();
    const added = segmentDrafts.map(segment => ({ id: `draw-${crypto.randomUUID()}`, layer: activeLayer, width: 2, ...segment }));
    setDrawings(previous => [...previous, ...added]);

    if (clickResult.closed) {
      setPendingDrawStart(clickResult.pendingStart);
      setDrawChainStart(clickResult.drawChainStart);
      setStatus(uiText('線を閉じました', 'Closed polyline'));
      return;
    }

    setPendingDrawStart(clickResult.pendingStart);
    setDrawChainStart(clickResult.drawChainStart);
  }

  function movePointer(x: number, y: number, unitsPerPixel = 1) {
    const point = pointerPoint(x, y, unitsPerPixel);
    lastPointer.current = point;
    if (activeTool !== 'move') setCursor(point);
    if (routingGestures.move(point, { x, y }, unitsPerPixel)) return;

    if (outlineTool.isDragging()) {
      outlineTool.drag(point.x, point.y);
      return;
    }
    if (zoneTool.isVertexDragging()) {
      zoneTool.dragVertex(point.x, point.y);
      return;
    }
    if (tuneRun) {
      updateLengthTune(x, y);
      return;
    }
    movePointerSelection(point);
  }

  function endPointerAction() {
    if (routingGestures.finish()) return;
    if (outlineTool.isDragging()) {
      void outlineTool.endDrag();
      return;
    }
    if (zoneTool.isVertexDragging()) {
      void zoneTool.endVertexDrag();
      return;
    }
    if (activeTool === 'length_match' && tuneRun) {
      finishLengthTune();
      return;
    }
    finishPointerSelection();
  }

  function cancelPending(): boolean {
    const hadRoutingGesture = routingGestures.cancel();
    const hadOutlineDrag = outlineTool.cancelDrag();
    const hadPending =
      hadRoutingGesture
      || hadOutlineDrag
      || routeInteraction.pendingStart !== null
      || pendingDrawStart !== null
      || drawChainStart !== null
      || tuneRun !== null;
    setPendingDrawStart(null);
    setDrawChainStart(null);
    routeInteraction.abortRoute();
    cancelPointerSelection();
    clearLengthTune();
    zoneTool.cancel();
    return hadPending;
  }

  /// A layer button. With a routed bus in hand it takes the whole bus to that
  /// layer through a row of vias; the layer key only reaches the next layer,
  /// which is not enough on a board with inner layers.
  function selectLayer(layer: PcbLayerId) {
    if (activeTool === 'route' && layer !== activeLayer && isCopperLayer(layer)
      && busAnchors.length >= 2 && busAnchors.every((anchor) => anchor.tipTraceId && !anchor.viaId)) {
      void routingGestures.busLayerChange(layer);
      return;
    }
    setActiveLayer(layer);
  }

  function toggleRouteLayer() {
    if (activeTool === 'route' && busAnchors.length >= 2) {
      // A bus in hand changes layer together, through a row of vias.
      const stackup = copperStackup(layerCount);
      const nextLayer = stackup[(stackup.indexOf(activeLayer) + 1) % stackup.length] ?? 'front_copper';
      void routingGestures.busLayerChange(nextLayer);
      return;
    }
    routeInteraction.toggleRouteLayer(activeTool === 'route');
  }

  const previewSegments = useMemo(
    () => {
      if (activeTool === 'autoroute') return placementRepair.repairPreviewTraces;
      if (routeDragPreview.length) return routeDragPreview;
      if (!snappedCursor) return [];
      if (activeTool === 'route') {
        if (busAnchors.length >= 2) return (busPreview?.traces ?? []).map(t=>({...t,netName:t.net_name}));
        return routeInteraction.routePreview();
      }
      if (activeTool !== 'draw_line' || !pendingDrawStart) return [];
      return buildPolylineSegments(
        pendingDrawStart,
        snappedCursor,
        resolveEffectiveRouteMode(pendingDrawStart, snappedCursor, routeMode),
      );
    },
    [routeInteraction.routePreview, pendingDrawStart, snappedCursor, activeTool, routeMode, routeDragPreview, busAnchors, busPreview, placementRepair.repairPreviewTraces],
  );

  /// A line from where the routed candidate ends (or the leg's start, before
  /// there is one) to the cursor. It follows the pointer at once, while the
  /// server's candidate trails by a round trip, and turns red when the server
  /// found no clear route. It marks intent only and is never committed.
  const routeRubberBand = useMemo(() => {
    const start = routeInteraction.pendingStart;
    if (routeInteraction.bezierEnd || activeTool !== 'route' || !start || !snappedCursor) return null;
    const preview = routeInteraction.routePreview();
    const last = preview[preview.length - 1];
    const from = last ? { x: last.x2, y: last.y2 } : start;
    if (Math.abs(from.x - snappedCursor.x) < 1e-6 && Math.abs(from.y - snappedCursor.y) < 1e-6) return null;
    return { x1: from.x, y1: from.y, x2: snappedCursor.x, y2: snappedCursor.y, blocked: routeInteraction.previewBlocked };
  }, [activeTool, routeInteraction.bezierEnd, routeInteraction.pendingStart, routeInteraction.routePreview, routeInteraction.previewBlocked, snappedCursor]);

  // Stable across renders, so the workspace's memoised board layer is only
  // rebuilt when the footprint models change.
  const getPartFootprintGeometry = useCallback(
    (footprintRef: string) => getFootprintGeometry(footprintRef, footprintModelMap),
    [footprintModelMap],
  );

  /// Run the board design check. Every rule lives in the backend, over the
  /// board it has stored, so the editor and an agent driving the project get
  /// the same verdict.
  async function runDrc() {
    if (!projectId) {
      return;
    }
    setStatus(uiText('DRC実行中...', 'Running DRC...'));
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/board/design-check`);
      if (!response.ok) {
        throw new Error(`${response.status}`);
      }
      const data = (await response.json()) as { report: { issues: DrcIssue[] } };
      setDrcIssues(data.report.issues);
      setDrcHasRun(true);
      setStatus(
        data.report.issues.length === 0
          ? 'DRC passed: no issues'
          : uiText(`DRCで${data.report.issues.length}箇所を検出（工程別に集約）`, `DRC found ${data.report.issues.length} findings before process grouping`),
      );
    } catch (error) {
      setDrcIssues([]);
      setDrcHasRun(false);
      setStatus(uiText(`DRCを実行できませんでした: ${(error as Error).message}`, `Failed to run DRC: ${(error as Error).message}`));
    }
  }

  function selectDrcIssue(issue: DrcIssue) {
    const location = issue.location;
    if (location?.trace_id) {
      const target: Exclude<PcbSelected, null> = { kind: 'trace', id: location.trace_id };
      selectOnly(target);
      return;
    }
    if (location?.via_id) {
      const target: Exclude<PcbSelected, null> = { kind: 'via', id: location.via_id };
      selectOnly(target);
      return;
    }
    if (location?.part_id) {
      const target: Exclude<PcbSelected, null> = { kind: 'part', id: location.part_id };
      selectOnly(target);
    }
  }

  return {
    neckRepair,
    ...placementRepair,
    busAnchors,
    routeDragRemovedIds,
    zoneTool,
    unfilledZones,
    allZones,
    setStatus,
    flushPendingWrite,
    designRules,
    soldermaskExpansion,
    setSoldermaskExpansion,
    layers,
    layerCount,
    setLayerCount,
    activeLayer,
    setActiveLayer,
    activeTool,
    setActiveTool,
    bezierHandles, setBezierHandles, bezierEnd: routeInteraction.bezierEnd,
    confirmBezierOnBackground(x: number, y: number, unitsPerPixel: number) {
      if (hitTestSelection(x, y, unitsPerPixel)) return;
      if (project?.board?.outline && visibleLayers.has('board_outline')
        && hitTestBoardOutline(project.board.outline, [x, y], OUTLINE_PICK_SLACK_PX * unitsPerPixel, boardOutline)) return;
      // A full-board pour leaves its interior available for routing gestures.
      if (pickZone({ zones: allZones, point: { x, y }, visibleLayers, activeLayer,
        slack: ZONE_PICK_SLACK_PX * unitsPerPixel, inside: false })) return;
      routeInteraction.confirmBezier();
    },
    confirmBezier: routeInteraction.confirmBezier, resetBezierEnd: routeInteraction.resetBezierEnd,
    bezierBlocked: routeInteraction.previewBlocked,
    curveMode, setCurveMode, arcSweep, setArcSweep, bendRadius, setBendRadius,
    routeMode,
    setRouteMode,
    traceWidth,
    setTraceWidth,
    viaDiameter,
    setViaDiameter,
    viaDrill,
    setViaDrill,
    netSettings,
    setNetSetting,
    gridSize,
    setGridSize,
    snapGridOverride,
    setSnapGridOverride,
    gridSnapEnabled,
    setGridSnapEnabled,
    gridVisible,
    setGridVisible,
    autoViaEnabled,
    setAutoViaEnabled,
    pourEntryMarkers,
    setPourEntryMarkers,
    solidActivePours,
    setSolidActivePours,
    visibleLayers,
    parts,
    traces,
    drawings,
    texts,
    outlineTool,
    textTool,
    vias,
    zones,
    netNames,
    applyPour,
    removePour,
    selected,
    selectedItems,
    selectedSegmentEndpoints,
    selectedPartIds,
    selectionBox,
    pendingStart: routeInteraction.pendingStart,
    cursor: snappedCursor,
    previewSegments,
    routeRubberBand,
    routingNetName,
    routingAnchors,
    ratsnestLines,
    ratsnestLabels,
    selectedPartNetNames,
    netRouteProgress,
    status,
    toggleLayer,
    selectionFilter,
    toggleSelectionFilter,
    setAllSelectionFilter,
    undo,
    redo,
    drcIssues,
    drcHasRun,
    runDrc,
    selectDrcIssue,
    deleteSelectedItem,
    unconnectedCopperCount,
    cleanupUnconnectedCopper,
    selectConnected,
    selectItems,
    partSides,
    togglePartSide,
    viaDisplay,
    setViaDisplay,
    shownVias,
    isPartShown,
    partWorldBounds,
    selectionFocus,
    padNets,
    rotateSelectedParts,
    flipSelectedParts,
    setSelectedPartLock,
    startSegmentEndpointDrag,
    startPointerAction,
    movePointer,
    endPointerAction,
    cancelPending,
    toggleRouteLayer,
    selectLayer,
    routeInProgress: routeInteraction.pendingStart !== null,
    pendingViaPreview: routeInteraction.pendingViaPreview,
    routeViaUndoable: routeInteraction.viaUndoable,
    syncPartsFromSchematic,
    loadFromProjectBoard,
    saveToProjectBoard,
    hasServerBoard: !!boardState.serverBoard,
    serverBoardPartCount,
    autoPlace,
    autoRoute,
    cancelAutoRoute,
    autoRouteMode,
    setAutoRouteMode,
    autoRouteMultiLayer,
    setAutoRouteMultiLayer,
    autoRouteOptimize,
    setAutoRouteOptimize,
    autoRouteUnroutedOnly,
    setAutoRouteUnroutedOnly,
    autoRouteTrials,
    setAutoRouteTrials,
    autoRouteRunning,
    autoRouteProgress,
    autoRoutePartial,
    autoRouteActiveNets,
    cancelLengthMatching,
    matchLengths,
    lengthMatchBusy,
    lengthMatchNets,
    setLengthMatchNets,
    lengthMatchTarget,
    setLengthMatchTarget,
    lengthMatchTolerance,
    setLengthMatchTolerance,
    lengthMatchResult,
    diffPairs,
    setDiffPairs,
    diffPairManual,
    setDiffPairManual,
    diffPairOffset,
    setDiffPairOffset,
    diffPairTolerance,
    setDiffPairTolerance,
    diffPairBusy,
    diffPairResult,
    detectDiffPairs,
    matchDiffPairs,
    meander, setMeander,
    lengthTuneTarget,
    setLengthTuneTarget,
    lengthTuneTolerance,
    setLengthTuneTolerance,
    tuneRun,
    tunePreview,
    tuneHud,
    lengthTarget,
    setLengthTarget,
    lengthTargetNets,
    setLengthTargetNets,
    ratsnestConnectionCount: ratsnestLines.length,
    getPartFootprintGeometry,
    projectId,
    missingGeometryRefs,
    unassignedRefdes,
    geometryErrors,
    retryGeometry,
    pourRender,
    pourEntries,
    silkRender,
    silkRenderLive,
    copperGraphicsLive,
    maskRender,
    boardOutline,
    outlinePath,
    selectedPart,
    selectedPartPinPadMap,
  };
}
