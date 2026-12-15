import { CopperView, CopperPlane } from './rendering/CopperPlane';
import { frameWriter } from './rendering/frameWriter';
import { usePcbNavigation } from './usePcbNavigation';
import { traceCommand, traceChords } from './traceArc';
import { useText } from '../common/language';
import { MouseEvent,useCallback,useEffect,useLayoutEffect,useMemo,useRef,useState } from 'react';
import { EditorToolbar,ToolbarButton,ToolbarGroup,ToolbarSpacer,toolbarIcons } from '../common/EditorToolbar';
import { GridSettings,type GridPreset } from '../common/GridSettings';
import { Modal } from '../common/Modal';
import { ToolRail } from '../common/ToolRail';
import { snapToGrid } from '../common/canvas';
import { pcbSelectionItems } from '../common/sharedSelection';
import { useCanvasViewport } from '../common/useCanvasViewport';
import { CopperPourModal,DEFAULT_POUR_SETTINGS,type PourSettings } from './panels/CopperPourModal';
import { usePcbEmcAnalysis } from '../analysis/PcbEmcAnalysis';
import { PcbThermalOverlay,usePcbThermalAnalysis } from '../analysis/PcbThermalAnalysis';
import { PcbDcOverlay,usePcbDcAnalysis } from '../analysis/PcbDcAnalysis';
import { PcbAutoRoutePanel } from './panels/PcbAutoRoutePanel';
import { PcbDesignRulesPanel } from './panels/PcbDesignRulesPanel';
import { drcReviewCounts, groupDrcIssues } from './drcCheckModel';
import { DrcCounts, PcbDrcPanel, type DrcPanelMode } from './PcbDrcPanel';
import type { BoardIssueMarker } from './pcbaCheckModel';
import { BezierHandles, arch, sBend } from './routing/BezierHandles';
import { PcbLengthMatchPanel } from './panels/PcbLengthMatchPanel';
import { PcbManufacturing } from './panels/PcbManufacturing';
import { PcbNetlistModal } from './panels/PcbNetlistModal';
import { PcbAnalysisPanel, PcbAnalysisLegend, PcbRadiationOverlay, useAnalysisNames, type AnalysisKind } from '../analysis/PcbAnalysisPanel';
import { PcbAnalysisProbe } from '../analysis/PcbAnalysisProbe';
import { PcbAnalysisResults } from '../analysis/PcbAnalysisResults';
import { savedAnalysisResult, rememberAnalysisResult, resultAdapter, type SavedResult, type AnalysisViewRequest } from '../analysis/analysisResults';
import { PcbInspector } from './panels/PcbInspector';
import { PcbLayerPanel } from './panels/PcbLayerPanel';
import { PcbMmInput } from './panels/PcbMmInput';
import { PcbOutlinePanel } from './panels/PcbOutlinePanel';
import { PcbTextPanel } from './PcbTextPanel';
import { PcbZoneEditPanel } from './PcbZoneEditPanel';
import { PcbZonePanel } from './PcbZonePanel';
import { adaptiveGridStep,layerColor } from './pcbHelpers';
import { outlineEdgeCursor } from './boardOutline';
import { pickSelectedSegmentEndpoint } from './dragConnectedTrace';
import type { SegmentEndpointHandle } from './usePcbSelectionDetails';
import type { DrcIssue, PcbRouteMode,PcbSelectionFilterKind,PcbTool } from './types';
import { copperStackup,isCopperLayer,layerLabel } from './types';
import { usePartTextVisibility } from './usePartTextVisibility';
import { usePcbBoardLayers } from './rendering/usePcbBoardLayers';
import { formatViaViolation } from './routing/usePcbRouteInteraction';
import { usePcbController } from './usePcbController';
import { resolveRouteClearance } from './usePcbDesignRules';
import { usePcbFocus } from './usePcbFocus';
import { seeThroughStyle,usePcbSeeThrough,type SeeThroughOpacity } from './usePcbSeeThrough';
import { VIA_DISPLAY_KINDS } from './viaDisplay';
import { usePcbWorkspaceShortcuts } from './usePcbWorkspaceShortcuts';
import { zoneDraftPreview } from './usePcbZoneTool';
import type { PcbWorkspaceProps as Props } from './workspaceTypes';
import { Pcb3dPanel } from './rendering/Pcb3dPanel';

/// Grid pitches in board canvas units (10 per mm), KiCad's PCB editor set.
/// Nothing finer than 0.25 mm: a pitch of 1 unit or less turns snapping off.
const PCB_GRID_PRESETS: GridPreset[] = [
  { value: 25.4, label: '2.54 mm (100 mil)' },
  { value: 12.7, label: '1.27 mm (50 mil)' },
  { value: 10, label: '1.0 mm' },
  { value: 6.35, label: '0.635 mm (25 mil)' },
  { value: 5, label: '0.5 mm' },
  { value: 2.54, label: '0.254 mm (10 mil)' },
  { value: 2.5, label: '0.25 mm' },
];

const PCB_WIDTH = 1600;
const PCB_HEIGHT = 900;

const MIN_CANVAS_ZOOM = 0.08;
const MAX_CANVAS_ZOOM = 120;
const ZOOM_WHEEL_SENSITIVITY = 0.0022;


export function PcbWorkspace(props: Props) {
  const analysisNames = useAnalysisNames();
  const uiText = useText();
  const analysis = props.mode === 'analysis';
  const viewOnly = analysis || !!props.readOnly;
  const [analysisKind, setAnalysisKind] = useState<AnalysisKind>(() => resultAdapter(savedAnalysisResult(props.projectId)?.extension ?? '')?.kind ?? 'dc');
  const [runnerSetupOpen, setRunnerSetupOpen] = useState(false);
  const [analysisPanelOpen, setAnalysisPanelOpen] = useState(() => !savedAnalysisResult(props.projectId));
  const [analysisResultsOpen, setAnalysisResultsOpen] = useState(false);
  const restoredResultProject = useRef<string | null>(null);
  const [analysisOpacity, setAnalysisOpacity] = useState(.85);
  const [radiationVisible, setRadiationVisible] = useState(false);
  const analysisPan = useRef<{ x: number; y: number; moved: boolean; part: string | null } | null>(null);
  const controller = usePcbController({ ...props, autoSyncEnabled: !viewOnly });
  const reviewCounts = useMemo(() => drcReviewCounts(groupDrcIssues(controller.drcIssues)), [controller.drcIssues]);
  const rendered3dTraces = useMemo(() => [...controller.traces, ...controller.copperGraphicsLive], [controller.traces, controller.copperGraphicsLive]);
  const lastAnalysisKey = useRef('');
  const dcDesignKey = useMemo(() => {
    if (analysis) {
      lastAnalysisKey.current = JSON.stringify([props.project, props.libraryParts, controller.parts, controller.traces, controller.vias, controller.zones]);
    }
    return lastAnalysisKey.current;
  }, [analysis, props.project, props.libraryParts, controller.parts, controller.traces, controller.vias, controller.zones]);
  const dc = usePcbDcAnalysis(controller.projectId, dcDesignKey, controller.flushPendingWrite);
  const thermal = usePcbThermalAnalysis(controller.projectId, dcDesignKey, controller.flushPendingWrite);
  const emc = usePcbEmcAnalysis({ projectId: controller.projectId, designKey: dcDesignKey, flushPendingWrite: controller.flushPendingWrite });
  const viewInFlight = useRef<string | null>(null);
  const radiationOverride = useRef<AnalysisViewRequest | null>(null);
  const [viewError, setViewError] = useState('');
  const analysisState = (kind?: AnalysisKind) => kind === 'dc'
    ? { conditions: dc.conditions, load: dc.load, choose: dc.chooseJob, job: dc.job }
    : kind === 'radiation' ? emc : thermal;
  async function selectAnalysisResult(result: SavedResult) {
    const adapter = resultAdapter(result.extension);
    if (!adapter) { setViewError(uiText('この拡張機能の表示アダプターは登録されていません。', 'No display adapter is registered for this extension.')); return false; }
    setViewError(''); radiationOverride.current = null;
    // Load conditions first: a concurrent initial load must not invalidate the
    // newly selected result or replace its immutable saved parameters.
    const state = analysisState(adapter.kind);
    if (!state.conditions) await state.load();
    setAnalysisKind(adapter.kind);
    return !!await state.choose(result.id);
  }
  useEffect(() => {
    if (!analysis || props.analysisViewRequest || restoredResultProject.current === controller.projectId) return;
    const saved = savedAnalysisResult(controller.projectId);
    const state = analysisState(resultAdapter(saved?.extension ?? '')?.kind);
    if (!saved || state.job) { restoredResultProject.current = controller.projectId; return; }
    if (!state.conditions) return;
    restoredResultProject.current = controller.projectId;
    let cancelled = false;
    void state.choose(saved.id).then(job => {
      if (!cancelled && !job) { setAnalysisPanelOpen(false); setAnalysisResultsOpen(true); }
    });
    return () => { cancelled = true; };
  }, [analysis, controller.projectId, !!dc.conditions, !!thermal.conditions, !!emc.conditions, props.analysisViewRequest?.id]);
  useEffect(() => {
    const request = props.analysisViewRequest;
    if (!analysis || !request || viewInFlight.current === request.id) return;
    const adapter = resultAdapter(request.extension ?? '');
    if (request.job_id && !adapter) {
      setViewError(uiText('この拡張機能の表示アダプターは登録されていません。', 'No display adapter is registered for this extension.'));
      props.onAnalysisViewHandled?.(request.id); return;
    }
    if (adapter) {
      setAnalysisKind(adapter.kind);
      const state = analysisState(adapter.kind);
      if (!state.conditions) return;
    }
    viewInFlight.current = request.id; restoredResultProject.current = controller.projectId;
    setAnalysisPanelOpen(false); setAnalysisResultsOpen(false); setViewError('');
    let cancelled = false;
    void (async () => {
      if (!request.visible) {
        radiationOverride.current = null;
        rememberAnalysisResult(controller.projectId, null);
        dc.setVisible(false); thermal.cancelSelection(); emc.cancelSelection(); setRadiationVisible(false);
      } else if (request.job_id && adapter) {
        radiationOverride.current = request;
        const state = analysisState(adapter.kind);
        const job = await state.choose(request.job_id);
        if (cancelled) return;
        if (!job || job.stale || job.status !== 'succeeded' || !job.result) {
          setViewError(uiText('表示できる現在の解析結果がありません。結果一覧で確認してください。', 'No current analysis result to display. Check the results list.'));
          setAnalysisResultsOpen(true);
        } else {
          const visible = job.result.status === 'estimated' || request.allow_unverified;
          setAnalysisOpacity(request.opacity);
          if (adapter.kind === 'radiation') {
            emc.setFrequency(request.frequency_index ?? 0);
            setRadiationVisible(visible);
          } else if (adapter.kind === 'dc') {
            dc.setVisible(visible);
            if (request.layer) dc.setLayer(request.layer);
          } else {
            thermal.setVisible(visible);
            if (request.layer) thermal.setLayer(request.layer);
          }
        }
      }
      if (!cancelled) props.onAnalysisViewHandled?.(request.id);
    })();
    return () => { cancelled = true; };
  }, [analysis, props.analysisViewRequest?.id, !!dc.conditions, !!thermal.conditions, !!emc.conditions]);
  useEffect(() => {
    if (!analysis) return;
    if (analysisKind === 'dc') dc.setOpened(true);
    if (analysisKind === 'thermal') thermal.setOpened(true);
    if (analysisKind === 'radiation') emc.setOpened(true);
  }, [analysis, analysisKind]);
  useEffect(() => {
    const override = radiationOverride.current;
    setRadiationVisible(emc.r?.status === 'estimated' || (!!override?.allow_unverified && override.job_id === emc.job?.id));
  }, [emc.job?.id, emc.r]);
  useEffect(() => {
    if (!viewOnly) return;
    // Navigation cancels unfinished tools; it must not commit a route or tune.
    controller.cancelPending();
    controller.setActiveTool('move');
    controller.zoneTool.setEditingZoneId(null);
    setHoveredEndpointHandle(null);
    setSnapCursorPoint(null);
  }, [viewOnly]);
  const radiationPoints = controller.boardOutline.length ? controller.boardOutline : controller.parts.map(p => [p.x, p.y]);
  const radiationRadius = radiationPoints.length ? Math.max(50, (Math.max(...radiationPoints.map(p => p[0])) - Math.min(...radiationPoints.map(p => p[0]))) * .5, (Math.max(...radiationPoints.map(p => p[1])) - Math.min(...radiationPoints.map(p => p[1]))) * .5) : 100;
  const sharedItems = pcbSelectionItems(controller.selected, controller.selectedItems, controller.selectedPartIds);
  const selectionKinds = [
    ['part', uiText('部品', 'Parts')], ['trace', uiText('配線', 'Route')], ['via', uiText('ビア', 'Via')], ['drawing', uiText('図形', 'Graphics')], ['text', 'テキスト'],
  ].flatMap(([kind, label]) => {
    const count = sharedItems.filter((item) => item.kind === kind).length;
    return count ? [`${label} ${count}`] : [];
  });
  const sharedSignature = sharedItems.map((item) => `${item.kind}:${item.id}`).join('|');
  const onSelectionChange = props.onSelectionChange;
  // The side of the board being worked on; in the see-through view, parts on
  // the other side fade with the inactive layers. An inner layer has no side.
  const activeSide = controller.activeLayer === 'back_copper' || controller.activeLayer.endsWith('_back')
    ? 'back'
    : controller.activeLayer === 'front_copper' || controller.activeLayer === 'silkscreen' || controller.activeLayer === 'solder_mask'
      ? 'front'
      : null;
  useEffect(() => {
    onSelectionChange?.(sharedItems, activeSide);
    // `sharedSignature` stands for `sharedItems`' content.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sharedSignature, activeSide, onSelectionChange]);
  const canvasRef = useRef<SVGSVGElement | null>(null);
  const [hoveredPinNumber, setHoveredPinNumber] = useState<string | null>(null);
  const [hoveredEndpointHandle, setHoveredEndpointHandle] = useState<SegmentEndpointHandle | null>(null);
  // The crosshair has its own overlay. Moving it should not reconcile
  // the entire workspace, including inspectors and editing handles.
  const crosshair = useRef<SVGGElement>(null);
  const lastPointer = useRef<{ clientX: number; clientY: number; buttons: number } | null>(null);
  const paintCursor = useCallback((point: { x: number; y: number }) => {
    const group = crosshair.current;
    if (!group) return;
    const translate = `translate(${point.x} ${point.y})`;
    if (group.getAttribute('transform') !== translate) group.setAttribute('transform', translate);
  }, []);
  const cursorPaint = useMemo(() => frameWriter(paintCursor), [paintCursor]);
  useEffect(() => cursorPaint.cancel, [cursorPaint]);
  function setSnapCursorPoint(point: { x: number; y: number } | null) {
    if (point) cursorPaint.schedule(point);
    else {
      lastPointer.current = null;
      cursorPaint.cancel();
      crosshair.current?.removeAttribute('transform');
    }
  }
  const [autoGridSnapByZoom, setAutoGridSnapByZoom] = useState(true);
  const [editorViewMode, setViewMode] = useState<'layout_2d' | 'view_3d'>('layout_2d');
  const [toolRailTab, setToolRailTab] = useState<'edit' | 'view'>('edit');
  const [showSelectionFilter, setShowSelectionFilter] = useState(true);
  const [showManufacturing, setShowManufacturing] = useState(false);
  const [showSettings, setShowSettings] = useState(false);
  const viewMode = analysis ? 'layout_2d' : editorViewMode;
  const [showDrc, setShowDrc] = useState(false);
  const [drcPanelMode, setDrcPanelMode] = useState<DrcPanelMode>('manufacturing');
  const [showAllIssueMarkers, setShowAllIssueMarkers] = useState(true);
  const [drcMarkers, setDrcMarkers] = useState<BoardIssueMarker[]>([]);
  const [pcbaMarkers, setPcbaMarkers] = useState<BoardIssueMarker[]>([]);
  const [activeDrcIssue, setActiveDrcIssue] = useState<DrcIssue | null>(null);
  const [drcHighlight, setDrcHighlight] = useState<{ x: number; y: number; severity: 'error' | 'warning' | 'info'; label: string } | null>(null);
  function handleSelectDrcIssue(issue: DrcIssue) {
    setActiveDrcIssue(issue);
    controller.selectDrcIssue(issue);
    const x = issue.location?.x;
    const y = issue.location?.y;
    if (typeof x === 'number' && typeof y === 'number' && Number.isFinite(x) && Number.isFinite(y)) {
      setDrcHighlight({ x, y, severity: issue.severity, label: issue.message });
      setViewport((previous) => {
        const aspect = previous.height / previous.width;
        const targetW = Math.min(previous.width, 180);
        const targetH = targetW * aspect;
        // Keep the highlighted spot centered in the visible left canvas when the right check drawer is open.
        const centerFrac = showDrc ? 0.34 : 0.5;
        return { x: x - targetW * centerFrac, y: y - targetH / 2, width: targetW, height: targetH };
      });
    } else {
      setDrcHighlight(null);
    }
  }
  const visibleBoardMarkers = useMemo<BoardIssueMarker[]>(() => {
    if (!showDrc || !showAllIssueMarkers) return [];
    if (drcPanelMode === 'manufacturing') return drcMarkers;
    if (drcPanelMode === 'pcba') return pcbaMarkers;
    return [];
  }, [showDrc, showAllIssueMarkers, drcPanelMode, drcMarkers, pcbaMarkers]);
  const { partText, togglePartText } = usePartTextVisibility();
  const { seeThrough, toggleSeeThrough, setSeeThroughOpacity, resetSeeThrough } = usePcbSeeThrough();
  const [drcRunning, setDrcRunning] = useState(false);
  async function runDrc() {
    setDrcRunning(true);
    try {
      await controller.runDrc();
    } finally {
      setDrcRunning(false);
    }
  }
  const [showNetlist, setShowNetlist] = useState(false);
  const [pourSettings, setPourSettings] = useState<PourSettings>(DEFAULT_POUR_SETTINGS);
  const [showPourModal, setShowPourModal] = useState(false);
  // The pour dialog's clearance is a design-rule default like the trace and via
  // geometry the controller seeds; a rule change reaches the next pour.
  const appliedPourClearanceRef = useRef<number | null>(null);
  useEffect(() => {
    const config = controller.designRules.config;
    if (!config) return;
    const previous = appliedPourClearanceRef.current;
    appliedPourClearanceRef.current = config.default_pour_clearance;
    if (previous !== config.default_pour_clearance) {
      setPourSettings((settings) => ({ ...settings, clearance: config.default_pour_clearance }));
    }
  }, [controller.designRules.config]);

  const {
    viewport,
    setViewport,
    zoom: zoomLevel,
    screenWidth,
    onWheel: onCanvasWheel,
    beginPan,
    updatePan,
    endPan,
    fitRef: fitCanvasRef,
  } = useCanvasViewport({
    baseWidth: PCB_WIDTH,
    baseHeight: PCB_HEIGHT,
    fitElementAspect: true,
    minZoom: MIN_CANVAS_ZOOM,
    maxZoom: MAX_CANVAS_ZOOM,
    wheelSensitivity: ZOOM_WHEEL_SENSITIVITY,
  });
  const denseBoard = controller.traces.length > 2000 || controller.shownVias.length > 1000;
  const { port: navigationPort, box: paintBox, previews } = usePcbNavigation(denseBoard && viewMode === 'layout_2d' && !analysis,
    viewport, setViewport, PCB_WIDTH / MAX_CANVAS_ZOOM, PCB_WIDTH / MIN_CANVAS_ZOOM, ZOOM_WHEEL_SENSITIVITY);
  const crossProbe = usePcbFocus({ controller, focusRequest: props.focusRequest, onFocusHandled: props.onFocusHandled, setViewport });

  const attachCanvas = useCallback(
    (element: SVGSVGElement | null) => {
      canvasRef.current = element;
      fitCanvasRef(element);
    },
    [fitCanvasRef],
  );
  const adaptiveStep = adaptiveGridStep(controller.gridSize, zoomLevel);
  const visibleGridStep = autoGridSnapByZoom ? adaptiveStep : controller.gridSize;
  const majorGridStep = visibleGridStep * 5;
  useEffect(() => {
    if (viewOnly || controller.activeTool !== 'route' || !controller.bezierEnd) return;
    const onCurveKey = (e: KeyboardEvent) => {
      if ((e.key !== 'Enter' && e.key !== ' ') || e.altKey || e.metaKey || e.ctrlKey || e.shiftKey
        || e.isComposing || (e.target as HTMLElement)?.closest?.('input,textarea,select,[contenteditable=true]')) return;
      e.preventDefault(); e.stopPropagation();
      if (!e.repeat) controller.confirmBezier();
    };
    window.addEventListener('keydown', onCurveKey, true);
    return () => window.removeEventListener('keydown', onCurveKey, true);
  }, [controller.activeTool, controller.bezierEnd, controller.confirmBezier, viewOnly]);
  const cursorScale = 1 / Math.max(0.05, zoomLevel);
  const screenUnitsPerPixel = screenWidth > 0 ? viewport.width / screenWidth : cursorScale;
  // The grid and copper must cover the same area during compositor pans.
  const gridRect = denseBoard && paintBox ? {
    x: paintBox.left, y: paintBox.top,
    width: paintBox.right - paintBox.left, height: paintBox.bottom - paintBox.top,
  } : viewport;
  const gridStroke = Math.max(0.06, 1 * cursorScale);
  const anchorHighlightRadius = Math.max(2.5, 6 * cursorScale);
  const anchorHighlightStroke = Math.max(0.4, 1.6 * cursorScale);
  // Endpoint handles keep a near-constant on-screen size across zoom levels.
  const pin1MarkRadius = 2.2 * cursorScale;
  // Unrouted connections are a hairline at any zoom, as KiCad draws them,
  // not 0.1 mm of board that grows into a thick bar when zoomed in.
  const ratsnestStroke = 1.1 * cursorScale;
  const ratsnestDash = `${(4 * cursorScale).toFixed(3)} ${(4 * cursorScale).toFixed(3)}`;
  const handleRadius = Math.max(1.2, 5 * screenUnitsPerPixel);
  const handleStroke = Math.max(0.3, 1.5 * screenUnitsPerPixel);

  const routingNetName = controller.routingNetName;
  const routingHighlightActive = routingNetName != null;
  const [preferGL, setPreferGL] = useState<boolean | null>(() => {
    try {
      const saved = localStorage.getItem('air-eda:pcb:webgl2');
      return saved === null ? null : saved === 'on';
    } catch { return null; }
  });
  const [glFailed, setGLFailed] = useState(false);
  const fallback = useCallback(() => setGLFailed(true), []);
  const copperView = useMemo(() => ({ viewport, screenWidth, previews, fallback }),
    [viewport, screenWidth, previews, fallback]);
  const gpu = (preferGL ?? denseBoard) && !glFailed && !viewOnly && screenWidth > 0;
  function toggleGPU() {
    setGLFailed(false);
    setPreferGL(!gpu);
    try { localStorage.setItem('air-eda:pcb:webgl2', gpu ? 'off' : 'on'); }
    catch { /* Session-only preference. */ }
  }
  const { pours, glPours, glPads, glTracks, glVias, components, boardBelowHandles, boardAboveHandles, pourEntryMarks, pin1Marks, silkWithText } = usePcbBoardLayers({
    controller, project: props.project, partText, activeSide, hoveredPinNumber, cursorScale, box: denseBoard ? paintBox : null, gpu, transparent: seeThrough.enabled,
    // Below five screen pixels, dense-board pin and net labels are illegible.
    // Their strings and the underlying electrical geometry stay in the model.
    minLabelSize: denseBoard
      ? Math.ceil(10 * screenUnitsPerPixel) / 2 : 0,
  });

  const boardViewBox = `${viewport.x} ${viewport.y} ${viewport.width} ${viewport.height}`;
  const backArtwork = (
    <>
      {/* Background and grid track the view: the board sits on an
          endless sheet rather than inside a fixed rectangle. */}
      <rect x={viewport.x} y={viewport.y} width={viewport.width} height={viewport.height} fill="#05080f" />
      {controller.gridVisible ? (
        <>
          <rect {...gridRect} fill="url(#pcb-grid-minor)" />
          <rect {...gridRect} fill="url(#pcb-grid-major)" />
        </>
      ) : null}
      {!glPours && pours}
    </>
  );
  const partArtwork = <>{boardBelowHandles}{pourEntryMarks}{!glPads && components}</>;

  useEffect(() => {
    props.onReadyDelete(controller.deleteSelectedItem);
  }, [props.onReadyDelete, controller.deleteSelectedItem]);

  useEffect(() => {
    controller.setSnapGridOverride(autoGridSnapByZoom ? visibleGridStep : null);
  }, [controller.setSnapGridOverride, autoGridSnapByZoom, visibleGridStep]);

  const { seeThroughKey, routeLayerKey, fitBoardKey } = usePcbWorkspaceShortcuts({ controller, props, viewMode, toggleSeeThrough, fitBoard, enabled: !viewOnly });
  // The status line sits on the canvas, where the pointer is. It used to be
  // the last line of the scrolling side panel, below the fold, so a refused
  // zone or a blocked via looked like the editor ignoring the click.
  const statusIsError = /fail|refused|error|cannot|can't|unable|no clear|not found|no room|violat|blocked|missing|select .* only|できません|取り消せません|失敗|ありません/i.test(controller.status);
  useEffect(() => {
    if (!statusIsError || !controller.status) return;
    const timer = window.setTimeout(() => controller.setStatus(''), 4000);
    return () => window.clearTimeout(timer);
  }, [statusIsError, controller.status, controller.setStatus]);
  const routeHint = controller.activeTool === 'route' && controller.bezierEnd
    ? controller.bezierBlocked
      ? uiText('経路を確保できません。水色の丸をドラッグするか終点を選び直してください', 'No clear route. Drag the cyan handles or pick another endpoint.')
      : uiText('水色の丸で調整 ／ Enter・Space・空白のダブルクリックで確定 ／ Escで中止', 'Drag handles / Enter, Space or double-click empty space to commit / Esc to cancel')
    : controller.activeTool === 'route' && controller.curveMode === 'bezier' && controller.routeInProgress
    ? uiText('終点をクリックすると曲線を調整できます ／ Esc: 中止', 'Click an endpoint to adjust the curve / Esc: Cancel')
    : controller.activeTool === 'route' && controller.routeInProgress
    ? controller.pendingViaPreview
      ? controller.pendingViaPreview.violation
        ? uiText(
          `ビア配置不可: ${formatViaViolation(controller.pendingViaPreview.violation, uiText)} ／ ${routeLayerKey.toUpperCase()}: 切替・解除 ／ Esc: 終了`,
          `Via blocked: ${formatViaViolation(controller.pendingViaPreview.violation, uiText)} / ${routeLayerKey.toUpperCase()}: cycle or cancel / Esc: Finish`,
        )
        : uiText(
          `ビア位置を決定（→ ${layerLabel(controller.pendingViaPreview.targetLayer)}）: クリックで配置 ／ ${routeLayerKey.toUpperCase()}: 切替・解除 ／ Esc: 終了`,
          `Position via (→ ${layerLabel(controller.pendingViaPreview.targetLayer)}): Click to place / ${routeLayerKey.toUpperCase()}: cycle or cancel / Esc: Finish`,
        )
      : uiText(
        `${routeLayerKey.toUpperCase()}: ${controller.routeViaUndoable ? '直前のビアを取り消す' : 'ビア配置位置を選択'} ／ ダブルクリック・Esc: 終了`,
        `${routeLayerKey.toUpperCase()}: ${controller.routeViaUndoable ? 'Undo previous via' : 'Choose via position'} / Double-click or Esc: Finish`,
      )
    : controller.activeTool === 'route' && controller.busAnchors.length >= 2
      ? uiText(
        `束 ${controller.busAnchors.length} 本 ／ クリック: 配線 ／ ${routeLayerKey.toUpperCase()}・層ボタン: 束ごとビアでその層へ ／ Esc: 終了`,
        `Bus (${controller.busAnchors.length} traces) / Click: route / ${routeLayerKey.toUpperCase()} or layer button: drop via for bus / Esc: Finish`,
      )
      : null;

  function toCanvasPoint(event: { clientX: number; clientY: number }) {
    const svg = canvasRef.current;
    if (!svg) {
      return null;
    }

    const rect = svg.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) {
      return null;
    }

    // SVG's default preserveAspectRatio is xMidYMid meet. When the available
    // canvas rectangle has a different aspect ratio than the PCB viewport,
    // the drawing is letterboxed. Mapping against the whole DOM rectangle made
    // a click on a footprint land tens of board units away on tall canvases,
    // so selection and dragging silently missed the part.
    const scale = Math.min(rect.width / viewport.width, rect.height / viewport.height);
    const drawnWidth = viewport.width * scale;
    const drawnHeight = viewport.height * scale;
    const offsetX = (rect.width - drawnWidth) / 2;
    const offsetY = (rect.height - drawnHeight) / 2;
    const localX = event.clientX - rect.left - offsetX;
    const localY = event.clientY - rect.top - offsetY;
    if (localX < 0 || localX > drawnWidth || localY < 0 || localY > drawnHeight) {
      return null;
    }
    return {
      x: viewport.x + localX / scale,
      y: viewport.y + localY / scale,
      unitsPerPixel: 1 / scale,
    };
  }

  /// Board units covered by one screen pixel, as `toCanvasPoint` maps them.
  function unitsPerScreenPixel(): number {
    const rect = canvasRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0 || rect.height <= 0) return 1;
    return 1 / Math.min(rect.width / viewport.width, rect.height / viewport.height);
  }

  function onMouseDown(event: MouseEvent<SVGSVGElement>) {
    if (beginPan(event)) {
      setHoveredEndpointHandle(null);
      setSnapCursorPoint(null);
      if (!viewOnly) controller.endPointerAction();
      return;
    }
    if (viewOnly) return;

    const point = toCanvasPoint(event);
    if (!point) {
      return;
    }
    setHoveredEndpointHandle(null);
    controller.startPointerAction(point.x, point.y, event.detail, point.unitsPerPixel, event.shiftKey);
  }

  function onMouseMove(event: MouseEvent<SVGSVGElement>) {
    if (viewOnly && analysisPan.current) {
      const previous = analysisPan.current;
      if (!(event.buttons & 1)) { analysisPan.current = null; return; }
      const dx = event.clientX - previous.x, dy = event.clientY - previous.y;
      if (Math.abs(dx) + Math.abs(dy) > 2 || previous.moved) {
        const units = unitsPerScreenPixel();
        setViewport(v => ({ ...v, x: v.x - dx * units, y: v.y - dy * units }));
        analysisPan.current = { ...previous, x: event.clientX, y: event.clientY, moved: true };
      }
      return;
    }
    if (updatePan(event)) {
      return;
    }
    if (viewOnly) return;

    const point = toCanvasPoint(event);
    if (!point) {
      return;
    }
    setSnapCursorPoint(cursorPosition(point, event.buttons));
    controller.movePointer(point.x, point.y, point.unitsPerPixel);
  }

  function cursorPosition(point: { x: number; y: number; unitsPerPixel: number }, buttons: number) {
    const hoveredHandle = controller.activeTool === 'move'
      && (buttons & 1) === 0
      && controller.routeDragRemovedIds.length === 0
      && controller.selectedSegmentEndpoints.length > 0
      ? pickSelectedSegmentEndpoint(
        controller.selectedSegmentEndpoints,
        controller.traces,
        controller.drawings,
        point.x,
        point.y,
        point.unitsPerPixel,
        handleRadius,
      )
      : null;
    setHoveredEndpointHandle(hoveredHandle);
    return hoveredHandle
      ? { x: hoveredHandle.x, y: hoveredHandle.y }
      : {
        x: controller.gridSnapEnabled ? snapToGrid(point.x, visibleGridStep) : point.x,
        y: controller.gridSnapEnabled ? snapToGrid(point.y, visibleGridStep) : point.y,
      };
  }

  // A stationary mouse emits no move after zooming. Snap again at the
  // current grid spacing without sending a synthetic edit or drag.
  useLayoutEffect(() => {
    const pointer = lastPointer.current;
    if (!pointer || viewOnly || !crosshair.current) return;
    const point = toCanvasPoint(pointer);
    cursorPaint.cancel();
    if (point) paintCursor(cursorPosition(point, pointer.buttons));
    else setSnapCursorPoint(null);
  // Pointer movement uses the frame writer. Only reproject on view changes.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [viewport, screenWidth, visibleGridStep, controller.gridSnapEnabled, viewOnly]);

  // Netlist for the modal: every net with its pins (from the schematic) and
  // the routing progress the backend reports for it.
  const netlist = useMemo(() => {
    const pinsByNet = new Map<string, string[]>();
    for (const net of props.project?.schematic?.nets ?? []) {
      pinsByNet.set(net.name, net.pins);
    }
    const progressByNet = new Map(controller.netRouteProgress.map((n) => [n.net_name, n]));
    const names = Array.from(
      new Set([...pinsByNet.keys(), ...controller.netRouteProgress.map((n) => n.net_name)]),
    ).sort();
    return names.map((name) => ({
      name,
      pins: (pinsByNet.get(name) ?? []).map((pin) => pin.replace(/^\/[^:]*\//, '')),
      progress: progressByNet.get(name),
    }));
  }, [props.project, controller.netRouteProgress]);

  const netlistProgressPct = useMemo(() => {
    let required = 0;
    let connected = 0;
    for (const net of controller.netRouteProgress) {
      required += net.required_segments;
      connected += net.connected_segments;
    }
    return required > 0 ? Math.round((connected / required) * 100) : null;
  }, [controller.netRouteProgress]);

  function fitBoard() {
    let x1 = Infinity, y1 = Infinity, x2 = -Infinity, y2 = -Infinity;
    for (const part of controller.parts) {
      const shape = controller.getPartFootprintGeometry(part.footprint);
      const w = shape?.width ?? 40, h = shape?.height ?? 40;
      const radius = Math.hypot(w, h) / 2;
      x1 = Math.min(x1, part.x + w / 2 - radius); y1 = Math.min(y1, part.y + h / 2 - radius);
      x2 = Math.max(x2, part.x + w / 2 + radius); y2 = Math.max(y2, part.y + h / 2 + radius);
    }
    // The document frame can change the canvas aspect ratio. Include copper
    // outside the footprint cluster so fitting never clips an editable route.
    for (const trace of [...controller.traces, ...controller.drawings]) {
      const radius = trace.width / 2;
      x1 = Math.min(x1, trace.x1 - radius, trace.x2 - radius);
      y1 = Math.min(y1, trace.y1 - radius, trace.y2 - radius);
      x2 = Math.max(x2, trace.x1 + radius, trace.x2 + radius);
      y2 = Math.max(y2, trace.y1 + radius, trace.y2 + radius);
    }
    for (const via of controller.vias) {
      const radius = (via.diameter ?? 6) / 2;
      x1 = Math.min(x1, via.x - radius); y1 = Math.min(y1, via.y - radius);
      x2 = Math.max(x2, via.x + radius); y2 = Math.max(y2, via.y + radius);
    }
    for (const [x, y] of [...controller.boardOutline, ...controller.zones.flatMap((zone) => zone.outline)]) {
      x1 = Math.min(x1, x); y1 = Math.min(y1, y);
      x2 = Math.max(x2, x); y2 = Math.max(y2, y);
    }
    if (analysis && analysisKind === 'radiation' && emc.valid && emc.job?.parameters?.port) {
      const port = emc.job.parameters.port;
      const radius = radiationRadius * 1.15;
      x1 = Math.min(x1, port.x_mm * 10 - radius); x2 = Math.max(x2, port.x_mm * 10 + radius);
      y1 = Math.min(y1, port.y_mm * 10 - radius); y2 = Math.max(y2, port.y_mm * 10 + radius);
    }
    if (!Number.isFinite(x1)) return;
    // The tool rail and the side panel float over the canvas. The board is
    // fitted into what is left between them; centred on the whole canvas, its
    // right-hand parts sat under the panel.
    const layout = canvasRef.current?.closest('.pcb-editor-layout');
    const canvas = canvasRef.current?.getBoundingClientRect();
    const rail = layout?.querySelector('.tool-rail')?.getBoundingClientRect();
    const panel = viewOnly ? undefined : layout?.querySelector('.pcb-right-nav')?.getBoundingClientRect();
    let left = 0, right = 0; // covered share of the canvas width on each side
    if (canvas && canvas.width > 0) {
      if (rail && rail.width > 0) left = Math.max(0, Math.min(0.4, (rail.right - canvas.left + 8) / canvas.width));
      if (panel && panel.width > 0) right = Math.max(0, Math.min(0.5, (canvas.right - panel.left + 8) / canvas.width));
    }
    const free = Math.max(0.3, 1 - left - right);
    setViewport((previous) => {
      const aspect = previous.height / previous.width;
      const width = Math.max(100, (x2 - x1) * 1.15 / free, (y2 - y1) * 1.25 / aspect);
      const height = width * aspect;
      return { x: (x1 + x2) / 2 - (left + free / 2) * width, y: (y1 + y2) / 2 - height / 2, width, height };
    });
  }
  // Show the whole board when a project's parts first arrive; it used to open
  // as a small cluster in one corner of the sheet. A cross-probe from the
  // schematic picks its own view, so it is left alone.
  // The fit waits until the canvas is laid out: the board can load while this
  // page is still hidden behind another tab, where the canvas has no size and
  // a fit would be computed for the wrong aspect ratio.
  const fittedProjectRef = useRef<string | null>(null);
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || fittedProjectRef.current === props.projectId || controller.parts.length === 0) return;
    let frame = 0;
    let pending = false;
    const fitWhenVisible = () => {
      const rect = canvas.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0 || fittedProjectRef.current === props.projectId) return;
      fittedProjectRef.current = props.projectId;
      observer.disconnect();
      if (props.focusRequest) return;
      // One frame later, once the viewport has taken the canvas's aspect ratio.
      pending = true;
      frame = requestAnimationFrame(() => {
        frame = requestAnimationFrame(() => { pending = false; fitBoard(); });
      });
    };
    const observer = new ResizeObserver(fitWhenVisible);
    observer.observe(canvas);
    fitWhenVisible();
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
      // Interrupted before the fit ran: let the next pass do it.
      if (pending) fittedProjectRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.projectId, controller.parts.length, viewMode]);

  /// Open the zone settings, as KiCad's Add Filled Zone does before the
  /// outline is drawn. The net defaults to the last one used, else GND, and
  /// the layer to the active copper layer.
  function openZoneSettings() {
    const nets = controller.netNames;
    const net = pourSettings.net && nets.includes(pourSettings.net)
      ? pourSettings.net
      : nets.find((name) => name.toUpperCase() === 'GND') ?? nets[0] ?? '';
    const layer = isCopperLayer(controller.activeLayer) ? controller.activeLayer : pourSettings.layer;
    setPourSettings((current) => ({ ...current, net, layer }));
    setShowPourModal(true);
  }

  // Native zones whose drawn fill predates the board's current copper.
  // KiCad-saved copper is never refilled here, so it is not offered for B.
  const importedZoneIds = useMemo(
    () => new Set((props.project?.board as { imported_zone_fills?: { zones: Array<{ zone_id: string }> } } | undefined)
      ?.imported_zone_fills?.zones.map((zone) => zone.zone_id) ?? []),
    [props.project?.board],
  );
  const staleZoneIds = useMemo(
    () => new Set(controller.pourRender.filter((pour) => pour.fill_stale && !importedZoneIds.has(pour.id)).map((pour) => pour.id)),
    [controller.pourRender, importedZoneIds],
  );

  // Words under the tool icons. The buttons keep their English names as
  // accessible labels and tooltips.
  const TOOL_CAPTIONS: Partial<Record<PcbTool, string>> = {
    move: uiText('移動', 'Move'), route: uiText('配線', 'Route'), draw_line: uiText('線', 'Line'), outline: uiText('外形', 'Outline'), text: uiText('文字', 'Text'), via_place: uiText('ビア', 'Via'),
  };
  const toolButtons: Array<{ id: PcbTool; title: string; icon: JSX.Element }> = [
    {
      id: 'move',
      title: 'Move',
      icon: <path d="M12 3 L15 6 H13 V10 H17 V8 L20 11 L17 14 V12 H13 V16 H15 L12 19 L9 16 H11 V12 H7 V14 L4 11 L7 8 V10 H11 V6 H9 Z" fill="currentColor" />,
    },
    {
      id: 'route',
      title: 'Route',
      icon: (
        <>
          <circle cx="4" cy="6" r="2" fill="currentColor" />
          <circle cx="20" cy="18" r="2" fill="currentColor" />
          <path d="M6 6 C11 6 12 18 18 18" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
        </>
      ),
    },
    {
      id: 'draw_line',
      title: 'Draw Line',
      icon: <path d="M4 18 L20 6" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />,
    },
    {id:'outline',title:'Board Outline',icon:<path d="M4 7 L7 4 H17 Q20 4 20 7 V17 L17 20 H4 Z" fill="none" stroke="currentColor" strokeWidth="1.8"/>},
    { id: 'text', title: 'Add Text', icon: <path d="M5 6 V4 H19 V6 M12 4 V20 M8 20 H16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" /> },
    {
      id: 'via_place',
      title: 'Place Via',
      icon: (
        <>
          <circle cx="12" cy="12" r="6" fill="none" stroke="currentColor" strokeWidth="1.8" />
          <circle cx="12" cy="12" r="2.2" fill="currentColor" />
        </>
      ),
    },
  ];

  const routeModes: Array<{ id: PcbRouteMode; label: string }> = [
    { id: 'free', label: uiText('自由', 'Free') },
    { id: 'angle45', label: '45°' },
    { id: 'orthogonal', label: uiText('直交', 'Orthogonal') },
  ];

  const selectionFilterRows: Array<{ kind: PcbSelectionFilterKind; label: string }> = [
    { kind: 'footprints', label: uiText('フットプリント', 'Footprints') },
    { kind: 'tracks', label: uiText('配線', 'Tracks') },
    { kind: 'vias', label: uiText('ビア', 'Vias') },
    { kind: 'graphics', label: uiText('図形', 'Graphics') },
  ];
  const analysisMode = (dc.conditions?.execution ?? thermal.conditions?.execution ?? emc.conditions?.execution)?.mode;
  const showRunnerSetup = analysisMode === undefined || analysisMode === 'local';
  const selectionFilterValues = Object.values(controller.selectionFilter);
  const allSelectable = selectionFilterValues.every(Boolean);
  const noneSelectable = selectionFilterValues.every((value) => !value);

  return (
    <section className={`pcb-editor-shell ${viewOnly ? 'pcb-analysis-mode' : ''}`}>
      {props.readOnly ? <EditorToolbar label={uiText('PCB 閲覧ツールバー', 'PCB viewer toolbar')}>
        <ToolbarGroup><strong>{uiText('閲覧のみ', 'Read only')}</strong><ToolbarButton label={uiText('全体表示', 'Fit to view')} icon={toolbarIcons.preview} onClick={fitBoard} /></ToolbarGroup>
        <ToolbarSpacer /><ToolbarGroup><ToolbarButton label="2D" icon={toolbarIcons.view2d} active={viewMode === 'layout_2d'} onClick={() => setViewMode('layout_2d')} /><ToolbarButton label="3D" icon={toolbarIcons.cube} active={viewMode === 'view_3d'} onClick={() => setViewMode('view_3d')} /></ToolbarGroup>
      </EditorToolbar> : analysis ? <EditorToolbar label={uiText('解析ツールバー', 'Analysis toolbar')}>
        <ToolbarGroup><strong>{uiText('解析', 'Analysis')}</strong><span className="pcb-analysis-type-buttons">{(Object.keys(analysisNames) as AnalysisKind[]).map(kind => <ToolbarButton key={kind} label={analysisNames[kind]} active={analysisKind === kind} icon={toolbarIcons.layers} onClick={() => { setAnalysisKind(kind); setAnalysisPanelOpen(true); }} />)}</span><select className="pcb-analysis-type-select" aria-label={uiText('解析の種類', 'Analysis type')} value={analysisKind} onChange={e => { setAnalysisKind(e.target.value as AnalysisKind); setAnalysisPanelOpen(true); }}>{(Object.keys(analysisNames) as AnalysisKind[]).map(kind => <option key={kind} value={kind}>{analysisNames[kind]}</option>)}</select></ToolbarGroup>
        <ToolbarSpacer />
        <ToolbarGroup><ToolbarButton label={uiText('全体表示', 'Fit to view')} icon={toolbarIcons.preview} onClick={fitBoard} /><ToolbarButton id="pcb-analysis-results-button" label={uiText('解析結果', 'Analysis results')} icon={toolbarIcons.netlist} active={analysisResultsOpen} onClick={() => { setAnalysisPanelOpen(false); setAnalysisResultsOpen(true); }} />{showRunnerSetup && <ToolbarButton label={uiText('PCを接続・管理する', 'Manage connected computers')} icon={toolbarIcons.setup} onClick={() => { setRunnerSetupOpen(true); setAnalysisResultsOpen(false); setAnalysisPanelOpen(true); }} />}<ToolbarButton id="pcb-analysis-settings-button" label={uiText('解析条件', 'Analysis settings')} icon={toolbarIcons.setup} active={analysisPanelOpen} onClick={() => { setRunnerSetupOpen(false); setAnalysisResultsOpen(false); setAnalysisPanelOpen(true); }} /><ToolbarButton label={uiText('PCBで編集', 'Edit in PCB')} icon={toolbarIcons.layers} onClick={() => props.onEditBoard?.()} /></ToolbarGroup>
      </EditorToolbar> : <EditorToolbar label="PCB toolbar">
        {viewMode === 'layout_2d' ? (
          <>
            <ToolbarGroup label="History">
              <ToolbarButton iconOnly label="Undo" title="Undo (Ctrl/Cmd+Z)" icon={toolbarIcons.undo} onClick={() => { void controller.undo(); }} />
              <ToolbarButton iconOnly label="Redo" title="Redo (Ctrl+Y / Ctrl/Cmd+Shift+Z)" icon={toolbarIcons.redo} onClick={() => { void controller.redo(); }} />
            </ToolbarGroup>
            <ToolbarGroup label="Board" compact>
              <ToolbarButton
                label={uiText('回路図から更新', 'Update from schematic')}
                title="Update PCB from Schematic"
                icon={toolbarIcons.sync}
                onClick={() => controller.syncPartsFromSchematic('replace')}
              />
            </ToolbarGroup>
            <ToolbarGroup>
              <ToolbarButton
                label="DRC"
                title="Design Rule Check"
                icon={toolbarIcons.check}
                active={showDrc && drcPanelMode === 'manufacturing'}
                onClick={() => {
                  if (showDrc && drcPanelMode === 'manufacturing') {
                    setShowDrc(false);
                    setDrcHighlight(null);
                    return;
                  }
                  setDrcPanelMode('manufacturing');
                  setShowDrc(true);
                  void runDrc();
                }}
              >
                {controller.drcHasRun ? (
                  <DrcCounts
                    errors={reviewCounts.errors}
                    warnings={reviewCounts.warnings}
                  />
                ) : null}
              </ToolbarButton>
              <ToolbarButton
                label="DFM"
                title={uiText('JLCPCB DFM Check（製造性・間隔チェック）', 'JLCPCB DFM Check')}
                icon={toolbarIcons.check}
                active={showDrc && drcPanelMode === 'comparison'}
                onClick={() => {
                  if (showDrc && drcPanelMode === 'comparison') {
                    setShowDrc(false);
                    setDrcHighlight(null);
                    setActiveDrcIssue(null);
                    return;
                  }
                  setDrcHighlight(null);
                  setActiveDrcIssue(null);
                  setDrcPanelMode('comparison');
                  setShowDrc(true);
                }}
              />
              <ToolbarButton
                label="PCBA"
                title={uiText('PCBA Check（SMT実装・極性・ペースト検証）', 'PCBA Check (SMT assembly & orientation)')}
                icon={toolbarIcons.check}
                active={showDrc && drcPanelMode === 'pcba'}
                onClick={() => {
                  if (showDrc && drcPanelMode === 'pcba') {
                    setShowDrc(false);
                    setDrcHighlight(null);
                    setActiveDrcIssue(null);
                    return;
                  }
                  setDrcHighlight(null);
                  setActiveDrcIssue(null);
                  setDrcPanelMode('pcba');
                  setShowDrc(true);
                }}
              />
              <ToolbarButton
                label={uiText('設定', 'Settings')}
                title={uiText('Board Setup（グリッド・スタックアップ・設計ルール）', 'Board setup (grid, stackup and design rules)')}
                icon={toolbarIcons.setup}
                active={showSettings}
                onClick={() => setShowSettings(true)}
              />
            </ToolbarGroup>

          </>
        ) : null}
        <ToolbarSpacer />
        <ToolbarGroup label="View">
          <ToolbarButton label={uiText('製造出力', 'Manufacturing outputs')} icon={toolbarIcons.netlist} onClick={() => setShowManufacturing(true)} />
          <ToolbarButton label="2D" icon={toolbarIcons.view2d} active={viewMode === 'layout_2d'} onClick={() => setViewMode('layout_2d')} />
          <ToolbarButton label="3D" icon={toolbarIcons.cube} active={viewMode === 'view_3d'} onClick={() => setViewMode('view_3d')} />
        </ToolbarGroup>
      </EditorToolbar>}
      {showManufacturing && <PcbManufacturing projectId={controller.projectId} flush={controller.flushPendingWrite} onClose={() => setShowManufacturing(false)} />}
      <div className="pcb-editor-layout">
        {viewMode === 'layout_2d' ? (
          <>
            {!viewOnly && <ToolRail
              label={uiText('PCB ツール', 'PCB tools')}
              tabs={[
                { id: 'edit', label: uiText('編集', 'Edit'), active: toolRailTab === 'edit', onSelect: () => setToolRailTab('edit') },
                { id: 'view', label: uiText('表示', 'View'), active: toolRailTab === 'view', onSelect: () => setToolRailTab('view') },
              ]}
              groups={toolRailTab === 'edit' ? [
                toolButtons.map((tool) => ({
                  id: tool.id,
                  label: tool.title,
                  caption: TOOL_CAPTIONS[tool.id],
                  icon: tool.icon,
                  active: controller.activeTool === tool.id && !showPourModal,
                  onSelect: () => {
                    controller.setActiveTool(tool.id);
                    if (tool.id === 'text') controller.selectItems([]);
                    controller.cancelPending();
                  },
                })),
                [
                  {
                    id: 'auto_place',
                    caption: uiText('自動配置', 'Place'),
                    label: uiText('自動配置（HPWL + デカップリング。既存配置・配線はクリア）', 'Auto-place all parts (HPWL and decoupling; clears existing placement/routing)'),
                    icon: toolbarIcons.autoPlace,
                    onSelect: () => { void controller.autoPlace(); },
                  },
                  {
                    id: 'autoroute',
                    caption: uiText('自動配線', 'Autoroute'),
                    label: `Auto-Route${controller.ratsnestConnectionCount > 0 ? ` — ${controller.ratsnestConnectionCount} unrouted` : ''}`,
                    icon: <path d="M13 2 L5 13 H11 L10 22 L19 9 H13 Z" fill="currentColor" />,
                    badge: controller.ratsnestConnectionCount > 0 ? controller.ratsnestConnectionCount : undefined,
                    active: controller.activeTool === 'autoroute',
                    onSelect: () => {
                      controller.setActiveTool('autoroute');
                      controller.cancelPending();
                    },
                  },
                  {
                    id: 'cleanup_tracks',
                    caption: uiText('配線整理', 'Clean'),
                    label: uiText(`未接続配線を消去 (${controller.unconnectedCopperCount}件)`, `Clean up unconnected traces (${controller.unconnectedCopperCount})`),
                    icon: toolbarIcons.cleanup,
                    badge: controller.unconnectedCopperCount > 0 ? controller.unconnectedCopperCount : undefined,
                    disabled: controller.unconnectedCopperCount === 0,
                    onSelect: () => { controller.cleanupUnconnectedCopper(); },
                  },
                  {
                    id: 'length_match',
                    caption: uiText('等長', 'Match'),
                    label: uiText('等長配線 (Length Match) — ミアンダ等長化 / 差動ペア等長化', 'Length matching for traces and differential pairs'),
                    icon: (
                      <path
                        d="M2 12 H4 A2 2 0 0 1 6 14 V17 A3 3 0 0 0 12 17 V7 A3 3 0 0 1 18 7 V10 A2 2 0 0 0 20 12 H22"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="1.8"
                        strokeLinecap="round"
                        strokeLinejoin="round"
                      />
                    ),
                    active: controller.activeTool === 'length_match',
                    onSelect: () => {
                      controller.setActiveTool('length_match');
                      controller.cancelPending();
                    },
                  },
                  {
                    id: 'pour',
                    caption: uiText('ベタ', 'Zone'),
                    label: uiText('Copper pour (zone) — 矩形/多角形で囲ってベタ', 'Copper pour (zone) — draw a rectangle or polygon'),
                    className: 'pcb-tool-button-pour',
                    active: controller.activeTool === 'zone' || showPourModal,
                    icon: (
                      <>
                        <rect x="3" y="3" width="18" height="18" rx="2" fill="currentColor" opacity="0.35" />
                        <rect x="9" y="9" width="6" height="6" rx="1" fill="#05080f" />
                        <path d="M12 9 V4 M12 15 V20 M9 12 H4 M15 12 H20" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
                      </>
                    ),
                    // KiCad's Add Filled Zone: settings first, then draw.
                    onSelect: openZoneSettings,
                  },
                ],
              ] : [
                [
                  {
                    id: 'see_through',
                    caption: uiText('透過', 'X-Ray'),
                    label: uiText('透過表示 — 配線・パッド・部品を半透明表示', 'See-through view — make traces, pads, and parts translucent'),
                    shortcut: seeThroughKey.toUpperCase(),
                    icon: toolbarIcons.seeThrough,
                    active: seeThrough.enabled,
                    onSelect: toggleSeeThrough,
                  },
                  {
                    id: 'netlist',
                    caption: uiText('ネット', 'Nets'),
                    label: uiText(
                      netlistProgressPct !== null ? `ネットリスト（配線達成率 ${netlistProgressPct}%）` : 'ネットリスト（配線達成度）',
                      netlistProgressPct !== null ? `Netlist (routing ${netlistProgressPct}%)` : 'Netlist (routing progress)',
                    ),
                    icon: toolbarIcons.netlist,
                    badge: netlistProgressPct !== null ? `${netlistProgressPct}%` : undefined,
                    active: showNetlist,
                    onSelect: () => setShowNetlist((value) => !value),
                  },
                ],
                [
                  {
                    id: 'grid',
                    caption: uiText('グリッド', 'Grid'),
                    label: uiText('グリッド表示の切替', 'Toggle grid visibility'),
                    icon: <path d="M4 9 H20 M4 15 H20 M9 4 V20 M15 4 V20" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />,
                    active: controller.gridVisible,
                    onSelect: () => controller.setGridVisible(!controller.gridVisible),
                  },
                  {
                    id: 'fit_view',
                    caption: uiText('全体', 'Fit'),
                    label: uiText('基板全体を表示', 'Fit board to view'),
                    shortcut: fitBoardKey.toUpperCase(),
                    icon: <path d="M4 9 V4 H9 M15 4 H20 V9 M20 15 V20 H15 M9 20 H4 V15" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />,
                    disabled: controller.parts.length === 0,
                    onSelect: fitBoard,
                  },
                  {
                    id: 'front_parts',
                    caption: uiText('表部品', 'Top'),
                    label: uiText('表面（F.Cu側）の部品を表示', 'Show top-side footprints'),
                    icon: (
                      <>
                        <rect x="4" y="4" width="16" height="16" rx="2.5" fill="none" stroke="currentColor" strokeWidth="1.8" />
                        <text x="12" y="15.5" textAnchor="middle" fontSize="10.5" fontWeight="700" fontFamily="ui-sans-serif, system-ui, sans-serif" fill="currentColor" stroke="none">F</text>
                      </>
                    ),
                    active: controller.partSides.front,
                    onSelect: () => controller.togglePartSide('front'),
                  },
                  {
                    id: 'back_parts',
                    caption: uiText('裏部品', 'Bot'),
                    label: uiText('裏面（B.Cu側）の部品を表示', 'Show back-side footprints'),
                    icon: (
                      <>
                        <rect x="4" y="4" width="16" height="16" rx="2.5" fill="none" stroke="currentColor" strokeWidth="1.8" />
                        <text x="12" y="15.5" textAnchor="middle" fontSize="10.5" fontWeight="700" fontFamily="ui-sans-serif, system-ui, sans-serif" fill="currentColor" stroke="none">B</text>
                      </>
                    ),
                    active: controller.partSides.back,
                    onSelect: () => controller.togglePartSide('back'),
                  },
                  {
                    id: 'selection_filter',
                    caption: uiText('フィルタ', 'Filter'),
                    label: uiText('選択フィルターパネルの表示切替', 'Toggle selection filter panel'),
                    icon: <path d="M4 5 H20 L14 12 V19 L10 17 V12 Z" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />,
                    active: showSelectionFilter,
                    onSelect: () => setShowSelectionFilter((value) => !value),
                  },
                ],
              ]}
            />}

            <div className="pcb-editor-canvas-wrap">
              {!viewOnly && (statusIsError || routeHint) ? (
                <div className={`pcb-canvas-status${statusIsError ? ' pcb-canvas-status-error' : ''}`} role="status" aria-live="polite">
                  {routeHint ? (
                    <span className="pcb-canvas-status-context">
                      {layerLabel(controller.activeLayer)}{controller.routingNetName ? ` · ${controller.routingNetName}` : ''}
                    </span>
                  ) : null}
                  {statusIsError && controller.status ? <span className="pcb-canvas-status-message">{controller.status}</span> : null}
                  {routeHint ? <span className="pcb-canvas-status-hint">{routeHint}</span> : null}
                </div>
              ) : null}
              {!viewOnly && staleZoneIds.size > 0 ? (
                <button type="button" className="pcb-zone-stale-badge" disabled={controller.zoneTool.busy} onClick={() => { void controller.zoneTool.refill(); }}>
                  {controller.zoneTool.busy
                    ? uiText('再充填中…', 'Refilling…')
                    : uiText(`ベタが未更新です（${staleZoneIds.size}）— B で再充填`, `Zones out of date (${staleZoneIds.size}) — press B to refill`)}
                </button>
              ) : null}
              {controller.missingGeometryRefs.length > 0 || controller.unassignedRefdes.length > 0 ? (
                <div className={`pcb-geometry-banner${controller.geometryErrors.length || controller.unassignedRefdes.length ? ' pcb-geometry-banner-error' : ''}`}>
                  {controller.unassignedRefdes.length > 0 && <span>
                    {uiText(
                      `${controller.unassignedRefdes.join('、')} のフットプリントが未割り当てです。回路図の「Footprints」で割り当ててください。`,
                      `Footprint unassigned for ${controller.unassignedRefdes.join(', ')}. Assign it in Schematic → Footprints.`,
                    )}
                  </span>}
                  {controller.missingGeometryRefs.length > 0 && <span>
                    {controller.geometryErrors.length > 0
                      ? uiText(
                        `フットプリント形状を取得できませんでした: ${controller.geometryErrors.join(', ')}`,
                        `Failed to load footprint geometry: ${controller.geometryErrors.join(', ')}`,
                      )
                      : uiText(
                        `⏳ フットプリント形状を取得中… (${controller.missingGeometryRefs.length}件)`,
                        `⏳ Loading footprint geometry… (${controller.missingGeometryRefs.length})`,
                      )}
                  </span>}
                  {controller.geometryErrors.length > 0 ? (
                    <button type="button" className="pcb-geometry-retry" onClick={controller.retryGeometry}>
                      {uiText('再試行', 'Retry')}
                    </button>
                  ) : null}
                </div>
              ) : null}
              <CopperView.Provider value={copperView}>
              <div className="pcb-navigation-port" ref={navigationPort}>
              <div className="pcb-navigation-surface">
              {glTracks && <svg className="pcb-gpu-artwork" viewBox={boardViewBox} aria-hidden="true">{backArtwork}</svg>}
              {gpu && controller.pourRender.length > 0 && <CopperPlane kind="pours" data={glPours} />}
              {glPours && <svg className="pcb-gpu-artwork" viewBox={boardViewBox} aria-hidden="true">{pours}</svg>}
              {gpu && <CopperPlane kind="traces" data={glTracks} dim={!!controller.selectionFocus} />}
              {glVias && <svg className="pcb-gpu-artwork" viewBox={boardViewBox} aria-hidden="true">{partArtwork}</svg>}
              {gpu && <CopperPlane kind="pads" data={glPads} />}
              {glPads && <svg className="pcb-gpu-artwork" viewBox={boardViewBox} aria-hidden="true">{components}</svg>}
              {gpu && <CopperPlane kind="vias" data={glVias} dim={!!controller.selectionFocus} />}
              <svg
                ref={attachCanvas}
                className={`pcb-editor-canvas${seeThrough.enabled ? ' pcb-see-through' : ''}`}
                style={seeThroughStyle(seeThrough)}
                viewBox={boardViewBox}
                onMouseDownCapture={event => {
                  if (!viewOnly) return;
                  event.stopPropagation();
                  if (event.button === 1) { beginPan(event); return; }
                  if (event.button !== 0) return;
                  event.preventDefault();
                  const part = (event.target as Element).closest('[data-part-id]')?.getAttribute('data-part-id') ?? null;
                  analysisPan.current = { x: event.clientX, y: event.clientY, moved: false, part: controller.parts.some(p => p.id === part) ? part : null };
                }}
                onMouseDown={onMouseDown}
                onDoubleClick={event => {
                  if (viewOnly || controller.activeTool !== 'route' || !controller.bezierEnd
                    || event.button !== 0 || (event.target as Element).closest('[data-bezier-editor]')) return;
                  const point = toCanvasPoint(event);
                  if (point) controller.confirmBezierOnBackground(point.x, point.y, point.unitsPerPixel);
                }}
                onMouseMoveCapture={({ clientX, clientY, buttons }) => {
                  if (!viewOnly) lastPointer.current = { clientX, clientY, buttons };
                }}
                onMouseMove={onMouseMove}
                onMouseUp={(event) => {
                  if (viewOnly) {
                    const gesture = analysisPan.current;
                    if (gesture && !gesture.moved) controller.selectItems(gesture.part ? [{ kind: 'part', id: gesture.part }] : []);
                    analysisPan.current = null;
                    endPan();
                    return;
                  }
                  if (event.button === 1) {
                    event.preventDefault();
                    endPan();
                    return;
                  }
                  controller.endPointerAction();
                }}
                onWheel={onCanvasWheel}
                onMouseLeave={() => {
                  endPan();
                  setHoveredEndpointHandle(null);
                  setSnapCursorPoint(null);
                  analysisPan.current = null;
                  if (!viewOnly) controller.endPointerAction();
                }}
                role="img"
                aria-label={props.readOnly ? uiText('PCB 閲覧ビュー', 'PCB read-only view') : analysis ? uiText('解析用基板ビュー', 'Analysis board view') : 'PCB editor'}
              >
                <defs>
                  <pattern
                    id="pcb-grid-minor"
                    width={visibleGridStep}
                    height={visibleGridStep}
                    patternUnits="userSpaceOnUse"
                  >
                    <path
                      d={`M ${visibleGridStep} 0 L 0 0 0 ${visibleGridStep}`}
                      fill="none"
                      stroke="#1f2b42"
                      strokeWidth={gridStroke}
                    />
                  </pattern>
                  <pattern
                    id="pcb-grid-major"
                    width={majorGridStep}
                    height={majorGridStep}
                    patternUnits="userSpaceOnUse"
                  >
                    <path
                      d={`M ${majorGridStep} 0 L 0 0 0 ${majorGridStep}`}
                      fill="none"
                      stroke="#2a3d5e"
                      strokeWidth={gridStroke * 1.2}
                    />
                  </pattern>
                </defs>
                {/* Keep the first click on the SVG when a zoom-out reveals
                    space beyond the last painted viewport. */}
                {denseBoard && <rect x={viewport.x - PCB_WIDTH / MIN_CANVAS_ZOOM} y={viewport.y - PCB_HEIGHT / MIN_CANVAS_ZOOM}
                  width={2 * PCB_WIDTH / MIN_CANVAS_ZOOM} height={2 * PCB_HEIGHT / MIN_CANVAS_ZOOM} fill="none" pointerEvents="all" />}
                {!glTracks && backArtwork}
                {!glVias && partArtwork}
                {boardAboveHandles}

                {!viewOnly && controller.selectedSegmentEndpoints
                  .filter((handle) => !controller.routeDragRemovedIds.includes(handle.id))
                  .map((handle, index) => {
                  const isHovered = hoveredEndpointHandle !== null
                    && hoveredEndpointHandle.kind === handle.kind
                    && hoveredEndpointHandle.id === handle.id
                    && hoveredEndpointHandle.endpoint === handle.endpoint
                    && controller.activeTool === 'move'
                    && controller.routeDragRemovedIds.length === 0;
                  return (
                    <circle
                      key={`${handle.kind}-${handle.id}-${handle.endpoint}-${index}`}
                      cx={handle.x}
                      cy={handle.y}
                      r={isHovered ? handleRadius * 1.35 : handleRadius}
                      strokeWidth={handleStroke}
                      className={isHovered ? 'pcb-segment-handle pcb-segment-handle-hovered' : 'pcb-segment-handle'}
                      onMouseDown={(event) => {
                        if (event.button !== 0 || event.shiftKey) return;
                        event.stopPropagation();
                        setHoveredEndpointHandle(null);
                        controller.startSegmentEndpointDrag({ kind: handle.kind, id: handle.id, endpoint: handle.endpoint as 'start' | 'end' });
                      }}
                    />
                  );
                })}

                {/* Cross-probe pulse around the parts the schematic pointed at. */}
                {crossProbe ? (
                  <g key={crossProbe.nonce} pointerEvents="none">
                    {controller.parts
                      .filter((part) => crossProbe.partIds.includes(part.id))
                      .flatMap((part) => {
                        const box = controller.partWorldBounds(part);
                        return [0, 1].map((ring) => (
                          <rect
                            key={`${part.id}-${ring}`}
                            x={box.x1 - 3}
                            y={box.y1 - 3}
                            width={box.x2 - box.x1 + 6}
                            height={box.y2 - box.y1 + 6}
                            rx={3}
                            className="pcb-crossprobe-ring"
                            style={{ animationDelay: `${ring * 0.45}s` }}
                          />
                        ));
                      })}
                  </g>
                ) : null}

                {analysis && <g className="pcb-analysis-overlay" opacity={analysisOpacity}>
                  {analysisKind === 'dc' && <PcbDcOverlay state={dc} />}
                  {analysisKind === 'thermal' && <PcbThermalOverlay state={thermal} />}
                  {analysisKind === 'radiation' && radiationVisible && <PcbRadiationOverlay state={emc} radius={radiationRadius} />}
                </g>}
                {/* Pin-1 dots: a fixed few pixels at any zoom, so they sit outside
                    the zoom-independent board memo and cost one circle a part. */}
                {partText.pin1Marks ? (
                  <g className="pcb-pin1-marks" pointerEvents="none">
                    {pin1Marks.map((mark) => (
                      <circle key={mark.key} cx={mark.x} cy={mark.y} r={pin1MarkRadius} className="pcb-pin1-mark" />
                    ))}
                  </g>
                ) : null}

                {/* Unrouted connections over all board content — copper, parts and
                    silk — so a missing link is never hidden under what it joins.
                    Only the live editing overlays below draw above it, and it
                    never takes a click away from what it covers. */}
                {controller.visibleLayers.has('board_outline') && controller.outlinePath ? <path className="pcb-native-outline" d={controller.outlinePath} fill="none" stroke="#e2e8f0" strokeWidth={1.5*cursorScale} pointerEvents="none"/>:null}
                {controller.activeTool==='outline'?<g className="pcb-outline-draft">
                  {controller.outlineTool.draftPath?<path data-testid="outline-preview" d={controller.outlineTool.draftPath} fill="#35c4bd0c" stroke="#35c4bd" strokeWidth={2*cursorScale} strokeDasharray={`${8*cursorScale} ${4*cursorScale}`} pointerEvents="none"/>:null}
                  {controller.outlineTool.draft.kind==='polygon'?<>
                    {controller.outlineTool.drawing?<polyline points={controller.outlineTool.draft.vertices.map(v=>v.point.join(',')).join(' ')} fill="none" stroke="#35c4bd" strokeWidth={2*cursorScale} pointerEvents="none"/>:null}
                    {!controller.outlineTool.drawing && controller.outlineTool.draft.vertices.length>=3?controller.outlineTool.draft.vertices.map((vertex,index,vertices)=>{
                      const next=vertices[(index+1)%vertices.length];
                      return <line
                        key={`edge-${index}`}
                        data-outline-edge={index+1}
                        x1={vertex.point[0]}
                        y1={vertex.point[1]}
                        x2={next.point[0]}
                        y2={next.point[1]}
                        stroke="transparent"
                        strokeWidth={12*cursorScale}
                        style={{cursor:outlineEdgeCursor(vertex.point,next.point)}}
                      />;
                    }):null}
                    {controller.outlineTool.draft.vertices.map((vertex,index)=><g key={index} onMouseDown={event=>{
                      if(event.button!==0||controller.outlineTool.busy)return;
                      event.stopPropagation();
                      if(controller.outlineTool.drawing&&index===0&&controller.outlineTool.draft.kind==='polygon'&&controller.outlineTool.draft.vertices.length>=3){
                        controller.outlineTool.setDrawing(false);
                      }else if(!controller.outlineTool.drawing){
                        controller.outlineTool.beginDrag({kind:'vertex',index},vertex.point);
                      }else{
                        controller.outlineTool.setSelectedVertex(index);
                      }
                    }}>
                      <circle cx={vertex.point[0]} cy={vertex.point[1]} r={6*cursorScale} fill={controller.outlineTool.selectedVertex===index?'#f1b45a':'#142f34'} stroke="#f1b45a" strokeWidth={1.5*cursorScale} style={{cursor:controller.outlineTool.drawing?'pointer':'move'}} data-outline-vertex={index+1}/>
                      <text x={vertex.point[0]+10*cursorScale} y={vertex.point[1]-10*cursorScale} fill="#f1b45a" fontSize={12*cursorScale} pointerEvents="none">{index+1}</text>
                    </g>)}
                  </>:<>
                    <circle
                      data-outline-circle-edge="true"
                      cx={controller.outlineTool.draft.center[0]}
                      cy={controller.outlineTool.draft.center[1]}
                      r={controller.outlineTool.draft.radius}
                      fill="none"
                      stroke="transparent"
                      strokeWidth={12*cursorScale}
                      style={{cursor:'ew-resize'}}
                    />
                    <circle
                      data-outline-circle-center="true"
                      cx={controller.outlineTool.draft.center[0]}
                      cy={controller.outlineTool.draft.center[1]}
                      r={6*cursorScale}
                      fill="#f1b45a"
                      stroke="#142f34"
                      strokeWidth={1.5*cursorScale}
                      style={{cursor:'move'}}
                      onMouseDown={event=>{
                        if(event.button!==0||controller.outlineTool.busy)return;
                        event.stopPropagation();
                        if(controller.outlineTool.draft.kind==='circle'){
                          controller.outlineTool.beginDrag({kind:'circle-center'},controller.outlineTool.draft.center);
                        }
                      }}
                    />
                  </>}
                </g>:null}
                {controller.activeTool === 'zone' && controller.zoneTool.draft ? (() => {
                  const preview = zoneDraftPreview(controller.zoneTool.draft, controller.cursor);
                  if (preview.length === 0) return null;
                  const color = layerColor(controller.zoneTool.settings?.layer ?? controller.activeLayer);
                  return (
                    <g className="pcb-zone-draft" pointerEvents="none">
                      <polygon points={preview.map((p) => p.join(',')).join(' ')} fill={color} fillOpacity={0.12} stroke={color} strokeWidth={2 * cursorScale} strokeDasharray={`${8 * cursorScale} ${4 * cursorScale}`} />
                      {controller.zoneTool.draft.points.map((p, index) => (
                        <circle key={index} cx={p[0]} cy={p[1]} r={5 * cursorScale} fill="#142f34" stroke={color} strokeWidth={1.5 * cursorScale} />
                      ))}
                    </g>
                  );
                })() : null}
                {controller.zoneTool.editingOutline.length > 0
                  && !(controller.zoneTool.editingZoneId && importedZoneIds.has(controller.zoneTool.editingZoneId)) ? (
                  <g className="pcb-zone-edit">
                    <polygon
                      points={controller.zoneTool.editingOutline.map((p) => p.join(',')).join(' ')}
                      fill="none"
                      stroke="#f1b45a"
                      strokeWidth={2 * cursorScale}
                      strokeDasharray={`${8 * cursorScale} ${4 * cursorScale}`}
                      pointerEvents="none"
                    />
                    {controller.zoneTool.editingOutline.map((p, index) => (
                      <circle
                        key={index}
                        data-zone-vertex={index}
                        cx={p[0]}
                        cy={p[1]}
                        r={6 * cursorScale}
                        fill="#142f34"
                        stroke="#f1b45a"
                        strokeWidth={1.5 * cursorScale}
                        style={{ cursor: 'move' }}
                        onMouseDown={(event) => {
                          if (event.button !== 0) return;
                          event.stopPropagation();
                          controller.zoneTool.beginVertexDrag(index);
                        }}
                      />
                    ))}
                  </g>
                ) : null}
                <g className="pcb-ratsnest" pointerEvents="none">
                  {controller.ratsnestLines
                    .slice()
                    .sort((a, b) => Number(routingHighlightActive ? a.netName === routingNetName : controller.selectedPartNetNames.has(a.netName)) - Number(routingHighlightActive ? b.netName === routingNetName : controller.selectedPartNetNames.has(b.netName)))
                    .map((line) => {
                      const selectedNet = !routingHighlightActive && controller.selectedPartNetNames.has(line.netName);
                      return <line
                        key={line.key}
                        data-net={line.netName}
                        className={selectedNet ? 'pcb-ratsnest-highlighted' : undefined}
                        x1={line.x1}
                        y1={line.y1}
                        x2={line.x2}
                        y2={line.y2}
                        stroke={routingHighlightActive && line.netName === routingNetName ? '#f0abfc' : selectedNet ? '#d8e5ec' : '#64748b'}
                        strokeWidth={selectedNet ? 1.5 * cursorScale : ratsnestStroke}
                        strokeDasharray={ratsnestDash}
                        opacity={routingHighlightActive ? (line.netName === routingNetName ? 0.95 : 0.1) : selectedNet ? 0.95 : controller.selectedPartNetNames.size > 0 ? 0.65 : 0.85}
                      />;
                    })}

                </g>

                {controller.routingAnchors.map((anchor) => (
                  <circle
                    key={`route-anchor-${anchor.key}-${anchor.x}-${anchor.y}`}
                    cx={anchor.x}
                    cy={anchor.y}
                    r={anchorHighlightRadius}
                    strokeWidth={anchorHighlightStroke}
                    className="pcb-route-anchor-ring"
                    pointerEvents="none"
                  />
                ))}
                {controller.busAnchors.map((anchor, index) => (
                  <g key={`bus-anchor-${anchor.key}-${index}`} pointerEvents="none">
                    <circle cx={anchor.x} cy={anchor.y} r={anchorHighlightRadius} strokeWidth={anchorHighlightStroke} className="pcb-route-anchor-ring" />
                    <text x={anchor.x + anchorHighlightRadius} y={anchor.y - anchorHighlightRadius} fill="#f0abfc" fontSize={Math.max(10, 12 * cursorScale)}>{index + 1}</text>
                  </g>
                ))}

                {controller.activeTool === 'text' && controller.cursor && !controller.textTool.busy ? (() => {
                  const text = controller.textTool.at(controller.cursor.x,controller.cursor.y);
                  return text ? <g className="pcb-text-preview" pointerEvents="none" opacity={0.7}>
                    {text.strokes.map((stroke,i)=><polyline key={i} points={stroke.points.map(([x,y])=>`${x},${y}`).join(' ')} fill="none" stroke={layerColor(controller.activeLayer)} strokeWidth={stroke.width} strokeLinecap="round" strokeLinejoin="round" />)}
                  </g> : null;
                })() : null}

                {/* Draw a KiCad-style true clearance boundary around route candidates
                    and any armed pending via: a uniform translucent band plus a
                    crisp outer contour at exact clearance from the centerline. */}
                {(() => {
                  const viaPreview = controller.activeTool === 'route' ? controller.pendingViaPreview : null;
                  const showRouteClearance = (controller.activeTool === 'route' || controller.routeDragRemovedIds.length > 0) && controller.previewSegments.length > 0;
                  const bands = showRouteClearance
                    ? controller.previewSegments.flatMap((segment) => {
                      const traceW = 'width' in segment && typeof segment.width === 'number' && segment.width > 0
                        ? segment.width
                        : controller.traceWidth;
                      const segNet = 'netName' in segment && typeof segment.netName === 'string'
                        ? segment.netName
                        : routingNetName;
                      const clearance = resolveRouteClearance(controller.designRules.config, segNet);
                      const outerW = clearance > 0 ? traceW + 2 * clearance : 0;
                      return outerW > 0 ? traceChords(segment).map(t => ({ ...t, outerW })) : [];
                    })
                    : [];
                  const viaClearance = viaPreview
                    ? Math.max(
                      controller.designRules.config?.min_via_track_clearance ?? 0,
                      controller.designRules.config?.min_via_pad_clearance ?? 0,
                      controller.designRules.config?.min_via_clearance ?? 0,
                      resolveRouteClearance(controller.designRules.config, routingNetName),
                    )
                    : 0;
                  const viaOuterR = viaPreview ? viaPreview.diameter / 2 + viaClearance : 0;
                  if (!bands.length && viaOuterR <= 0) return null;
                  const outlinePx = Math.max(0.25, 1.1 * cursorScale);
                  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
                  for (const band of bands) {
                    const r = band.outerW / 2;
                    minX = Math.min(minX, band.x1 - r, band.x2 - r);
                    minY = Math.min(minY, band.y1 - r, band.y2 - r);
                    maxX = Math.max(maxX, band.x1 + r, band.x2 + r);
                    maxY = Math.max(maxY, band.y1 + r, band.y2 + r);
                  }
                  if (viaPreview && viaOuterR > 0) {
                    minX = Math.min(minX, viaPreview.x - viaOuterR);
                    minY = Math.min(minY, viaPreview.y - viaOuterR);
                    maxX = Math.max(maxX, viaPreview.x + viaOuterR);
                    maxY = Math.max(maxY, viaPreview.y + viaOuterR);
                  }
                  const pad = outlinePx + 2;
                  minX -= pad;
                  minY -= pad;
                  maxX += pad;
                  maxY += pad;
                  const boxW = maxX - minX;
                  const boxH = maxY - minY;
                  return (
                    <g pointerEvents="none">
                      <defs>
                        <mask
                          id="pcb-route-clearance-outline-mask"
                          maskUnits="userSpaceOnUse"
                          x={minX}
                          y={minY}
                          width={boxW}
                          height={boxH}
                        >
                          {bands.map((band, index) => (
                            <line
                              key={`mask-outer-${index}`}
                              x1={band.x1}
                              y1={band.y1}
                              x2={band.x2}
                              y2={band.y2}
                              stroke="white"
                              strokeWidth={band.outerW}
                              strokeLinecap="round"
                            />
                          ))}
                          {viaPreview && viaOuterR > 0 ? (
                            <circle
                              cx={viaPreview.x}
                              cy={viaPreview.y}
                              r={viaOuterR}
                              fill="white"
                            />
                          ) : null}
                          {bands.map((band, index) => (
                            <line
                              key={`mask-inner-${index}`}
                              x1={band.x1}
                              y1={band.y1}
                              x2={band.x2}
                              y2={band.y2}
                              stroke="black"
                              strokeWidth={Math.max(0, band.outerW - 2 * outlinePx)}
                              strokeLinecap="round"
                            />
                          ))}
                          {viaPreview && viaOuterR > outlinePx ? (
                            <circle
                              cx={viaPreview.x}
                              cy={viaPreview.y}
                              r={viaOuterR - outlinePx}
                              fill="black"
                            />
                          ) : null}
                        </mask>
                      </defs>
                      <g className="pcb-route-clearance-fill" opacity="0.14">
                        {bands.map((band, index) => (
                          <line
                            key={`clearance-fill-${index}`}
                            x1={band.x1}
                            y1={band.y1}
                            x2={band.x2}
                            y2={band.y2}
                            stroke="#cbd5e1"
                            strokeWidth={band.outerW}
                            strokeLinecap="round"
                          />
                        ))}
                        {viaPreview && viaOuterR > 0 ? (
                          <circle
                            cx={viaPreview.x}
                            cy={viaPreview.y}
                            r={viaOuterR}
                            fill="#cbd5e1"
                          />
                        ) : null}
                      </g>
                      <rect
                        className="pcb-route-preview-halo"
                        x={minX}
                        y={minY}
                        width={boxW}
                        height={boxH}
                        fill="#cbd5e1"
                        fillOpacity="0.72"
                        mask="url(#pcb-route-clearance-outline-mask)"
                      />
                    </g>
                  );
                })()}
                {controller.previewSegments.map((segment, index) => (
                  <path
                    key={`preview-${index}`}
                    className="pcb-route-preview"
                    d={traceCommand(segment)}
                    fill="none"
                    stroke={layerColor('layer' in segment ? String(segment.layer) : controller.activeLayer)}
                    strokeWidth={'width' in segment && typeof segment.width === 'number' ? Math.max(1.25, segment.width) : (controller.activeTool === 'route' ? Math.max(1.25, controller.traceWidth) : 1.25)}
                    strokeOpacity={'netName' in segment && segment.netName ? 0.92 : (controller.activeTool === 'route' ? 0.92 : 0.62)}
                    strokeLinecap="round"
                  />
                ))}
                {!viewOnly && controller.activeTool === 'route' && controller.curveMode === 'bezier' && controller.pendingStart && controller.bezierEnd && (
                  <BezierHandles start={controller.pendingStart} end={controller.bezierEnd} scale={screenUnitsPerPixel}
                    handles={controller.bezierHandles} update={controller.setBezierHandles} blocked={controller.bezierBlocked} />
                )}
                {controller.activeTool === 'route' && controller.pendingViaPreview ? (
                  <g className="pcb-route-via-preview" pointerEvents="none">
                    {controller.pendingViaPreview.violation ? (
                      <circle
                        cx={controller.pendingViaPreview.x}
                        cy={controller.pendingViaPreview.y}
                        r={controller.pendingViaPreview.diameter / 2 + Math.max(1.0, controller.pendingViaPreview.violation.required)}
                        fill="rgba(239, 68, 68, 0.14)"
                        stroke="#ef4444"
                        strokeWidth={Math.max(0.35, 1.3 * cursorScale)}
                        strokeDasharray="1.8 1.2"
                      />
                    ) : null}
                    <circle
                      cx={controller.pendingViaPreview.x}
                      cy={controller.pendingViaPreview.y}
                      r={controller.pendingViaPreview.diameter / 2}
                      fill={controller.pendingViaPreview.violation ? '#ef4444' : layerColor(controller.pendingViaPreview.targetLayer)}
                      fillOpacity={controller.pendingViaPreview.violation ? '0.92' : '0.88'}
                      stroke={controller.pendingViaPreview.violation ? '#fecaca' : '#f8fafc'}
                      strokeWidth={Math.max(0.3, 1.2 * cursorScale)}
                    />
                    <circle
                      cx={controller.pendingViaPreview.x}
                      cy={controller.pendingViaPreview.y}
                      r={controller.pendingViaPreview.drill / 2}
                      fill="#0b1117"
                      stroke={controller.pendingViaPreview.violation ? '#fecaca' : '#e2e8f0'}
                      strokeWidth={Math.max(0.2, 0.7 * cursorScale)}
                    />
                  </g>
                ) : null}

                {controller.routeRubberBand ? (
                  <line
                    className={`pcb-route-rubberband${controller.routeRubberBand.blocked ? ' pcb-route-rubberband-blocked' : ''}`}
                    x1={controller.routeRubberBand.x1}
                    y1={controller.routeRubberBand.y1}
                    x2={controller.routeRubberBand.x2}
                    y2={controller.routeRubberBand.y2}
                    strokeWidth={Math.max(0.3, 1.2 * cursorScale)}
                    strokeDasharray={`${Math.max(1, 4 * cursorScale)} ${Math.max(1, 3 * cursorScale)}`}
                    pointerEvents="none"
                  >
                    {controller.routeRubberBand.blocked ? <title>No clear route to here</title> : null}
                  </line>
                ) : null}

                {controller.selectionBox ? (
                  <rect
                    x={Math.min(controller.selectionBox.x1, controller.selectionBox.x2)}
                    y={Math.min(controller.selectionBox.y1, controller.selectionBox.y2)}
                    width={Math.abs(controller.selectionBox.x2 - controller.selectionBox.x1)}
                    height={Math.abs(controller.selectionBox.y2 - controller.selectionBox.y1)}
                    className="pcb-marquee-box"
                  />
                ) : null}

                {/* Tune preview drawn LAST so it stays on top of parts/silk. */}
                {controller.tuneRun && controller.tunePreview ? (
                  <g className="pcb-tune-preview" pointerEvents="none">
                    <g fill={controller.tunePreview.teeth ? '#22d3ee' : '#fbbf24'} stroke="#112233" strokeWidth={screenUnitsPerPixel}>
                      <circle cx={controller.tuneRun.x0} cy={controller.tuneRun.y0} r={4 * screenUnitsPerPixel} />
                      <circle cx={controller.tuneRun.x1} cy={controller.tuneRun.y1} r={4 * screenUnitsPerPixel} />
                    </g>
                    {controller.tunePreview.teeth > 0 && <polyline
                      points={controller.tunePreview.pts
                        .map((p) => `${p[0].toFixed(2)},${p[1].toFixed(2)}`)
                        .join(' ')}
                      fill="none"
                      stroke="#22d3ee"
                      strokeWidth={Math.max(2.6, controller.tuneRun.width)}
                      strokeLinecap="round"
                      strokeLinejoin="round"
                    />}
                  </g>
                ) : null}

                {visibleBoardMarkers
                  .filter((marker) => !drcHighlight || Math.hypot(marker.x - drcHighlight.x, marker.y - drcHighlight.y) > 0.5)
                  .map((marker) => {
                  const r = Math.max(1.8, viewport.width * 0.0085);
                  const color = marker.severity === 'error' ? '#ff2a55' : marker.severity === 'warning' ? '#ff2ea6' : '#00e5ff';
                  const fontSize = Math.max(2.6, r * 1.15);
                  return (
                    <g
                      key={marker.id}
                      className={`pcb-issue-pin pcb-issue-pin-${marker.severity}`}
                      onPointerDown={(event) => event.stopPropagation()}
                      onClick={(event) => {
                        event.stopPropagation();
                        handleSelectDrcIssue(marker.primaryIssue);
                      }}
                    >
                      <title>{marker.count > 1 ? `(${uiText(`${marker.count}件`, `${marker.count}`)}) ${marker.primaryIssue.message}` : marker.primaryIssue.message}</title>
                      <circle
                        cx={marker.x}
                        cy={marker.y}
                        r={r}
                        fill="rgba(6, 10, 16, 0.58)"
                        stroke="rgba(6, 10, 16, 0.9)"
                        strokeWidth={2.4}
                        vectorEffect="non-scaling-stroke"
                      />
                      <circle
                        cx={marker.x}
                        cy={marker.y}
                        r={r}
                        fill={color}
                        fillOpacity={0.14}
                        stroke={color}
                        strokeWidth={1.35}
                        vectorEffect="non-scaling-stroke"
                      />
                      <circle cx={marker.x} cy={marker.y} r={Math.max(0.35, r * 0.28)} fill="#ffffff" />
                      {marker.count > 1 ? (
                        <g pointerEvents="none">
                          <circle
                            cx={marker.x + r * 0.9}
                            cy={marker.y - r * 0.9}
                            r={r * 0.65}
                            fill="#0f172a"
                            stroke={color}
                            strokeWidth={1.1}
                            vectorEffect="non-scaling-stroke"
                          />
                          <text
                            x={marker.x + r * 0.9}
                            y={marker.y - r * 0.9}
                            textAnchor="middle"
                            dominantBaseline="central"
                            fill="#ffffff"
                            fontSize={fontSize * 0.8}
                            fontWeight={600}
                          >
                            {marker.count}
                          </text>
                        </g>
                      ) : null}
                    </g>
                  );
                })}

                {drcHighlight && showDrc ? (() => {
                  const r = Math.max(2.6, viewport.width * 0.015);
                  const inner = r * 1.25;
                  const outer = r * 2.45;
                  const infoColor = drcPanelMode === 'pcba' ? '#00e5ff' : '#22c55e';
                  const color = drcHighlight.severity === 'error' ? '#ff2a55' : drcHighlight.severity === 'warning' ? '#ff2ea6' : infoColor;
                  return (
                    <g className={`pcb-drc-marker pcb-drc-marker-${drcHighlight.severity}`} pointerEvents="none">
                      <circle cx={drcHighlight.x} cy={drcHighlight.y} r={r} fill="none" stroke="rgba(6, 10, 16, 0.88)" strokeWidth={3.4} vectorEffect="non-scaling-stroke" />
                      <line x1={drcHighlight.x - outer} y1={drcHighlight.y} x2={drcHighlight.x - inner} y2={drcHighlight.y} stroke="rgba(6, 10, 16, 0.88)" strokeWidth={3.0} vectorEffect="non-scaling-stroke" />
                      <line x1={drcHighlight.x + inner} y1={drcHighlight.y} x2={drcHighlight.x + outer} y2={drcHighlight.y} stroke="rgba(6, 10, 16, 0.88)" strokeWidth={3.0} vectorEffect="non-scaling-stroke" />
                      <line x1={drcHighlight.x} y1={drcHighlight.y - outer} x2={drcHighlight.x} y2={drcHighlight.y - inner} stroke="rgba(6, 10, 16, 0.88)" strokeWidth={3.0} vectorEffect="non-scaling-stroke" />
                      <line x1={drcHighlight.x} y1={drcHighlight.y + inner} x2={drcHighlight.x} y2={drcHighlight.y + outer} stroke="rgba(6, 10, 16, 0.88)" strokeWidth={3.0} vectorEffect="non-scaling-stroke" />

                      <circle cx={drcHighlight.x} cy={drcHighlight.y} r={r} fill="none" stroke={color} strokeWidth={1.6} vectorEffect="non-scaling-stroke" />
                      <line x1={drcHighlight.x - outer} y1={drcHighlight.y} x2={drcHighlight.x - inner} y2={drcHighlight.y} stroke="#ffffff" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
                      <line x1={drcHighlight.x + inner} y1={drcHighlight.y} x2={drcHighlight.x + outer} y2={drcHighlight.y} stroke="#ffffff" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
                      <line x1={drcHighlight.x} y1={drcHighlight.y - outer} x2={drcHighlight.x} y2={drcHighlight.y - inner} stroke="#ffffff" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
                      <line x1={drcHighlight.x} y1={drcHighlight.y + inner} x2={drcHighlight.x} y2={drcHighlight.y + outer} stroke="#ffffff" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
                      <circle cx={drcHighlight.x} cy={drcHighlight.y} r={Math.max(0.5, viewport.width * 0.0025)} fill="#ffffff" />
                    </g>
                  );
                })() : null}
              </svg>
              </div>
              <svg className="pcb-cursor-overlay" aria-hidden="true"
                viewBox={boardViewBox}>
                <g ref={crosshair} data-snap-cursor="" className={`pcb-snap-cursor pcb-snap-cursor-${controller.activeTool}`} pointerEvents="none">
                  {/* Keep the snap point in board coordinates and the glyph in CSS pixels. */}
                  <path d="M-12 0H12 M0 -12V12" transform={`scale(${screenUnitsPerPixel})`}
                    vectorEffect="non-scaling-stroke" fill="none" />
                </g>
              </svg>
              </div>
              </CopperView.Provider>
              <PcbAnalysisProbe canvasRef={canvasRef} kind={analysisKind} dc={dc} thermal={thermal} emc={emc} radiationVisible={radiationVisible} radius={radiationRadius} enabled={analysis && analysisOpacity > 0 && !analysisPanelOpen && !analysisResultsOpen} viewKey={`${viewport.x}:${viewport.y}:${viewport.width}:${viewport.height}`} />

              {/* HUD as an HTML overlay so it is always readable and on top. */}
              {controller.tuneRun && controller.tuneHud ? (
                (() => {
                  const rect = canvasRef.current?.getBoundingClientRect();
                  const hudX = (controller.tuneRun.x0 + controller.tuneRun.x1) / 2;
                  const hudY = (controller.tuneRun.y0 + controller.tuneRun.y1) / 2;
                  const screenX = rect
                    ? rect.left + ((hudX - viewport.x) / viewport.width) * rect.width
                    : 0;
                  const screenY = rect
                    ? rect.top + ((hudY - viewport.y) / viewport.height) * rect.height
                    : 0;
                  return (
                    <div className="pcb-tune-hud-overlay" style={{ left: screenX, top: screenY }}>
                      <span className="pcb-tune-hud-current">{controller.tuneHud.current.toFixed(1)}</span>
                      {controller.tuneHud.target === 0 ? ' mm' : <>
                      <span className="pcb-tune-hud-target"> / {controller.tuneHud.target.toFixed(1)}mm</span>
                      <span
                        className={
                          controller.tuneHud.delta >= 0 ? 'pcb-tune-hud-delta-pos' : 'pcb-tune-hud-delta-neg'
                        }
                      >
                        {' '}Δ{controller.tuneHud.delta >= 0 ? '+' : ''}
                        {controller.tuneHud.delta.toFixed(1)}
                      </span></>}
                    </div>
                  );
                })()
              ) : null}

              {sharedItems.length > 0 ? (
                <div className="pcb-selection-summary" role="status" aria-label="PCB selection">
                  <strong>{uiText(`${sharedItems.length}件選択中`, `${sharedItems.length} selected`)}</strong>
                  <span>{selectionKinds.join(' · ')}</span>
                </div>
              ) : null}

              {!viewOnly && showSelectionFilter ? (
                <div className="pcb-select-filter" role="group" aria-label="Selection Filter">
                  <span className="pcb-select-filter-title">{uiText('選択フィルター', 'Selection filter')}</span>
                  <label className="pcb-select-filter-row pcb-select-filter-all">
                    <input
                      type="checkbox"
                      checked={allSelectable}
                      ref={(element) => {
                        if (element) {
                          element.indeterminate = !allSelectable && !noneSelectable;
                        }
                      }}
                      onChange={(event) => controller.setAllSelectionFilter(event.target.checked)}
                    />
                    <span>{uiText('すべて', 'All')}</span>
                  </label>
                  {selectionFilterRows.map((row) => (
                    <label key={row.kind} className="pcb-select-filter-row">
                      <input
                        type="checkbox"
                        checked={controller.selectionFilter[row.kind]}
                        onChange={() => controller.toggleSelectionFilter(row.kind)}
                      />
                      <span>{row.label}</span>
                    </label>
                  ))}
                </div>
              ) : null}
            </div>

            {props.readOnly && <aside className="pcb-right-nav" aria-label={uiText('表示レイヤー', 'Visible layers')}><PcbLayerPanel layers={controller.layers} activeLayer={controller.activeLayer} onSelect={controller.selectLayer} onToggle={controller.toggleLayer} /></aside>}
            {!viewOnly && <PcbInspector
              activeTool={controller.activeTool}
              contextKey={controller.activeTool !== 'move' ? controller.activeTool : controller.textTool.editingText?.id ?? controller.zoneTool.editingZoneId ?? controller.selectedPart?.id ?? ''}
              activeLayer={controller.activeLayer}
              layerIds={controller.layers.map(layer => layer.id)}
              onSelectLayer={controller.selectLayer}
              layers={<PcbLayerPanel layers={controller.layers} activeLayer={controller.activeLayer} onSelect={controller.selectLayer} onToggle={controller.toggleLayer} />}
              display={<>
              <h4 className="pcb-right-nav-subtitle">{uiText('描画方式', 'Renderer')}</h4>
              <div className="pcb-layer-list">
                <button type="button" className="pcb-layer-button" aria-pressed={gpu}
                  title={glFailed
                    ? uiText('GPUを利用できないためSVGで表示しています。クリックで再試行します。', 'GPU unavailable. Using SVG. Click to retry.')
                    : uiText('配線・ビア・ベタ・パッドのGPU描画。透過表示や選択時はSVGを使用します。', 'GPU traces, vias, pours and pads. Selection and see-through use SVG.')}
                  onClick={toggleGPU}>
                  <span className="pcb-layer-button-name">WebGL 2</span>
                  <span className={`pcb-layer-visibility ${gpu ? 'pcb-layer-visibility-on' : 'pcb-layer-visibility-off'}`}>
                    {glFailed ? 'SVG' : gpu ? 'ON' : 'OFF'}
                  </span>
                </button>
              </div>
              <h4 className="pcb-right-nav-subtitle">{uiText('パーツ表示', 'Part display')}</h4>
              <div className="pcb-layer-list" role="group" aria-label="Part text">
                {(
                  [
                    ['front', uiText('表の部品', 'Front parts')],
                    ['back', uiText('裏の部品', 'Back parts')],
                  ] as const
                ).map(([side, label]) => (
                  <button
                    key={side}
                    type="button"
                    className="pcb-layer-button"
                    aria-pressed={controller.partSides[side]}
                    onClick={() => controller.togglePartSide(side)}
                  >
                    <span className="pcb-layer-button-name">{label}</span>
                    <span className={`pcb-layer-visibility ${controller.partSides[side] ? 'pcb-layer-visibility-on' : 'pcb-layer-visibility-off'}`}>
                      {controller.partSides[side] ? 'ON' : 'OFF'}
                    </span>
                  </button>
                ))}
                {(
                  [
                    ['refdes', uiText('リファレンス', 'RefDes')],
                    ['footprint', uiText('フットプリント名', 'Footprint')],
                    ['padNumbers', uiText('パッド番号', 'Pad numbers')],
                    ['netNames', uiText('ネット名', 'Net names')],
                  ] as const
                ).map(([key, label]) => (
                  <button
                    key={key}
                    type="button"
                    className="pcb-layer-button"
                    aria-pressed={partText[key]}
                    onClick={() => togglePartText(key)}
                  >
                    <span className="pcb-layer-button-name">{label}</span>
                    <span className={`pcb-layer-visibility ${partText[key] ? 'pcb-layer-visibility-on' : 'pcb-layer-visibility-off'}`}>
                      {partText[key] ? 'ON' : 'OFF'}
                    </span>
                  </button>
                ))}
              </div>
              <h4 className="pcb-right-nav-subtitle">{uiText('ビア表示', 'Via display')}</h4>
              <div className="pcb-layer-list" role="group" aria-label="Via display">
                {VIA_DISPLAY_KINDS.map(({ kind, label, enLabel, color }) => {
                  const on = controller.viaDisplay[kind];
                  const kindLabel = uiText(label, enLabel);
                  return (
                    <button
                      key={kind}
                      type="button"
                      className="pcb-layer-button"
                      aria-pressed={on}
                      title={uiText(
                        `${label}を${on ? '非表示' : '表示'}にする。ブラインド/ベリードとマイクロは、つなぐ最初と最後の層の色で塗り分けます`,
                        `${on ? 'Hide' : 'Show'} ${enLabel}. Blind/buried and microvias are colored by their start and end layers.`,
                      )}
                      onClick={() => controller.setViaDisplay((previous) => ({ ...previous, [kind]: !previous[kind] }))}
                    >
                      <span className="pcb-layer-button-name">
                        <i aria-hidden="true" className="pcb-via-kind-swatch" style={{ color }} />
                        {kindLabel}
                      </span>
                      <span className={`pcb-layer-visibility ${on ? 'pcb-layer-visibility-on' : 'pcb-layer-visibility-off'}`}>
                        {on ? 'ON' : 'OFF'}
                      </span>
                    </button>
                  );
                })}
                <button
                  type="button"
                  className="pcb-layer-button"
                  aria-pressed={controller.viaDisplay.dimOffLayer}
                  title={uiText(
                    '作業レイヤーに届かないビアを暗く描く（KiCad のハイコントラスト表示）',
                    'Dim vias that do not reach the active layer (KiCad high-contrast mode)',
                  )}
                  onClick={() => controller.setViaDisplay((previous) => ({ ...previous, dimOffLayer: !previous.dimOffLayer }))}
                >
                  <span className="pcb-layer-button-name">{uiText('作業層以外のビアを暗く', 'Dim vias outside the active layer')}</span>
                  <span className={`pcb-layer-visibility ${controller.viaDisplay.dimOffLayer ? 'pcb-layer-visibility-on' : 'pcb-layer-visibility-off'}`}>
                    {controller.viaDisplay.dimOffLayer ? 'ON' : 'OFF'}
                  </span>
                </button>
              </div>
              <h4 className="pcb-right-nav-subtitle">{uiText('ベタ表示', 'Zone display')}</h4>
              <div className="pcb-layer-list" role="group" aria-label="Pour display">
                {(
                  [
                    [
                      uiText('ベタ接続マーカー', 'Zone entry markers'),
                      uiText('ベタだけに接続する配線端に印を付ける', 'Mark trace ends that connect only to a zone pour'),
                      controller.pourEntryMarkers,
                      controller.setPourEntryMarkers,
                    ],
                    [
                      uiText('アクティブ層ベタを不透明', 'Solid active-layer zones'),
                      uiText(
                        'アクティブ層のベタを配線と同じ不透明度で描く（KiCad の塗りつぶしゾーン）',
                        'Draw active-layer zones opaque like tracks (KiCad solid zones)',
                      ),
                      controller.solidActivePours,
                      controller.setSolidActivePours,
                    ],
                  ] as Array<[string, string, boolean, (next: boolean) => void]>
                ).map(([label, title, on, set]) => (
                  <button
                    key={label}
                    type="button"
                    className="pcb-layer-button"
                    aria-pressed={on}
                    title={title}
                    onClick={() => set(!on)}
                  >
                    <span className="pcb-layer-button-name">{label}</span>
                    <span className={`pcb-layer-visibility ${on ? 'pcb-layer-visibility-on' : 'pcb-layer-visibility-off'}`}>
                      {on ? 'ON' : 'OFF'}
                    </span>
                  </button>
                ))}
              </div>
              <h4 className="pcb-right-nav-subtitle">{uiText('透過表示', 'See-through view')}</h4>
              <div className="pcb-layer-list" role="group" aria-label="See-through view">
                <button
                  type="button"
                  className="pcb-layer-button"
                  aria-pressed={seeThrough.enabled}
                  onClick={toggleSeeThrough}
                  title={uiText(`切替: ${seeThroughKey.toUpperCase()}`, `Toggle: ${seeThroughKey.toUpperCase()}`)}
                >
                  <span className="pcb-layer-button-name">{uiText('透過表示', 'See-through view')}</span>
                  <span className={`pcb-layer-visibility ${seeThrough.enabled ? 'pcb-layer-visibility-on' : 'pcb-layer-visibility-off'}`}>
                    {seeThrough.enabled ? 'ON' : 'OFF'}
                  </span>
                </button>
                {seeThrough.enabled ? (
                  <>
                    {(
                      [
                        ['tracks', uiText('配線', 'Route')],
                        ['vias', uiText('ビア', 'Via')],
                        ['pads', uiText('パッド', 'Pads')],
                        ['zones', uiText('ベタ', 'Zone')],
                        ['bodies', uiText('部品ボディ', 'Part bodies')],
                        ['inactive', uiText('非アクティブ', 'Inactive')],
                      ] as Array<[SeeThroughOpacity, string]>
                    ).map(([key, label]) => (
                      <label key={key} className="pcb-opacity-row">
                        <span>{label}</span>
                        <input
                          type="range"
                          min={0}
                          max={100}
                          step={5}
                          value={Math.round(seeThrough[key] * 100)}
                          onChange={(event) => setSeeThroughOpacity(key, Number(event.target.value) / 100)}
                        />
                        <span className="pcb-opacity-value">{Math.round(seeThrough[key] * 100)}%</span>
                      </label>
                    ))}
                    <button type="button" className="pcb-mode-button" onClick={resetSeeThrough}>
                      {uiText('既定値に戻す', 'Reset defaults')}
                    </button>
                  </>
                ) : null}
              </div>
              <p className="pcb-layer-help">{uiText('ズーム:', 'Zoom:')} {zoomLevel.toFixed(2)}{uiText('x（Shift + ホイール）', 'x (Shift + wheel)')}</p>
              <p className="pcb-layer-help">{uiText('スナップ/グリッド:', 'Snap/grid:')} {(visibleGridStep / 10).toFixed(2)} mm{autoGridSnapByZoom ? uiText('（自動）', ' (auto)') : ''}</p>
              </>}
              edit={<>
              {controller.activeTool === 'via_place' ? <><h4>{uiText('ビアを配置', 'Place a via')}</h4><p className="pcb-inspector-hint">{uiText('銅層を選び、基板上をクリックして配置します。Escで終了します。', 'Choose a copper layer and click the board to place a via. Esc to finish.')}</p></> : null}
              {controller.activeTool === 'draw_line' ? <><h4>{uiText('線を描く', 'Draw a line')}</h4><p className="pcb-inspector-hint">{uiText('作業レイヤーに始点・終点をクリックして線を描きます。Escで終了します。', 'Click start and end points on the active layer to draw a line. Esc to finish.')}</p></> : null}
              {controller.activeTool==='outline'?<PcbOutlinePanel tool={controller.outlineTool}/>:null}
              {(() => {
                const zone = controller.activeTool !== 'zone'
                  ? controller.allZones.find((candidate) => candidate.id === controller.zoneTool.editingZoneId)
                  : undefined;
                return zone ? (
                  <PcbZoneEditPanel
                    tool={controller.zoneTool}
                    zone={zone}
                    netNames={controller.netNames}
                    layerCount={controller.layerCount}
                    stale={staleZoneIds.has(zone.id)}
                    imported={importedZoneIds.has(zone.id)}
                  />
                ) : null;
              })()}
              {controller.activeTool === 'zone' ? (
                <PcbZonePanel
                  tool={controller.zoneTool}
                  netNames={controller.netNames}
                  layerCount={controller.layerCount}
                  onSettingsChange={(patch) => setPourSettings((current) => ({ ...current, ...patch }))}
                />
              ) : null}
              {controller.textTool.enabled ? <PcbTextPanel tool={controller.textTool} layer={controller.activeLayer} onDelete={controller.deleteSelectedItem} /> : null}
              {controller.activeTool === 'route' ? (
                <>
                  <p className="pcb-layer-help">{uiText('バス配線: Shift＋クリックで開始パッドを複数選び、クリックで一括配線。Escで終了。', 'Bus routing: Shift+click start pads, then click to route together. Esc to finish.')}</p>
                  <p className="pcb-layer-help">{uiText('まとめて移動: Moveで配線を複数選択し、Routeでつかんでドラッグ。', 'Group drag: select traces in Move mode, then grab and drag in Route mode.')}</p>
                  <h4 className="pcb-right-nav-subtitle">{uiText('配線モード', 'Routing mode')}</h4>
                  <div className="pcb-mode-row">
                    {routeModes.map((mode) => (
                      <button
                        key={mode.id}
                        type="button"
                        className={`pcb-mode-button ${!controller.curveMode && controller.routeMode === mode.id ? 'pcb-mode-button-active' : ''}`}
                        onClick={() => { controller.setCurveMode(null); controller.setRouteMode(mode.id); }}
                      >
                        {mode.label}
                      </button>
                    ))}
                  </div>
                  <div className="pcb-mode-row" style={{ gridTemplateColumns: '1fr 1fr 1fr', marginTop: 6 }}>
                    {(['arc', 'rounded', 'bezier'] as const).map((mode) => (
                      <button key={mode} type="button" aria-pressed={controller.curveMode === mode}
                        className={`pcb-mode-button ${controller.curveMode === mode ? 'pcb-mode-button-active' : ''}`}
                        onClick={() => controller.setCurveMode(mode)}>
                        {mode === 'arc' ? uiText('円弧', 'Arc') : mode === 'bezier' ? uiText('ベジェ', 'Bézier') : uiText('角丸', 'Rounded')}
                      </button>
                    ))}
                  </div>
                  {controller.curveMode === 'bezier' && (
                    <div className="pcb-setting-stack">
                      <p className="pcb-layer-help">{uiText('始点と終点をクリックし、水色の丸をドラッグして調整。Enter で確定、Esc で中止。', 'Click start and end, then drag the cyan handles. Enter to commit, Esc to cancel.')}</p>
                      <div className="pcb-mode-row" style={{ gridTemplateColumns: '1fr 1fr 1fr' }}>
                        <button type="button" className="pcb-mode-button" onClick={() => controller.setBezierHandles(sBend)}>{uiText('S字', 'S-bend')}</button>
                        <button type="button" className="pcb-mode-button" onClick={() => controller.setBezierHandles(arch)}>{uiText('アーチ', 'Arch')}</button>
                        <button type="button" className="pcb-mode-button" onClick={() => controller.setBezierHandles(([a,b]) => [[a[0],-a[1]],[b[0],-b[1]]])}>{uiText('反転', 'Flip')}</button>
                      </div>
                      {controller.bezierEnd && <>
                        {controller.bezierBlocked && <p role="alert">{uiText('経路を確保できません。ハンドルか終点を調整してください。', 'No clear route. Adjust the handles or endpoint.')}</p>}
                        <button type="button" className="pcb-sync-button pcb-sync-button-primary" aria-keyshortcuts="Enter Space" onClick={controller.confirmBezier}
                          disabled={controller.bezierBlocked || !controller.previewSegments.length}>{uiText('曲線を確定', 'Commit curve')} (Enter / Space)</button>
                        <button type="button" className="pcb-mode-button" onClick={controller.resetBezierEnd}>{uiText('終点を選び直す', 'Pick another end')}</button>
                      </>}
                    </div>
                  )}
                  {controller.curveMode === 'arc' && (
                    <div className="pcb-setting-stack">
                      <label className="pcb-setting-row" htmlFor="pcb-arc-sweep">
                        <span>{uiText('中心角', 'Sweep')} {Math.abs(controller.arcSweep)}°</span>
                        <input id="pcb-arc-sweep" type="range" min={1} max={180} style={{ width: '50%' }}
                          value={Math.abs(controller.arcSweep)}
                          onChange={e => controller.setArcSweep(Math.sign(controller.arcSweep) * Number(e.target.value))} />
                      </label>
                      <button type="button" className="pcb-mode-button" onClick={() => controller.setArcSweep(-controller.arcSweep)}>
                        {controller.arcSweep > 0 ? uiText('↻ 時計回り', '↻ Clockwise') : uiText('↺ 反時計回り', '↺ Counterclockwise')}
                        {uiText('（反転）', ' · Flip')}
                      </button>
                      <p className="pcb-layer-help">{uiText('単線用。始点と終点をクリックして円弧を引きます。', 'Single track. Click the start and end to draw an arc.')}</p>
                    </div>
                  )}
                  {controller.curveMode === 'rounded' && (
                    <div className="pcb-setting-stack">
                      <label className="pcb-setting-row" htmlFor="pcb-bend-radius">
                        <span>{uiText('最大半径 (mm)', 'Max radius (mm)')}</span>
                        <PcbMmInput id="pcb-bend-radius" className="pcb-setting-input"
                          value={controller.bendRadius} min={1} max={1000} onCommit={controller.setBendRadius} />
                      </label>
                      <p className="pcb-layer-help">{uiText('単線用。経路内で間隔を確保できる角だけ丸めます。', 'Single track. Rounds bends within each leg where clearance permits.')}</p>
                    </div>
                  )}
                  <h4 className="pcb-right-nav-subtitle">{uiText('配線設定', 'Routing settings')}</h4>
                  <div className="pcb-setting-stack">
                <label className="pcb-setting-row" htmlFor="pcb-trace-width">
                  <span>{uiText('配線幅 (mm)', 'Track width (mm)')}</span>
                  <PcbMmInput
                    id="pcb-trace-width"
                    className="pcb-setting-input"
                    value={controller.traceWidth}
                    min={1}
                    max={12}
                    onCommit={controller.setTraceWidth}
                  />
                </label>

                <label className="pcb-setting-toggle" htmlFor="pcb-auto-via">
                  <input
                    id="pcb-auto-via"
                    type="checkbox"
                    checked={controller.autoViaEnabled}
                    onChange={(event) => controller.setAutoViaEnabled(event.target.checked)}
                  />
                  <span>{uiText('層を切り替えたら自動でビア', 'Add via on layer change')}</span>
                </label>
                  </div>
                </>
              ) : null}
              {controller.activeTool === 'autoroute' ? <PcbAutoRoutePanel controller={controller} /> : null}
              {controller.activeTool === 'length_match' ? <PcbLengthMatchPanel controller={controller} /> : null}

              {controller.activeTool !== 'autoroute' && controller.activeTool !== 'length_match' ? (
                <>
              {/* The status line is on the canvas (pcb-canvas-status); showing
                  it here too put every message on the page twice. */}

              {controller.selectedPart ? (
                <>
                  <h4 className="pcb-right-nav-subtitle">{uiText('位置', 'Position')}</h4>
                  <div className="pcb-part-lock-row">
                    <span>
                      {controller.selectedPart.locked
                        ? `${uiText('ロック中', 'Locked')}${controller.selectedPart.lockReason ? ` — ${controller.selectedPart.lockReason}` : ''}`
                        : uiText('移動可能', 'Free to move')}
                    </span>
                    <button
                      type="button"
                      className="pcb-sync-button pcb-part-lock-button"
                      onClick={() => void controller.setSelectedPartLock(!controller.selectedPart?.locked)}
                    >
                      {controller.selectedPart.locked ? uiText('ロック解除', 'Unlock') : uiText('ロック', 'Lock')}
                    </button>
                  </div>
                  <h4 className="pcb-right-nav-subtitle">{uiText('ピンとパッドの対応', 'Pin-to-pad mapping')}</h4>
                  <div className="pcb-pin-map-panel">
                    <p className="pcb-pin-map-title">{controller.selectedPart.refdes} / {controller.selectedPart.footprint}</p>
                    {controller.selectedPartPinPadMap.length === 0 ? (
                      <p className="pcb-pin-map-empty">No pin data</p>
                    ) : (
                      <div className="pcb-pin-map-list">
                        {controller.selectedPartPinPadMap.map((row, index) => (
                          <div
                            key={`${row.pinNumber}-${index}`}
                            className={`pcb-pin-map-row ${row.matched ? '' : 'pcb-pin-map-row-miss'} ${hoveredPinNumber === row.pinNumber ? 'pcb-pin-map-row-active' : ''}`}
                            onMouseEnter={() => setHoveredPinNumber(row.matched ? row.pinNumber : null)}
                            onMouseLeave={() => setHoveredPinNumber(null)}
                          >
                            <span>{row.pinNumber}</span>
                            <span>{row.pinName}</span>
                            <span>{row.matched ? `${Math.round(row.padCenterX || 0)}, ${Math.round(row.padCenterY || 0)}` : 'no pad'}</span>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                </>
              ) : null}
                </>
              ) : null}

                {controller.activeTool === 'move' && !controller.selectedPart && !controller.textTool.enabled && !controller.zoneTool.editingZoneId ? <p className="pcb-inspector-hint">{uiText('部品を選択すると詳細を表示します。配線や外形などのツールを選ぶと、その編集設定に切り替わります。', 'Select a part to see its properties, or choose a tool to edit its settings.')}</p> : null}
              {controller.allZones.length > 0 ? (
                <section aria-label={uiText('ゾーンの充填', 'Zone fill')}>
                  <h4 className="pcb-right-nav-subtitle">{uiText('ベタの充填', 'Zone fill')}</h4>
                  <div className="pcb-layer-list">
                  {/* KiCad's Unfill / Fill All: keep every zone outline, and
                      take the copper out while routing or fixing a mistake. */}
                  <button
                    type="button"
                    className="pcb-layer-button"
                    disabled={controller.zoneTool.busy || controller.zones.length === 0}
                    title={uiText('ゾーンの外形は残して、ベタ（銅箔）をすべて外す。DRC・Gerber にも入りません', 'Keep zone outlines and remove all copper fill (excluded from DRC and Gerber)')}
                    onClick={() => { void controller.zoneTool.unfill(); }}
                  >
                    <span className="pcb-layer-button-name">{uiText('すべてのベタを外す', 'Unfill all zones')}</span>
                    <span className="pcb-layer-visibility">{controller.zones.length}</span>
                  </button>
                  <button
                    type="button"
                    className="pcb-layer-button"
                    disabled={controller.zoneTool.busy}
                    title={uiText('外したゾーンも含めて、すべてのゾーンにベタを入れる（いまの配線で充填）', 'Fill all zones, including unfilled outlines, against current routing')}
                    onClick={() => { void controller.zoneTool.refill(undefined, true); }}
                  >
                    <span className="pcb-layer-button-name">{uiText('すべてのベタを入れる', 'Fill all zones')}</span>
                    <span className="pcb-layer-visibility">{controller.unfilledZones.length > 0 ? uiText(`外し中 ${controller.unfilledZones.length}`, `Unfilled ${controller.unfilledZones.length}`) : 'B'}</span>
                  </button>
                  </div>
                </section>
              ) : null}
              </>}

            />}
          </>
        ) : (
          <div className="pcb-editor-canvas-wrap pcb-editor-canvas-wrap-3d">
            <Pcb3dPanel
              parts={controller.parts}
              traces={rendered3dTraces}
              drawings={controller.drawings}
              profilePolygon={controller.boardOutline}
              vias={controller.vias}
              pours={controller.pourRender}
              silk={silkWithText}
              mask={controller.maskRender}
              visibleLayers={controller.visibleLayers}
              getPartFootprintGeometry={controller.getPartFootprintGeometry}
              projectId={controller.projectId}
            />
          </div>
        )}

        <PcbAnalysisPanel runnerSetupOpen={runnerSetupOpen} kind={analysisKind} onKindChange={setAnalysisKind} open={analysis && analysisPanelOpen} onClose={() => setAnalysisPanelOpen(false)} onResults={() => { setAnalysisPanelOpen(false); setAnalysisResultsOpen(true); }} dc={dc} thermal={thermal} emc={emc} />
        <PcbAnalysisResults projectId={controller.projectId} open={analysis && analysisResultsOpen} onClose={() => setAnalysisResultsOpen(false)} onNew={() => { setAnalysisResultsOpen(false); setAnalysisPanelOpen(true); }} selectedId={analysisKind === 'dc' ? dc.job?.id : analysisKind === 'radiation' ? emc.job?.id : thermal.job?.id} busy={dc.busy || thermal.busy || emc.busy} selectionError={viewError || (analysisKind === 'dc' ? dc.error : analysisKind === 'radiation' ? emc.error : thermal.error)} onSelect={selectAnalysisResult} />
        {analysis && viewError && <p className="pcb-analysis-warning" role="alert">{viewError}</p>}
        {analysis && <PcbAnalysisLegend kind={analysisKind} dc={dc} thermal={thermal} emc={emc} opacity={analysisOpacity} onOpacity={setAnalysisOpacity} radiationVisible={radiationVisible} onRadiationVisible={setRadiationVisible} />}


        {!viewOnly && viewMode === 'layout_2d' && showSettings ? (
          <Modal title={uiText('基板設定', 'Board Setup')} onClose={() => setShowSettings(false)} className="pcb-setup-dialog project-light">
            <div className="overlay-content pcb-setup-body">
              <div className="pcb-settings-section">
                <span className="pcb-settings-title">{uiText('グリッド', 'Grid')}</span>
                <GridSettings
                  idPrefix="pcb"
                  visible={controller.gridVisible}
                  onVisibleChange={controller.setGridVisible}
                  snap={controller.gridSnapEnabled}
                  onSnapChange={controller.setGridSnapEnabled}
                  value={controller.gridSize}
                  onValueChange={controller.setGridSize}
                  presets={PCB_GRID_PRESETS}
                  valueLabel={autoGridSnapByZoom ? uiText('基準間隔', 'Base spacing') : uiText('間隔', 'Spacing')}
                >
                  <label className="grid-settings-toggle" htmlFor="pcb-auto-grid-snap">
                    <input
                      id="pcb-auto-grid-snap"
                      type="checkbox"
                      checked={autoGridSnapByZoom}
                      onChange={(event) => setAutoGridSnapByZoom(event.target.checked)}
                    />
                    <span>{uiText('ズームに合わせて間隔を変える', 'Adjust spacing with zoom')}</span>
                  </label>
                </GridSettings>
              </div>
              <div className="pcb-settings-section">
                <span className="pcb-settings-title">{uiText('表示', 'Display')}</span>
                <label className="grid-settings-toggle" htmlFor="pcb-pin1-marks">
                  <input
                    id="pcb-pin1-marks"
                    type="checkbox"
                    checked={partText.pin1Marks}
                    onChange={() => togglePartText('pin1Marks')}
                  />
                  <span>{uiText('1番ピンの目印（赤い点）を表示', 'Mark pin 1 with a red dot')}</span>
                </label>
              </div>
              <div className="pcb-settings-section">
                <span className="pcb-settings-title">Board Stackup</span>
                <label className="pcb-settings-row">
                  <span>Copper Layers</span>
                  <input
                    type="number"
                    min="2"
                    max="20"
                    step="2"
                    value={controller.layerCount}
                    onChange={(event) => controller.setLayerCount(Number(event.target.value) || 2)}
                  />
                </label>
                <p className="pcb-settings-hint">{uiText('2層（デフォルト）〜最大20層。偶数層が推奨（対称スタックアップ）。', 'Choose 2 (default) to 20 layers. Use an even number for a symmetric stackup.')}</p>
                <div className="pcb-stackup-preview">
                  {copperStackup(controller.layerCount).map((id) => (
                    <span
                      key={id}
                      className={`pcb-stackup-item ${controller.activeLayer === id ? 'pcb-stackup-item-active' : ''}`}
                      style={{ borderColor: layerColor(id) }}
                      onClick={() => controller.setActiveLayer(id)}
                    >
                      {layerLabel(id)}
                    </span>
                  ))}
                </div>
              </div>
              <div className="pcb-settings-section">
                <span className="pcb-settings-title">Design Rules</span>
                <PcbDesignRulesPanel
                  rules={controller.designRules}
                  layerCount={controller.layerCount}
                  soldermaskExpansion={controller.soldermaskExpansion}
                  onSoldermaskExpansionChange={controller.setSoldermaskExpansion}
                />
              </div>
            </div>
          </Modal>
        ) : null}

        {!viewOnly && showDrc && viewMode === 'layout_2d' ? (
          <PcbDrcPanel
            repair={controller.neckRepair}
            projectId={controller.projectId}
            mode={drcPanelMode}
            onModeChange={(nextMode) => {
              setDrcPanelMode(nextMode);
              setDrcHighlight(null);
              setActiveDrcIssue(null);
              if (nextMode === 'manufacturing' && !controller.drcHasRun) void runDrc();
            }}
            issues={controller.drcIssues}
            hasRun={controller.drcHasRun}
            running={drcRunning}
            onRerun={() => { void runDrc(); }}
            onSelectIssue={handleSelectDrcIssue}
            onClose={() => {
              setShowDrc(false);
              setDrcHighlight(null);
              setActiveDrcIssue(null);
              setDrcMarkers([]);
              setPcbaMarkers([]);
            }}
            showAllMarkers={showAllIssueMarkers}
            onToggleShowAllMarkers={setShowAllIssueMarkers}
            onDrcMarkersChange={setDrcMarkers}
            onPcbaMarkersChange={setPcbaMarkers}
            activeIssue={activeDrcIssue}
          />
        ) : null}

        {!viewOnly && showNetlist ? (
          <PcbNetlistModal items={netlist} onClose={() => setShowNetlist(false)} />
        ) : null}

        {!viewOnly && showPourModal ? (
          <CopperPourModal
            settings={pourSettings}
            onChange={setPourSettings}
            netNames={controller.netNames}
            layerCount={controller.layerCount}
            hasBoardOutline={Boolean(props.project?.board?.outline) || controller.boardOutline.length >= 3}
            onOpenOutlineTool={() => {
              setShowPourModal(false);
              controller.cancelPending();
              controller.setActiveTool('outline');
            }}
            status={controller.status}
            onApply={(settings) =>
              controller.applyPour(settings.net, settings.layer, settings.clearance, settings.thermalRelief, 2.5, settings.edgeClearance)
            }
            onDraw={(shape, settings) => {
              controller.cancelPending();
              controller.zoneTool.begin(shape, settings);
              controller.setActiveTool('zone');
            }}
            onClose={() => setShowPourModal(false)}
          />
        ) : null}
      </div>
    </section>
  );
}
