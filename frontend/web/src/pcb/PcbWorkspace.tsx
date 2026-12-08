import { LanguageSelect, useText } from '../common/language';
import { MouseEvent,Suspense,lazy,useCallback,useEffect,useMemo,useRef,useState } from 'react';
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
import { PcbDesignRulesPanel } from './panels/PcbDesignRulesPanel';
import { DrcCounts,PcbDrcPanel } from './PcbDrcPanel';
import { PcbManufacturing } from './panels/PcbManufacturing';
import { PcbFabPreview } from './panels/PcbFabPreview';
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
import type { PcbRouteMode,PcbSelectionFilterKind,PcbTool } from './types';
import { copperStackup,isCopperLayer,layerLabel } from './types';
import { usePartTextVisibility } from './usePartTextVisibility';
import { usePcbBoardLayers } from './rendering/usePcbBoardLayers';
import { usePcbController } from './usePcbController';
import { usePcbFocus } from './usePcbFocus';
import { seeThroughStyle,usePcbSeeThrough,type SeeThroughOpacity } from './usePcbSeeThrough';
import { VIA_DISPLAY_KINDS } from './viaDisplay';
import { usePcbWorkspaceShortcuts } from './usePcbWorkspaceShortcuts';
import { zoneDraftPreview } from './usePcbZoneTool';
import type { PcbWorkspaceProps as Props } from './workspaceTypes';
// three.js and the STEP tessellator are only pulled in when the 3D view opens,
// so the 2D editor stays light.
const Pcb3dView = lazy(() => import('./rendering/Pcb3dView').then((m) => ({ default: m.Pcb3dView })));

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
  const [snapCursorPoint, setSnapCursorPoint] = useState<{ x: number; y: number } | null>(null);
  const [autoGridSnapByZoom, setAutoGridSnapByZoom] = useState(true);
  const [editorViewMode, setViewMode] = useState<'layout_2d' | 'view_3d' | 'preview_fab'>('layout_2d');
  const [showManufacturing, setShowManufacturing] = useState(false);
  const [showSettings, setShowSettings] = useState(false);
  const viewMode = analysis ? 'layout_2d' : editorViewMode;
  const [showDrc, setShowDrc] = useState(false);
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
  const cursorScale = 1 / Math.max(0.05, zoomLevel);
  const cursorHalfSize = Math.max(0.8, 7 * cursorScale);
  const cursorRadius = Math.max(0.5, 1.8 * cursorScale);
  const gridStroke = Math.max(0.06, 1 * cursorScale);
  const anchorHighlightRadius = Math.max(2.5, 6 * cursorScale);
  const anchorHighlightStroke = Math.max(0.4, 1.6 * cursorScale);
  // Endpoint handles keep a near-constant on-screen size across zoom levels.
  const pin1MarkRadius = 2.2 * cursorScale;
  // Unrouted connections are a hairline at any zoom, as KiCad draws them,
  // not 0.1 mm of board that grows into a thick bar when zoomed in.
  const ratsnestStroke = 1.1 * cursorScale;
  const ratsnestDash = `${(4 * cursorScale).toFixed(3)} ${(4 * cursorScale).toFixed(3)}`;
  const handleRadius = Math.max(1.2, 4.5 * cursorScale);
  const handleStroke = Math.max(0.3, 1.4 * cursorScale);

  const routingNetName = controller.routingNetName;
  const routingHighlightActive = routingNetName != null;
  const { boardBelowHandles, boardAboveHandles, pourEntryMarks, pin1Marks, silkWithText } = usePcbBoardLayers({
    controller, project: props.project, partText, activeSide, hoveredPinNumber, cursorScale,
    // Below two screen pixels, dense-board pin and net labels are illegible.
    // Their strings and the underlying electrical geometry stay in the model.
    minLabelSize: controller.traces.length > 2000 && screenWidth > 0 ? 2 * viewport.width / screenWidth : 0,
  });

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
  const statusIsError = /fail|refused|error|できません|取り消せません|失敗|ありません/i.test(controller.status);
  const routeHint = controller.activeTool === 'route' && controller.routeInProgress
    ? `${routeLayerKey.toUpperCase()}: ${controller.routeViaUndoable ? '直前のビアを取り消す' : 'ビアを打って層を切替'} ／ ダブルクリック・Esc: 終了`
    : controller.activeTool === 'route' && controller.busAnchors.length >= 2
      ? `束 ${controller.busAnchors.length} 本 ／ クリック: 配線 ／ ${routeLayerKey.toUpperCase()}・層ボタン: 束ごとビアでその層へ ／ Esc: 終了`
      : null;

  function toCanvasPoint(event: MouseEvent<SVGSVGElement>): { x: number; y: number } | null {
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
      setSnapCursorPoint(null);
      if (!viewOnly) controller.endPointerAction();
      return;
    }
    if (viewOnly) return;

    const point = toCanvasPoint(event);
    if (!point) {
      return;
    }
    controller.startPointerAction(point.x, point.y, event.detail, unitsPerScreenPixel(), event.shiftKey);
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
    setSnapCursorPoint({
      x: controller.gridSnapEnabled ? snapToGrid(point.x, visibleGridStep) : point.x,
      y: controller.gridSnapEnabled ? snapToGrid(point.y, visibleGridStep) : point.y,
    });
    controller.movePointer(point.x, point.y, unitsPerScreenPixel());
  }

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
        <ToolbarSpacer /><ToolbarGroup><ToolbarButton label="2D" icon={toolbarIcons.layers} active={viewMode === 'layout_2d'} onClick={() => setViewMode('layout_2d')} /><ToolbarButton label="3D" icon={toolbarIcons.cube} active={viewMode === 'view_3d'} onClick={() => setViewMode('view_3d')} /></ToolbarGroup>
      </EditorToolbar> : analysis ? <EditorToolbar label={uiText('解析ツールバー', 'Analysis toolbar')}>
        <ToolbarGroup><strong>{uiText('解析', 'Analysis')}</strong><span className="pcb-analysis-type-buttons">{(Object.keys(analysisNames) as AnalysisKind[]).map(kind => <ToolbarButton key={kind} label={analysisNames[kind]} active={analysisKind === kind} icon={toolbarIcons.layers} onClick={() => { setAnalysisKind(kind); setAnalysisPanelOpen(true); }} />)}</span><select className="pcb-analysis-type-select" aria-label={uiText('解析の種類', 'Analysis type')} value={analysisKind} onChange={e => { setAnalysisKind(e.target.value as AnalysisKind); setAnalysisPanelOpen(true); }}>{(Object.keys(analysisNames) as AnalysisKind[]).map(kind => <option key={kind} value={kind}>{analysisNames[kind]}</option>)}</select></ToolbarGroup>
        <ToolbarSpacer />
        <ToolbarGroup><ToolbarButton label={uiText('全体表示', 'Fit to view')} icon={toolbarIcons.preview} onClick={fitBoard} /><ToolbarButton id="pcb-analysis-results-button" label={uiText('解析結果', 'Analysis results')} icon={toolbarIcons.netlist} active={analysisResultsOpen} onClick={() => { setAnalysisPanelOpen(false); setAnalysisResultsOpen(true); }} />{showRunnerSetup && <ToolbarButton label={uiText('PCを接続・管理する', 'Manage connected computers')} icon={toolbarIcons.setup} onClick={() => { setRunnerSetupOpen(true); setAnalysisResultsOpen(false); setAnalysisPanelOpen(true); }} />}<ToolbarButton id="pcb-analysis-settings-button" label={uiText('解析条件', 'Analysis settings')} icon={toolbarIcons.setup} active={analysisPanelOpen} onClick={() => { setRunnerSetupOpen(false); setAnalysisResultsOpen(false); setAnalysisPanelOpen(true); }} /><ToolbarButton label={uiText('PCBで編集', 'Edit in PCB')} icon={toolbarIcons.layers} onClick={() => props.onEditBoard?.()} /></ToolbarGroup>
      </EditorToolbar> : <EditorToolbar label="PCB toolbar">
        <ToolbarGroup label="History">
          <ToolbarButton iconOnly label="Undo" title="Undo (Ctrl/Cmd+Z)" icon={toolbarIcons.undo} onClick={() => { void controller.undo(); }} />
          <ToolbarButton iconOnly label="Redo" title="Redo (Ctrl+Y / Ctrl/Cmd+Shift+Z)" icon={toolbarIcons.redo} onClick={() => { void controller.redo(); }} />
        </ToolbarGroup>
        {viewMode === 'layout_2d' ? (
          <>
            <ToolbarGroup label="Board" compact>
              <ToolbarButton
                label={uiText('回路図から更新', 'Update from schematic')}
                title="Update PCB from Schematic"
                icon={toolbarIcons.sync}
                onClick={() => controller.syncPartsFromSchematic('replace')}
              />
              <ToolbarButton
                label={uiText('自動配置', 'Auto-place')}
                title={uiText('全部品を自動配置（HPWL + デカップリング）。既存の配置・配線はクリアされます', 'Automatically place all parts (HPWL and decoupling). Clears existing placement and routing.')}
                icon={toolbarIcons.autoPlace}
                onClick={() => { void controller.autoPlace(); }}
              />
              <ToolbarButton
                label={uiText('読み込み', 'Load')}
                title={
                  !controller.hasServerBoard
                    ? 'No server board layout yet — build one via the API/MCP server first'
                    : `Load ${controller.serverBoardPartCount} placed part(s) from the project`
                }
                icon={toolbarIcons.load}
                disabled={!controller.hasServerBoard}
                onClick={controller.loadFromProjectBoard}
              >
                {controller.serverBoardPartCount > 0 ? (
                  <span className="editor-toolbar-note">{controller.serverBoardPartCount}</span>
                ) : null}
              </ToolbarButton>
              <ToolbarButton label={uiText('全体表示', 'Fit to view')} icon={toolbarIcons.preview} title={`${uiText('基板全体を表示', 'Fit board to view')} (${fitBoardKey.toUpperCase()})`} disabled={controller.parts.length === 0} onClick={fitBoard} />
              <ToolbarButton
                label={uiText('保存', 'Save')}
                title="Save to Project"
                icon={toolbarIcons.save}
                onClick={() => { void controller.saveToProjectBoard(); }}
              />
            </ToolbarGroup>
            <ToolbarGroup>
              <ToolbarButton
                label="DRC"
                title="Design Rule Check"
                icon={toolbarIcons.check}
                active={showDrc}
                onClick={() => {
                  if (showDrc) {
                    setShowDrc(false);
                    return;
                  }
                  setShowDrc(true);
                  void runDrc();
                }}
              >
                {controller.drcHasRun ? (
                  <DrcCounts
                    errors={controller.drcIssues.filter((issue) => issue.severity === 'error').length}
                    warnings={controller.drcIssues.filter((issue) => issue.severity === 'warning').length}
                  />
                ) : null}
              </ToolbarButton>
              <ToolbarButton
                label={uiText('ネットリスト', 'Netlist')}
                title="Netlist (nets, pins, routing progress)"
                icon={toolbarIcons.netlist}
                active={showNetlist}
                onClick={() => setShowNetlist((value) => !value)}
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
          <ToolbarButton label="2D" icon={toolbarIcons.layers} active={viewMode === 'layout_2d'} onClick={() => setViewMode('layout_2d')} />
          <ToolbarButton label="3D" icon={toolbarIcons.cube} active={viewMode === 'view_3d'} onClick={() => setViewMode('view_3d')} />
          <ToolbarButton
            label={uiText('透過表示', 'See-through view')}
            title={`透過表示 (${seeThroughKey.toUpperCase()}) — 配線・パッド・部品を半透明にして下の層や裏面の部品を見せる（KiCad の不透明度）`}
            icon={toolbarIcons.seeThrough}
            active={viewMode === 'layout_2d' && seeThrough.enabled}
            disabled={viewMode !== 'layout_2d'}
            onClick={toggleSeeThrough}
          />
          <ToolbarButton
            label={uiText('製造プレビュー', 'Manufacturing preview')}
            title="Manufacturing preview (backend render, matches Gerber)"
            icon={toolbarIcons.preview}
            active={viewMode === 'preview_fab'}
            onClick={() => setViewMode('preview_fab')}
          />
        </ToolbarGroup>
      </EditorToolbar>}
      {showManufacturing && <PcbManufacturing projectId={controller.projectId} flush={controller.flushPendingWrite} onClose={() => setShowManufacturing(false)} />}
      <div className="pcb-editor-layout">
        {viewMode === 'layout_2d' ? (
          <>
            {!viewOnly && <ToolRail
              label={uiText('PCB ツール', 'PCB tools')}
              groups={[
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
                    id: 'autoroute',
                    caption: uiText('自動配線', 'Autoroute'),
                    label: `Auto-Route${controller.ratsnestConnectionCount > 0 ? ` — ${controller.ratsnestConnectionCount} unrouted` : ''}`,
                    icon: <path d="M13 2 L5 13 H11 L10 22 L19 9 H13 Z" fill="currentColor" />,
                    active: controller.activeTool === 'autoroute',
                    onSelect: () => {
                      controller.setActiveTool('autoroute');
                      controller.cancelPending();
                    },
                  },
                  {
                    id: 'length_match',
                    caption: uiText('等長', 'Match'),
                    label: uiText('等張配線 (Length Match) — メアンダ等長化 / 差動ペア等長化', 'Length matching for traces and differential pairs'),
                    icon: (
                      <path
                        d="M3 8 H8 V4 H12 V8 H17 V4 H21 V8 M3 16 H8 V12 H12 V16 H17 V12 H21 V16"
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
              ]}
            />}

            <div className="pcb-editor-canvas-wrap">
              <div hidden={viewOnly} className={`pcb-canvas-status${statusIsError ? ' pcb-canvas-status-error' : ''}`} role="status" aria-live="polite">
                <span className="pcb-canvas-status-context">
                  {layerLabel(controller.activeLayer)}{controller.routingNetName ? ` · ${controller.routingNetName}` : ''}
                </span>
                {controller.status ? <span className="pcb-canvas-status-message">{controller.status}</span> : null}
                {routeHint ? <span className="pcb-canvas-status-hint">{routeHint}</span> : null}
              </div>
              {!viewOnly && staleZoneIds.size > 0 ? (
                <button type="button" className="pcb-zone-stale-badge" disabled={controller.zoneTool.busy} onClick={() => { void controller.zoneTool.refill(); }}>
                  {controller.zoneTool.busy ? '再充填中…' : `ベタが未更新です（${staleZoneIds.size}）— B で再充填`}
                </button>
              ) : null}
              {controller.missingGeometryRefs.length > 0 || controller.unassignedRefdes.length > 0 ? (
                <div className={`pcb-geometry-banner${controller.geometryErrors.length || controller.unassignedRefdes.length ? ' pcb-geometry-banner-error' : ''}`}>
                  {controller.unassignedRefdes.length > 0 && <span>
                    {controller.unassignedRefdes.join('、')} のフットプリントが未割り当てです。回路図の「Footprints」で割り当ててください。
                  </span>}
                  {controller.missingGeometryRefs.length > 0 && <span>
                    {controller.geometryErrors.length > 0
                      ? `フットプリント形状を取得できませんでした: ${controller.geometryErrors.join(', ')}`
                      : `⏳ フットプリント形状を取得中… (${controller.missingGeometryRefs.length}件)`}
                  </span>}
                  {controller.geometryErrors.length > 0 ? (
                    <button type="button" className="pcb-geometry-retry" onClick={controller.retryGeometry}>
                      {uiText('再試行', 'Retry')}
                    </button>
                  ) : null}
                </div>
              ) : null}
              <svg
                ref={attachCanvas}
                className={`pcb-editor-canvas${seeThrough.enabled ? ' pcb-see-through' : ''}`}
                style={seeThroughStyle(seeThrough)}
                viewBox={`${viewport.x} ${viewport.y} ${viewport.width} ${viewport.height}`}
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
                  setSnapCursorPoint(null);
                  analysisPan.current = null;
                  if (!viewOnly) controller.endPointerAction();
                }}
                role="img"
                aria-label={props.readOnly ? "PCB 閲覧ビュー" : analysis ? "解析用基板ビュー" : "PCB editor"}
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
                {/* Background and grid track the view: the board sits on an
                    endless sheet rather than inside a fixed rectangle. */}
                <rect x={viewport.x} y={viewport.y} width={viewport.width} height={viewport.height} fill="#05080f" />
                {controller.gridVisible ? (
                  <>
                    <rect x={viewport.x} y={viewport.y} width={viewport.width} height={viewport.height} fill="url(#pcb-grid-minor)" />
                    <rect x={viewport.x} y={viewport.y} width={viewport.width} height={viewport.height} fill="url(#pcb-grid-major)" />
                  </>
                ) : null}

                {boardBelowHandles}

                {pourEntryMarks}

                {!viewOnly && controller.selectedSegmentEndpoints.map((handle, index) => (
                  <circle
                    key={`${handle.kind}-${handle.id}-${handle.endpoint}-${index}`}
                    cx={handle.x}
                    cy={handle.y}
                    r={handleRadius}
                    strokeWidth={handleStroke}
                    className="pcb-segment-handle"
                    onMouseDown={(event) => {
                      event.stopPropagation();
                      controller.startSegmentEndpointDrag({ kind: handle.kind, id: handle.id, endpoint: handle.endpoint as 'start' | 'end' });
                    }}
                  />
                ))}

                {boardAboveHandles}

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
                  {controller.outlineTool.geometry?<path data-testid="outline-preview" d={controller.outlineTool.geometry.path} fill="#35c4bd0c" stroke="#35c4bd" strokeWidth={2*cursorScale} strokeDasharray={`${8*cursorScale} ${4*cursorScale}`} pointerEvents="none"/>:null}
                  {controller.outlineTool.draft.kind==='polygon'?<>
                    {controller.outlineTool.drawing?<polyline points={controller.outlineTool.draft.vertices.map(v=>v.point.join(',')).join(' ')} fill="none" stroke="#35c4bd" strokeWidth={2*cursorScale} pointerEvents="none"/>:null}
                    {controller.outlineTool.draft.vertices.map((vertex,index)=><g key={index} onMouseDown={event=>{event.stopPropagation();if(controller.outlineTool.busy)return;if(controller.outlineTool.drawing&&index===0&&controller.outlineTool.draft.kind==='polygon'&&controller.outlineTool.draft.vertices.length>=3)controller.outlineTool.setDrawing(false);else controller.outlineTool.setSelectedVertex(index);}}>
                      <circle cx={vertex.point[0]} cy={vertex.point[1]} r={6*cursorScale} fill={controller.outlineTool.selectedVertex===index?'#f1b45a':'#142f34'} stroke="#f1b45a" strokeWidth={1.5*cursorScale} data-outline-vertex={index+1}/>
                      <text x={vertex.point[0]+10*cursorScale} y={vertex.point[1]-10*cursorScale} fill="#f1b45a" fontSize={12*cursorScale} pointerEvents="none">{index+1}</text>
                    </g>)}
                  </>:null}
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
                    key={`route-anchor-${anchor.key}`}
                    cx={anchor.x}
                    cy={anchor.y}
                    r={anchorHighlightRadius}
                    strokeWidth={anchorHighlightStroke}
                    className="pcb-route-anchor-ring"
                    pointerEvents="none"
                  />
                ))}
                {controller.busAnchors.map((anchor, index) => (
                  <g key={`bus-anchor-${anchor.key}`} pointerEvents="none">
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

                {/* A route candidate is drawn at the width it will be committed
                    with, over a pale halo: a hairline in the layer colour was
                    lost against dimmed tracks and invisible over a pour. */}
                {controller.activeTool === 'route' ? controller.previewSegments.map((segment, index) => (
                  <line
                    key={`preview-halo-${index}`}
                    className="pcb-route-preview-halo"
                    x1={segment.x1}
                    y1={segment.y1}
                    x2={segment.x2}
                    y2={segment.y2}
                    stroke="#f8fafc"
                    strokeWidth={Math.max(1.25, controller.traceWidth) + Math.max(0.6, 2 * cursorScale)}
                    strokeOpacity="0.55"
                    strokeLinecap="round"
                    pointerEvents="none"
                  />
                )) : null}
                {controller.previewSegments.map((segment, index) => (
                  <line
                    key={`preview-${index}`}
                    className="pcb-route-preview"
                    x1={segment.x1}
                    y1={segment.y1}
                    x2={segment.x2}
                    y2={segment.y2}
                    stroke={layerColor('layer' in segment ? String(segment.layer) : controller.activeLayer)}
                    strokeWidth={controller.activeTool === 'route' ? Math.max(1.25, controller.traceWidth) : 1.25}
                    strokeOpacity={controller.activeTool === 'route' ? 0.92 : 0.62}
                    strokeLinecap="round"
                  />
                ))}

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

                {snapCursorPoint ? (
                  <g className={`pcb-snap-cursor pcb-snap-cursor-${controller.activeTool}`} pointerEvents="none">
                    <line
                      x1={snapCursorPoint.x - cursorHalfSize}
                      y1={snapCursorPoint.y}
                      x2={snapCursorPoint.x + cursorHalfSize}
                      y2={snapCursorPoint.y}
                    />
                    <line
                      x1={snapCursorPoint.x}
                      y1={snapCursorPoint.y - cursorHalfSize}
                      x2={snapCursorPoint.x}
                      y2={snapCursorPoint.y + cursorHalfSize}
                    />
                    <circle cx={snapCursorPoint.x} cy={snapCursorPoint.y} r={cursorRadius} />
                  </g>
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
                {controller.tuneRun && controller.tunePreview && controller.tunePreview.teeth > 0 ? (
                  <g className="pcb-tune-preview" pointerEvents="none">
                    <polyline
                      points={controller.tunePreview.pts
                        .map((p) => `${p[0].toFixed(2)},${p[1].toFixed(2)}`)
                        .join(' ')}
                      fill="none"
                      stroke="#22d3ee"
                      strokeWidth={Math.max(2.6, controller.tuneRun.width)}
                      strokeLinecap="round"
                      strokeLinejoin="round"
                    />
                  </g>
                ) : null}
              </svg>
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
                      <span className="pcb-tune-hud-target"> / {controller.tuneHud.target.toFixed(1)}mm</span>
                      <span
                        className={
                          controller.tuneHud.delta >= 0 ? 'pcb-tune-hud-delta-pos' : 'pcb-tune-hud-delta-neg'
                        }
                      >
                        {' '}Δ{controller.tuneHud.delta >= 0 ? '+' : ''}
                        {controller.tuneHud.delta.toFixed(1)}
                      </span>
                    </div>
                  );
                })()
              ) : null}

              {sharedItems.length > 0 ? (
                <div className="pcb-selection-summary" role="status" aria-label="PCB selection">
                  <strong>{sharedItems.length}件選択中</strong>
                  <span>{selectionKinds.join(' · ')}</span>
                </div>
              ) : null}

              <div hidden={viewOnly} className="pcb-select-filter" role="group" aria-label="Selection Filter">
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
              <h4 className="pcb-right-nav-subtitle">{uiText('パーツ表示', 'Part display')}</h4>
              <div className="pcb-layer-list" role="group" aria-label="Part text">
                {(
                  [
                    ['front', '表の部品'],
                    ['back', '裏の部品'],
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
                    ['refdes', 'リファレンス'],
                    ['footprint', 'フットプリント名'],
                    ['padNumbers', 'パッド番号'],
                    ['netNames', 'ネット名'],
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
                {VIA_DISPLAY_KINDS.map(({ kind, label, color }) => {
                  const on = controller.viaDisplay[kind];
                  return (
                    <button
                      key={kind}
                      type="button"
                      className="pcb-layer-button"
                      aria-pressed={on}
                      title={`${label}を${on ? '非表示' : uiText('表示', 'Display')}にする。ブラインド/ベリードとマイクロは、つなぐ最初と最後の層の色で塗り分けます`}
                      onClick={() => controller.setViaDisplay((previous) => ({ ...previous, [kind]: !previous[kind] }))}
                    >
                      <span className="pcb-layer-button-name">
                        <i aria-hidden="true" className="pcb-via-kind-swatch" style={{ color }} />
                        {label}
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
                  title="作業レイヤーに届かないビアを暗く描く（KiCad のハイコントラスト表示）"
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
                    ['ベタ接続マーカー', 'ベタだけに接続する配線端に印を付ける', controller.pourEntryMarkers, controller.setPourEntryMarkers],
                    ['アクティブ層ベタを不透明', 'アクティブ層のベタを配線と同じ不透明度で描く（KiCad の塗りつぶしゾーン）', controller.solidActivePours, controller.setSolidActivePours],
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
                  title={`切替: ${seeThroughKey.toUpperCase()}`}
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
                        ['pads', 'パッド'],
                        ['zones', uiText('ベタ', 'Zone')],
                        ['bodies', '部品ボディ'],
                        ['inactive', '非アクティブ'],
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
              <p className="pcb-layer-help">{uiText('スナップ/グリッド:', 'Snap/grid:')} {(visibleGridStep / 10).toFixed(2)} mm{autoGridSnapByZoom ? '（自動）' : ''}</p>
              </>}
              edit={<>
              {controller.activeTool === 'via_place' ? <><h4>{uiText('ビアを配置', 'Place a via')}</h4><p className="pcb-inspector-hint">銅層を選び、基板上をクリックして配置します。Escで終了します。</p></> : null}
              {controller.activeTool === 'draw_line' ? <><h4>{uiText('線を描く', 'Draw a line')}</h4><p className="pcb-inspector-hint">作業レイヤーに始点・終点をクリックして線を描きます。Escで終了します。</p></> : null}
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
                  <p className="pcb-layer-help">バス配線: Shift＋クリックで開始パッドを複数選び、クリックで一括配線。Escで終了。</p>
                  <p className="pcb-layer-help">まとめて移動: Moveで配線を複数選択し、Routeでつかんでドラッグ。</p>
                  <h4 className="pcb-right-nav-subtitle">{uiText('配線モード', 'Routing mode')}</h4>
                  <div className="pcb-mode-row">
                    {routeModes.map((mode) => (
                      <button
                        key={mode.id}
                        type="button"
                        className={`pcb-mode-button ${controller.routeMode === mode.id ? 'pcb-mode-button-active' : ''}`}
                        onClick={() => controller.setRouteMode(mode.id)}
                      >
                        {mode.label}
                      </button>
                    ))}
                  </div>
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
              {controller.activeTool === 'autoroute' ? (
                <>
                  <h4 className="pcb-right-nav-subtitle">Auto-Route</h4>
                  <div className="pcb-setting-stack">
                    <label className="pcb-setting-row" htmlFor="pcb-auto-route-mode">
                      <span>Mode</span>
                      <select
                        id="pcb-auto-route-mode"
                        className="pcb-setting-input"
                        value={controller.autoRouteMode}
                        onChange={(event) => controller.setAutoRouteMode(event.target.value as 'astar')}
                      >
                        <option value="astar">A* (obstacle-avoiding)</option>
                      </select>
                    </label>
                    <label className="pcb-setting-toggle" htmlFor="pcb-auto-route-multi-layer">
                      <input
                        id="pcb-auto-route-multi-layer"
                        type="checkbox"
                        checked={controller.autoRouteMultiLayer}
                        onChange={(event) => controller.setAutoRouteMultiLayer(event.target.checked)}
                      />
                      <span>Multi-layer routing</span>
                    </label>
                    <label className="pcb-setting-toggle" htmlFor="pcb-auto-route-optimize">
                      <input
                        id="pcb-auto-route-optimize"
                        type="checkbox"
                        checked={controller.autoRouteOptimize}
                        onChange={(event) => controller.setAutoRouteOptimize(event.target.checked)}
                      />
                      <span>Optimize tracks</span>
                    </label>
                    <label className="pcb-setting-row" htmlFor="pcb-auto-route-trials">
                      <span>{uiText('試行パターン数', 'Routing attempts')}</span>
                      <input
                        id="pcb-auto-route-trials"
                        className="pcb-setting-input"
                        type="number"
                        min="1"
                        max="8"
                        step="1"
                        value={controller.autoRouteTrials}
                        disabled={!controller.autoRouteOptimize}
                        title="接続順序を変えたパターンを並列で試し、最良スコアの配線を採用します（optimize 有効時）"
                        onChange={(event) =>
                          controller.setAutoRouteTrials(Math.min(8, Math.max(1, Number(event.target.value) || 4)))
                        }
                      />
                    </label>
                    <div className="pcb-length-target">
                      <label className="pcb-setting-row" htmlFor="pcb-route-length-target">
                        <span>等長 target (mm)</span>
                        <input
                          id="pcb-route-length-target"
                          className="pcb-text-input"
                          value={controller.lengthTarget}
                          onChange={(event) => controller.setLengthTarget(event.target.value)}
                          placeholder="empty = shortest"
                          title="設定すると、対象ネットをこの長さに揃えて配線します（長さ指定ルーティング）"
                        />
                      </label>
                      <label className="pcb-setting-row" htmlFor="pcb-route-length-nets">
                        <span>{uiText('対象ネット', 'Target nets')}</span>
                        <input
                          id="pcb-route-length-nets"
                          className="pcb-text-input"
                          value={controller.lengthTargetNets}
                          onChange={(event) => controller.setLengthTargetNets(event.target.value)}
                          placeholder="prefix (e.g. SD_)"
                        />
                      </label>
                    </div>
                    <button
                      type="button"
                      className="pcb-sync-button pcb-sync-button-primary"
                      onClick={controller.autoRoute}
                      disabled={controller.autoRouteRunning || controller.ratsnestConnectionCount === 0}
                      title={
                        controller.autoRouteRunning
                          ? 'Auto-route is running…'
                          : controller.ratsnestConnectionCount === 0
                            ? 'No unrouted connections (place parts and connect nets first)'
                            : `Route ${controller.ratsnestConnectionCount} remaining connection(s)`
                      }
                    >
                      {controller.autoRouteRunning
                        ? '配線中…'
                        : `Run Auto-Route${controller.ratsnestConnectionCount > 0 ? ` (${controller.ratsnestConnectionCount})` : ''}`}
                    </button>
                    {controller.autoRouteRunning ? <button type="button" className="pcb-sync-button" onClick={controller.cancelAutoRoute}>{uiText('計算を中止', 'Cancel computation')}</button> : null}
                    <div className="pcb-setting-group">
                      <h4>{uiText('選択部品の移動と再配線', 'Move and reroute selected parts')}</h4>
                      <label className="pcb-setting-row"><span>{uiText('対象', 'Target')}</span><select aria-label={uiText('移動後の配線対象', 'Reroute after move')} value={controller.repairMode} onChange={e => controller.setRepairMode(e.target.value as 'move_repair' | 'placement_route')}>
                        <option value="move_repair">{uiText('移動する部品のネット', 'Nets on moved parts')}</option><option value="placement_route">{uiText('基板全体', 'Entire board')}</option>
                      </select></label>
                      <label className="pcb-setting-row"><span>移動 X (mm)</span><input aria-label="移動 X (mm)" className="pcb-setting-input" type="number" step="0.1" value={controller.repairDx} onChange={e => controller.setRepairDx(e.target.value)} /></label>
                      <label className="pcb-setting-row"><span>移動 Y (mm)</span><input aria-label="移動 Y (mm)" className="pcb-setting-input" type="number" step="0.1" value={controller.repairDy} onChange={e => controller.setRepairDy(e.target.value)} /></label>
                      <button type="button" className="pcb-sync-button" disabled={controller.repairBusy || !controller.selectedPartIds.length} onClick={controller.previewPlacementRepair}>{uiText('配置と配線をプレビュー', 'Preview placement and routing')}</button>
                      {controller.repairBusy ? <button type="button" className="pcb-sync-button" onClick={controller.cancelPlacementRepair}>{uiText('計算を中止', 'Cancel computation')}</button> : null}
                      {controller.repairPlan ? <>
                        <p>{controller.repairPlan.preview.safe_to_apply ? '検証済みの候補です' : '接続性またはデザインルールに問題があります'}</p>
                        {controller.repairPreviewMoves.map(move => <p key={move.refdes}>{move.refdes}: X {((move.x ?? 0) / 10).toFixed(2)} / Y {((move.y ?? 0) / 10).toFixed(2)} mm</p>)}
                        <p>追加配線 {controller.repairPreviewTraces.length} 本</p>
                        <button type="button" className="pcb-sync-button pcb-sync-button-primary" disabled={controller.repairBusy || !controller.repairPlan.preview.safe_to_apply} onClick={controller.applyPlacementRepair}>{uiText('配置と配線を適用', 'Apply placement and routing')}</button>
                      </> : null}
                    </div>
                    {controller.autoRouteProgress ? (
                      <div className="pcb-auto-route-status" role="status" aria-live="polite">
                        <div className="pcb-auto-route-status-row pcb-auto-route-status-message">
                          <span
                            className={`pcb-auto-route-dot ${controller.autoRouteProgress.running ? 'pcb-auto-route-dot-on' : 'pcb-auto-route-dot-off'}`}
                          />
                          <span>{controller.autoRouteProgress.message || controller.autoRouteProgress.status}</span>
                        </div>
                        {controller.autoRouteProgress.running ? (
                          <>
                            <div className="pcb-auto-route-status-row">
                              <span>{uiText('接続', 'Connections')}</span>
                              <span>
                                {controller.autoRouteProgress.routed}/{controller.autoRouteProgress.total_conns} 配線済み · ステップ{' '}
                                {controller.autoRouteProgress.step}/{controller.autoRouteProgress.total_steps}
                              </span>
                            </div>
                            {controller.autoRouteProgress.trials > 1 ? (
                              <div className="pcb-auto-route-status-row">
                                <span>試行</span>
                                <span>
                                  {controller.autoRouteProgress.trial}/{controller.autoRouteProgress.trials} パターン比較中
                                </span>
                              </div>
                            ) : null}
                            <div className="pcb-auto-route-status-row">
                              <span>並列</span>
                              <span>{controller.autoRouteProgress.threads} スレッド (Rayon)</span>
                            </div>
                            <div className="pcb-auto-route-status-row">
                              <span>経過</span>
                              <span>{(controller.autoRouteProgress.elapsed_ms / 1000).toFixed(1)}s</span>
                            </div>
                            {controller.autoRouteProgress.current_net ? (
                              <div className="pcb-auto-route-status-row">
                                <span>現在</span>
                                <span>{controller.autoRouteProgress.current_net}</span>
                              </div>
                            ) : null}
                            {controller.autoRouteProgress.total_steps > 0 ? (
                              <div className="pcb-auto-route-bar">
                                <span
                                  style={{
                                    width: `${Math.min(
                                      100,
                                      Math.round((controller.autoRouteProgress.step / controller.autoRouteProgress.total_steps) * 100),
                                    )}%`,
                                  }}
                                />
                              </div>
                            ) : null}
                          </>
                        ) : null}
                      </div>
                    ) : null}
                  </div>
                </>
              ) : null}

              {controller.activeTool === 'length_match' ? (
                <>
                  <h4 className="pcb-right-nav-subtitle">等張配線 (Length Match)</h4>
                  <div className="pcb-length-match">
                    <p className="pcb-setting-hint">
                      短いネットの直線ランにメアンダ（蛇行）を挿入して、グループ内で長さを揃えます。
                    </p>
                    <label className="pcb-setting-row" htmlFor="pcb-length-nets">
                      <span>Nets</span>
                      <input
                        id="pcb-length-nets"
                        className="pcb-text-input"
                        value={controller.lengthMatchNets}
                        onChange={(event) => controller.setLengthMatchNets(event.target.value)}
                        placeholder="prefix or comma list (e.g. SD_)"
                      />
                    </label>
                    <label className="pcb-setting-row" htmlFor="pcb-length-target">
                      <span>Target (mm)</span>
                      <input
                        id="pcb-length-target"
                        className="pcb-text-input"
                        value={controller.lengthMatchTarget}
                        onChange={(event) => controller.setLengthMatchTarget(event.target.value)}
                        placeholder="auto = longest"
                      />
                    </label>
                    <label className="pcb-setting-row" htmlFor="pcb-length-tolerance">
                      <span>Tolerance (mm)</span>
                      <input
                        id="pcb-length-tolerance"
                        className="pcb-text-input"
                        value={controller.lengthMatchTolerance}
                        onChange={(event) => controller.setLengthMatchTolerance(event.target.value)}
                      />
                    </label>
                    <button
                      type="button"
                      className="pcb-sync-button pcb-sync-button-primary"
                      onClick={controller.matchLengths}
                      disabled={controller.lengthMatchBusy || controller.diffPairBusy}
                    >
                      {controller.lengthMatchBusy ? 'Matching…' : 'Run Length Match'}
                    </button>
                    {controller.lengthMatchBusy ? <button type="button" className="pcb-sync-button" onClick={controller.cancelLengthMatching}>{uiText('計算を中止', 'Cancel computation')}</button> : null}
                    {controller.lengthMatchResult ? (
                      <div className="pcb-length-match-results">
                        <p className="pcb-length-match-summary">
                          ターゲット {(controller.lengthMatchResult.target / 10).toFixed(1)}mm ·{' '}
                          {controller.lengthMatchResult.nets_matched} nets に +
                          {controller.lengthMatchResult.traces_added} セグメント追加
                        </p>
                        <ul className="pcb-length-match-list">
                          {controller.lengthMatchResult.results
                            .filter((r) => r.traces_added > 0)
                            .sort((a, b) => (b.after - b.before) - (a.after - a.before))
                            .map((r) => (
                              <li key={r.net}>
                                <span className="pcb-net-progress-name">{r.net}</span>
                                <span className="pcb-net-progress-ratio">
                                  {(r.before / 10).toFixed(1)}→{(r.after / 10).toFixed(1)}mm
                                </span>
                              </li>
                            ))}
                        </ul>
                      </div>
                    ) : null}
                  </div>

                  <h4 className="pcb-right-nav-subtitle">インタラクティブ等長配線 (KiCad風)</h4>
                  <div className="pcb-length-match">
                    <p className="pcb-setting-hint">
                      ターゲット長を指定し、配線の途中（直線セグメント）をクリック→ドラッグで
                      メアンダに変換。マウス移動で振幅を調整し、現在長/目標/差分をライブ表示します。
                    </p>
                    <label className="pcb-setting-row" htmlFor="pcb-tune-target">
                      <span>ターゲット長 (mm)</span>
                      <input
                        id="pcb-tune-target"
                        className="pcb-text-input"
                        value={controller.lengthTuneTarget}
                        onChange={(event) => controller.setLengthTuneTarget(event.target.value)}
                        placeholder="ex: 26"
                        title="この長さに揃える目標値。クリックしたネットが目標未満のときだけメアンダを追加できます"
                      />
                    </label>
                    <label className="pcb-setting-row" htmlFor="pcb-tune-tolerance">
                      <span>Tolerance (mm)</span>
                      <input
                        id="pcb-tune-tolerance"
                        className="pcb-text-input"
                        value={controller.lengthTuneTolerance}
                        onChange={(event) => controller.setLengthTuneTolerance(event.target.value)}
                      />
                    </label>
                    <p className="pcb-tune-instructions">クリック: セグメント選択 · ドラッグ: メアンダ成長 · リリース: 確定</p>
                  </div>

                  <h4 className="pcb-right-nav-subtitle">差動ペア等長配線</h4>
                  <div className="pcb-diff-pair">
                    <p className="pcb-setting-hint">
                      各ペアの2本を、長い方の長さに揃えます（短い方にメアンダを挿入）。
                      <code>_P/_N</code>・<code>+/-</code>・<code>P/N</code> サフィックスを自動検出。
                    </p>
                    <div className="pcb-diff-pair-actions">
                      <button type="button" className="pcb-sync-button" onClick={() => controller.detectDiffPairs()}>
                        {uiText('ペア検出', 'Detect pairs')}
                      </button>
                      <button
                        type="button"
                        className="pcb-sync-button pcb-sync-button-primary"
                        onClick={controller.matchDiffPairs}
                        disabled={controller.diffPairBusy || controller.lengthMatchBusy || controller.diffPairs.length === 0}
                        title="検出された各ペアを長い方に合わせて等長化します"
                      >
                        {controller.diffPairBusy ? 'Matching…' : `Match Pairs (${controller.diffPairs.length})`}
                      </button>
                      {controller.diffPairBusy ? <button type="button" className="pcb-sync-button" onClick={controller.cancelLengthMatching}>{uiText('計算を中止', 'Cancel computation')}</button> : null}
                    </div>
                    <label className="pcb-setting-row" htmlFor="pcb-diff-manual">
                      <span>{uiText('手動ペア', 'Manual pairs')}</span>
                      <input
                        id="pcb-diff-manual"
                        className="pcb-text-input"
                        value={controller.diffPairManual}
                        onChange={(event) => controller.setDiffPairManual(event.target.value)}
                        placeholder="ex: USB_D_P,USB_D_N"
                        title="カンマ区切りのネット名。2個ずつが1ペアになります（ペア検出後に反映）"
                      />
                    </label>
                    <div className="pcb-diff-pair-row">
                      <label className="pcb-setting-row" htmlFor="pcb-diff-offset">
                        <span>ペア内差 (mm)</span>
                        <input
                          id="pcb-diff-offset"
                          className="pcb-text-input"
                          value={controller.diffPairOffset}
                          onChange={(event) => controller.setDiffPairOffset(event.target.value)}
                          title="0 なら完全一致。プラス側を短くする場合は正の値を指定"
                        />
                      </label>
                      <label className="pcb-setting-row" htmlFor="pcb-diff-tolerance">
                        <span>Tolerance (mm)</span>
                        <input
                          id="pcb-diff-tolerance"
                          className="pcb-text-input"
                          value={controller.diffPairTolerance}
                          onChange={(event) => controller.setDiffPairTolerance(event.target.value)}
                        />
                      </label>
                    </div>
                    {controller.diffPairs.length > 0 ? (
                      <ul className="pcb-diff-pair-list">
                        {controller.diffPairs.map((pair) => {
                          const delta = Math.abs(pair.lenPlus - pair.lenMinus);
                          return (
                            <li key={`${pair.base}-${pair.plus}-${pair.minus}`} className="pcb-diff-pair-item">
                              <span className="pcb-diff-pair-name">{pair.base}</span>
                              <span className="pcb-diff-pair-nets">
                                <span className="pcb-diff-pair-badge pcb-diff-pair-plus">+</span> {pair.plus} {pair.lenPlus > 0 ? `${(pair.lenPlus / 10).toFixed(1)}mm` : '—'}
                                <span className="pcb-diff-pair-badge pcb-diff-pair-minus">−</span> {pair.minus} {pair.lenMinus > 0 ? `${(pair.lenMinus / 10).toFixed(1)}mm` : '—'}
                              </span>
                              <span className="pcb-diff-pair-delta">Δ {(delta / 10).toFixed(1)}mm</span>
                            </li>
                          );
                        })}
                      </ul>
                    ) : (
                      <p className="pcb-diff-pair-empty">ペア未検出。ペア検出を押すか、手動でネット名を指定してください。</p>
                    )}
                    {controller.diffPairResult ? (
                      <div className="pcb-length-match-results">
                        <p className="pcb-length-match-summary">
                          {controller.diffPairResult.length} ペア処理 · 合計 +{controller.diffPairResult.reduce((s, r) => s + r.tracesAdded, 0)} セグメント
                        </p>
                        <ul className="pcb-length-match-list">
                          {controller.diffPairResult
                            .filter((r) => r.tracesAdded > 0)
                            .map((r) => (
                              <li key={r.base}>
                                <span className="pcb-net-progress-name">{r.base}</span>
                                <span className="pcb-net-progress-ratio">
                                  {r.plus} {(r.beforePlus / 10).toFixed(1)}→{(r.afterPlus / 10).toFixed(1)}mm ·{' '}
                                  {r.minus} {(r.beforeMinus / 10).toFixed(1)}→{(r.afterMinus / 10).toFixed(1)}mm
                                </span>
                              </li>
                            ))}
                        </ul>
                      </div>
                    ) : null}
                  </div>
                </>
              ) : null}

              {controller.activeTool !== 'autoroute' && controller.activeTool !== 'length_match' ? (
                <>
              {/* The status line is on the canvas (pcb-canvas-status); showing
                  it here too put every message on the page twice. */}

              {controller.selectedPart ? (
                <>
                  <h4 className="pcb-right-nav-subtitle">位置</h4>
                  <div className="pcb-part-lock-row">
                    <span>
                      {controller.selectedPart.locked
                        ? `Locked${controller.selectedPart.lockReason ? ` — ${controller.selectedPart.lockReason}` : ''}`
                        : 'Free to move'}
                    </span>
                    <button
                      type="button"
                      className="pcb-sync-button pcb-part-lock-button"
                      onClick={() => void controller.setSelectedPartLock(!controller.selectedPart?.locked)}
                    >
                      {controller.selectedPart.locked ? 'Release' : 'Lock'}
                    </button>
                  </div>
                  <h4 className="pcb-right-nav-subtitle">ピンとパッドの対応</h4>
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
                <section aria-label="ゾーンの充填">
                  <h4 className="pcb-right-nav-subtitle">ベタの充填</h4>
                  <div className="pcb-layer-list">
                  {/* KiCad's Unfill / Fill All: keep every zone outline, and
                      take the copper out while routing or fixing a mistake. */}
                  <button
                    type="button"
                    className="pcb-layer-button"
                    disabled={controller.zoneTool.busy || controller.zones.length === 0}
                    title="ゾーンの外形は残して、ベタ（銅箔）をすべて外す。DRC・Gerber にも入りません"
                    onClick={() => { void controller.zoneTool.unfill(); }}
                  >
                    <span className="pcb-layer-button-name">すべてのベタを外す</span>
                    <span className="pcb-layer-visibility">{controller.zones.length}</span>
                  </button>
                  <button
                    type="button"
                    className="pcb-layer-button"
                    disabled={controller.zoneTool.busy}
                    title="外したゾーンも含めて、すべてのゾーンにベタを入れる（いまの配線で充填）"
                    onClick={() => { void controller.zoneTool.refill(undefined, true); }}
                  >
                    <span className="pcb-layer-button-name">すべてのベタを入れる</span>
                    <span className="pcb-layer-visibility">{controller.unfilledZones.length > 0 ? `外し中 ${controller.unfilledZones.length}` : 'B'}</span>
                  </button>
                  </div>
                </section>
              ) : null}
              </>}

            />}
          </>
        ) : viewMode === 'view_3d' ? (
          <div className="pcb-editor-canvas-wrap pcb-editor-canvas-wrap-3d">
            <Suspense fallback={<div className="pcb-3d-loading">3Dビューアを読み込み中…</div>}>
            <Pcb3dView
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
            </Suspense>
          </div>
        ) : (
          <PcbFabPreview projectId={controller.projectId} />
        )}

        <PcbAnalysisPanel runnerSetupOpen={runnerSetupOpen} kind={analysisKind} onKindChange={setAnalysisKind} open={analysis && analysisPanelOpen} onClose={() => setAnalysisPanelOpen(false)} onResults={() => { setAnalysisPanelOpen(false); setAnalysisResultsOpen(true); }} dc={dc} thermal={thermal} emc={emc} />
        <PcbAnalysisResults projectId={controller.projectId} open={analysis && analysisResultsOpen} onClose={() => setAnalysisResultsOpen(false)} onNew={() => { setAnalysisResultsOpen(false); setAnalysisPanelOpen(true); }} selectedId={analysisKind === 'dc' ? dc.job?.id : analysisKind === 'radiation' ? emc.job?.id : thermal.job?.id} busy={dc.busy || thermal.busy || emc.busy} selectionError={viewError || (analysisKind === 'dc' ? dc.error : analysisKind === 'radiation' ? emc.error : thermal.error)} onSelect={selectAnalysisResult} />
        {analysis && viewError && <p className="pcb-analysis-warning" role="alert">{viewError}</p>}
        {analysis && <PcbAnalysisLegend kind={analysisKind} dc={dc} thermal={thermal} emc={emc} opacity={analysisOpacity} onOpacity={setAnalysisOpacity} radiationVisible={radiationVisible} onRadiationVisible={setRadiationVisible} />}


        {!viewOnly && viewMode === 'layout_2d' && showSettings ? (
          <Modal title="Board Setup" onClose={() => setShowSettings(false)} className="pcb-setup-dialog">
            <div className="overlay-content pcb-setup-body">
            <LanguageSelect />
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
                <PcbDesignRulesPanel rules={controller.designRules} />
              </div>
            </div>
          </Modal>
        ) : null}

        {!viewOnly && showDrc && viewMode === 'layout_2d' ? (
          <PcbDrcPanel
            projectId={controller.projectId}
            issues={controller.drcIssues}
            hasRun={controller.drcHasRun}
            running={drcRunning}
            onRerun={() => { void runDrc(); }}
            onSelectIssue={controller.selectDrcIssue}
            onClose={() => setShowDrc(false)}
          />
        ) : null}

        {!viewOnly && showNetlist ? (
          <div className="pcb-netlist-overlay" role="dialog" aria-label="Netlist" onClick={() => setShowNetlist(false)}>
            <div className="pcb-netlist-modal" onClick={(event) => event.stopPropagation()}>
              <div className="pcb-netlist-head">
                <span className="pcb-netlist-title">Netlist</span>
                <span className="pcb-netlist-subtitle">{netlist.length} nets</span>
                <button type="button" className="pcb-sync-button" onClick={() => setShowNetlist(false)}>
                  {uiText('閉じる', 'Close')}
                </button>
              </div>
              <div className="pcb-netlist-body">
                {netlist.length === 0 ? (
                  <p className="pcb-settings-empty">No nets</p>
                ) : (
                  netlist.map((net) => (
                    <div key={net.name} className="pcb-netlist-row">
                      <div className="pcb-netlist-row-main">
                        <span className="pcb-netlist-net">{net.name}</span>
                        <span className="pcb-netlist-pins">
                          {net.pins.length > 0
                            ? net.pins
                                .map((pin) => {
                                  const [ref, num] = pin.split(':');
                                  return num ? `${ref.toUpperCase()}:${num}` : pin;
                                })
                                .join(' · ')
                            : '—'}
                        </span>
                      </div>
                      {net.progress ? (
                        <div className="pcb-netlist-progress">
                          <div className="pcb-net-progress-row">
                            <span className="pcb-net-progress-ratio">
                              {net.progress.connected_segments}/{net.progress.required_segments}
                            </span>
                          </div>
                          <div className="pcb-net-progress-bar">
                            <span
                              className="pcb-net-progress-fill"
                              style={{ width: `${Math.round(net.progress.completion * 100)}%` }}
                            />
                          </div>
                        </div>
                      ) : (
                        <span className="pcb-netlist-noprogress">no progress</span>
                      )}
                    </div>
                  ))
                )}
              </div>
            </div>
          </div>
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
