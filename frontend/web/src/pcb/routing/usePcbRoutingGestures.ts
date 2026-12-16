import { diagnosticMessage } from '../../common/diagnostics';
import { describeFailure } from '../../common/messages';
import { LocalBoardCompute } from '../compute/localBoardCompute';
import { useEffect, useRef, useState } from 'react';
import { type Language, useLanguage, useText } from '../../common/language';
import { LocalRoutePreview, requireLocalPreview } from '../compute/localRoutePreview';
import { LatestRequestQueue } from '../../common/latestRequestQueue';
import type { BusAnchor } from './busRouting';
import { canConnectedDragTraces, hasInteriorContacts, pickDragEndpoint, pickRouteDragTrace } from '../dragConnectedTrace';
import { padSupportsCopperLayer, type PcbLayerId, type PcbNetSetting, type PcbSegment, type PcbSelected, type PcbTool, type PcbVia } from '../types';
import type { usePcbBoardState } from '../usePcbBoardState';
import type { LiveBoardPad, NetAnchor } from '../usePcbConnectivityGeometry';
import type { usePcbRouteInteraction } from './usePcbRouteInteraction';

type Point = { x: number; y: number };
type BoardState = ReturnType<typeof usePcbBoardState>;
type Params = {
  projectId: string;
  routingRevision: object;
  activeTool: PcbTool;
  activeLayer: PcbLayerId;
  setActiveLayer: (layer: PcbLayerId) => void;
  netSettings: Record<string, PcbNetSetting>;
  traceWidth: number;
  netAnchors: NetAnchor[];
  snappedCursor: Point | null;
  traces: PcbSegment[];
  vias: PcbVia[];
  livePads: LiveBoardPad[];
  visibleLayers: Set<PcbLayerId>;
  selectedItems: NonNullable<PcbSelected>[];
  selectItems: (items: NonNullable<PcbSelected>[]) => void;
  routeInteraction: Pick<ReturnType<typeof usePcbRouteInteraction>, 'pendingStart' | 'routeAt'>;
  flushPendingWrite: BoardState['flushPendingWrite'];
  applyServerBoard: BoardState['applyServerBoard'];
  setStatus: (status: string) => void;
};

const ROUTE_START_SLACK_PX = 4;

function nearestPadAtPointer(
  netAnchors: readonly NetAnchor[],
  layer: PcbLayerId,
  point: Point,
  slack: number,
  netName?: string,
): NetAnchor | undefined {
  return netAnchors
    .filter((anchor) => (
      (!netName || anchor.netName === netName)
      && padSupportsCopperLayer(anchor, layer)
      && Math.abs(anchor.x - point.x) <= anchor.padW / 2 + slack
      && Math.abs(anchor.y - point.y) <= anchor.padH / 2 + slack
    ))
    .sort((a, b) => Math.hypot(a.x - point.x, a.y - point.y) - Math.hypot(b.x - point.x, b.y - point.y))[0];
}

/** Snap a dragged trace endpoint to an eligible same-net pad, via, or other
 * trace endpoint under the raw pointer before falling back to the grid point. */
export function snapDragEndpointTarget({
  trace,
  endpoint,
  point,
  raw,
  unitsPerPixel,
  netAnchors,
  vias,
  traces,
}: {
  trace: PcbSegment;
  endpoint: 'start' | 'end';
  point: Point;
  raw: Point;
  unitsPerPixel: number;
  netAnchors: readonly NetAnchor[];
  vias: readonly PcbVia[];
  traces: readonly PcbSegment[];
}): Point {
  if (!trace.netName) return point;
  const slack = ROUTE_START_SLACK_PX * unitsPerPixel;
  const join = endpoint === 'start' ? { x: trace.x1, y: trace.y1 } : { x: trace.x2, y: trace.y2 };
  const fixed = endpoint === 'start' ? { x: trace.x2, y: trace.y2 } : { x: trace.x1, y: trace.y1 };

  const padTarget = nearestPadAtPointer(netAnchors, trace.layer, raw, slack, trace.netName);
  if (padTarget) return { x: padTarget.x, y: padTarget.y };

  const viaTarget = vias
    .filter((via) => via.netName === trace.netName
      && Math.hypot(via.x - raw.x, via.y - raw.y) <= (via.diameter ?? 6) / 2 + slack)
    .sort((a, b) => Math.hypot(a.x - raw.x, a.y - raw.y) - Math.hypot(b.x - raw.x, b.y - raw.y))[0];
  if (viaTarget) return { x: viaTarget.x, y: viaTarget.y };

  let bestTracePoint: Point | undefined;
  let bestTraceDist = Infinity;
  for (const other of traces) {
    if (other.id === trace.id || other.layer !== trace.layer || other.netName !== trace.netName) continue;
    const hitRadius = Math.max(other.width, trace.width) / 2 + slack;
    for (const candidate of [{ x: other.x1, y: other.y1 }, { x: other.x2, y: other.y2 }]) {
      if (Math.hypot(candidate.x - join.x, candidate.y - join.y) <= 1e-4) continue;
      if (Math.hypot(candidate.x - fixed.x, candidate.y - fixed.y) <= 1e-4) continue;
      const dist = Math.hypot(candidate.x - raw.x, candidate.y - raw.y);
      if (dist <= hitRadius && dist < bestTraceDist) {
        bestTraceDist = dist;
        bestTracePoint = candidate;
      }
    }
  }
  return bestTracePoint ?? point;
}

/** The single-span planner pins branches, pads and via stacks. Group
 * moves cannot split an interior tap. */
export function blocksDragForInteriorContacts(
  drag: { endpoint?: 'start' | 'end'; group: readonly PcbSegment[] },
  traces: readonly PcbSegment[],
  vias: readonly PcbVia[],
  livePads: readonly LiveBoardPad[],
): boolean {
  if (drag.endpoint || drag.group.length === 1) return false;
  return drag.group.some(trace => !trace.bulge && hasInteriorContacts(trace, traces, vias, livePads));
}

/** Why the server refused a bus route, in the editor's words. The server
 * names the member that failed; that is what the operator needs to see. */
export function busRefusal(body: string, language: Language = 'ja'): string {
  const en = language === 'en';
  let reason = body;
  try { reason = (JSON.parse(body) as { error?: string }).error ?? body; } catch { /* plain text */ }
  const blocked = /^no clear route for (.+)$/.exec(reason);
  if (blocked) {
    return en
      ? `No clear route found for ${blocked[1]}. Remove or reposition conflicting traces or obstacles.`
      : `${blocked[1]} の経路が見つかりません（障害物を避けられません）。この線を外すか、位置を変えてください`;
  }
  const unmatched = /^no matching destination pad for (.+)$/.exec(reason);
  if (unmatched) {
    return en
      ? `No matching destination pad for ${unmatched[1]} on the clicked part.`
      : `${unmatched[1]} の接続先パッドが、クリックした部品にありません`;
  }
  const open = /^route for (.+) does not connect its endpoints$/.exec(reason);
  if (open) {
    return en
      ? `Cannot connect ${open[1]} between both endpoints.`
      : `${open[1]} を両端までつなげられません`;
  }
  if (reason === 'bus route fails board validation') {
    return en
      ? 'Cannot route bus because the result violates design rules.'
      : '引いた結果がデザインルールに違反するため、配線できません';
  }
  if (reason === 'no clear bus route') {
    return en ? 'No clear route around obstacles.' : '障害物を避ける経路が見つかりません';
  }
  if (reason === 'route the bus away from its pads before changing layer') {
    return en
      ? 'Click open space first to route the bus away from its pads before changing layers.'
      : '先に空きスペースをクリックして、束をパッドから引き出してください';
  }
  if (reason === 'no room for the via row') {
    return en
      ? 'No room for the via row. Route the bus further into open space and try again.'
      : 'ビアを並べる場所がありません。束をもう少し先まで引いてから試してください';
  }
  if (reason === 'the via row fails board validation') {
    return en
      ? 'The via row violates design rules. Route the bus into clearer space and try again.'
      : 'ビア列がデザインルールに違反します。周りの空いた場所まで束を引いてから試してください';
  }
  return reason || (en ? 'No clear route around obstacles.' : '障害物を避ける経路が見つかりません');
}

/** Human-readable explanation when server board validation rejects a trace drag. */
export function dragValidationRefusal(result: DragRouteResult, language: Language = 'ja'): string {
  const en = language === 'en';
  const issue = result.preview.regression_issues?.[0];
  if (!issue) {
    return en ? 'Cannot maintain connections or clearance' : '接続またはクリアランスを維持できません';
  }
  switch (issue.code) {
    case 'DFM_TRACE_SPACING':
    case 'DFM_TRACE_PAD_SPACING':
    case 'DFM_VIA_SPACING':
    case 'DFM_VIA_TO_PAD':
      if (en) {
        return issue.message
          ? `Cannot maintain clearance (${issue.code}: ${issue.message})`
          : `Cannot maintain clearance (${issue.code})`;
      }
      return issue.message
        ? `クリアランスを維持できません (${issue.code}: ${diagnosticMessage({code:issue.code ?? "",message:issue.message},'ja')})`
        : `クリアランスを維持できません (${issue.code})`;
    case 'DFM_SHORT_SEGMENT':
      return en
        ? 'Cannot move trace: would create a short segment under 0.3 mm'
        : '0.3 mm 未満の短い配線セグメントが発生するため移動できません';
    case 'DFM_ACUTE_CORNER':
      return en
        ? 'Cannot move trace: would create an acute corner (< 90°)'
        : '鋭角（90°未満）の配線コーナーが発生するため移動できません';
    case 'DFM_NON_45_SEGMENT':
      return en
        ? 'Cannot move trace: would create a non-0°/45°/90° angle'
        : '0°/45°/90° 以外の角度の配線が発生するため移動できません';
    case 'DFM_BOARD_EDGE':
      return en
        ? 'Cannot maintain clearance from board outline'
        : '基板外形とのクリアランスを維持できません';
    default:
      return issue.message ? diagnosticMessage({code:issue.code ?? "",message:issue.message},language) : (en ? 'Cannot maintain connections or clearance' : '接続またはクリアランスを維持できません');
  }
}

type DragRouteInput = { traces: Array<{ id: string; layer: string; width: number; net_name?: string; bulge?: number; x1: number; y1: number; x2: number; y2: number }>; picked_id: string; grab_x: number; grab_y: number; cursor_x: number; cursor_y: number; drag_endpoint?: 'start' | 'end' };
type DragRouteResult = { preview: { candidate_id: string; safe_to_apply: boolean; regression_issue_count: number; new_issue_count: number; regression_issues?: Array<{ code?: string; message?: string }>; diff_pair_metrics?: Array<{ new_signal_issues?: unknown[] }> }; traces: Array<{ id: string; layer: PcbLayerId; width: number; net_name?: string; bulge?: number; x1: number; y1: number; x2: number; y2: number }>; removed_trace_ids?: string[] };
type LocalDragResult = Pick<DragRouteResult, 'traces' | 'removed_trace_ids'> & { error?: string };
type BusRouteResult = DragRouteResult & { members: Array<{ net_name: string; tip_trace_id: string; end_x: number; end_y: number }> };
type LocalBusResult = Pick<BusRouteResult, 'traces' | 'members'> & { error?: string };
type BusViaResult = DragRouteResult & { members: Array<{ net_name: string; tip_trace_id: string; via_id: string; end_x: number; end_y: number }> };

/** Owns bus routing and connected-trace gestures, including preview queues and commit guards. */
export function usePcbRoutingGestures({
    projectId, routingRevision, activeTool, activeLayer, setActiveLayer,
    netSettings, traceWidth, netAnchors, snappedCursor,
    traces, vias, livePads, visibleLayers,
    selectedItems, selectItems, routeInteraction, flushPendingWrite,
    applyServerBoard, setStatus,
}: Params) {
  const language = useLanguage();
  const uiText = useText();
  const languageRef = useRef(language);
  const uiTextRef = useRef(uiText);
  languageRef.current = language;
  uiTextRef.current = uiText;
  const routeDragRef = useRef<{ trace: PcbSegment; group: PcbSegment[]; endpoint?: 'start' | 'end'; start: { x: number; y: number }; raw: { x: number; y: number }; slack: number; moved: boolean; last: { x: number; y: number }; fromHandle?: boolean; fromMove?: boolean; selectionOnClick?: NonNullable<PcbSelected>[] } | null>(null);
  const routeDragBusy = useRef(false);
  const [routeDragPreview, setRouteDragPreview] = useState<PcbSegment[]>([]);
  const [routeDragRemovedIds, setRouteDragRemovedIds] = useState<string[]>([]);
  const localDrag = useRef<LocalRoutePreview<LocalDragResult> | null>(null);
  const dragContext = useRef(0);
  useEffect(() => {
    dragContext.current++;
    localDrag.current?.invalidate();
    routeDragQueue.current?.invalidate();
    setRouteDragPreview([]); setRouteDragRemovedIds([]);
  }, [projectId, routingRevision]);
  useEffect(() => () => { localDrag.current?.dispose(); routeDragQueue.current?.invalidate(); }, []);
  const routeDragQueue = useRef<LatestRequestQueue<{ url: string; body: DragRouteInput; point: { x: number; y: number } }> | null>(null);
  if (!routeDragQueue.current) routeDragQueue.current = new LatestRequestQueue(async (item, generation) => {
    try {
      localDrag.current ??= new LocalRoutePreview<LocalDragResult>();
      const local = await localDrag.current.preview({
        contextKey: `${item.url}|${dragContext.current}`, url: item.url,
        body: JSON.stringify(item.body), point: { x: item.body.cursor_x, y: item.body.cursor_y },
      });
      if (!routeDragQueue.current?.isCurrent(generation) || !routeDragRef.current) return;
      if (local === null) return;
      if (local.error) throw new Error(uiTextRef.current('この位置を通る経路がありません', 'No clear route through this position'));
      setRouteDragPreview(local.traces.map(t => ({ ...t, netName: t.net_name })));
      setRouteDragRemovedIds(local.removed_trace_ids ?? []);
      setStatus(uiTextRef.current('ドラッグ中: 経路候補を表示しています', 'Dragging: showing route candidate'));
    } catch (error) {
      if (!routeDragQueue.current?.isCurrent(generation) || !routeDragRef.current) return;
      setRouteDragPreview([]);
      setRouteDragRemovedIds([]);
      setStatus(uiTextRef.current(`経路を作れません: ${(error as Error).message}`, `Cannot create route: ${(error as Error).message}`));
    }
  });
  const [busAnchors, setBusAnchors] = useState<BusAnchor[]>([]);
  const busBusy = useRef(false);
  const busGeneration = useRef(0);
  const [busPointer, setBusPointer] = useState<{ x: number; y: number; units: number } | null>(null);
  const [busPreview, setBusPreview] = useState<LocalBusResult | null>(null);
  const viaCompute = useRef(new LocalBoardCompute());
  useEffect(() => () => viaCompute.current.dispose(), [projectId]);
  useEffect(() => { viaCompute.current.cancel(); }, [activeTool, activeLayer]);
  const localBus = useRef<LocalRoutePreview<LocalBusResult> | null>(null);
  const busWantedKey = useRef('');
  const busQueue = useRef<LatestRequestQueue<{ url: string; key: string }> | null>(null);
  if (!busQueue.current) busQueue.current = new LatestRequestQueue(async (item, generation) => {
    try {
      const { end_x, end_y, ...context } = JSON.parse(item.key) as { end_x: number; end_y: number; [key: string]: unknown };
      localBus.current ??= new LocalRoutePreview<LocalBusResult>();
      const local = await localBus.current.preview({
        contextKey: `${item.url}|${JSON.stringify(context)}`, url: item.url, body: item.key, point: { x: end_x, y: end_y },
      });
      if (!busQueue.current?.isCurrent(generation) || busWantedKey.current !== item.key) return;
      if (local === null) return;
      if (local.error) throw new Error(busRefusal(JSON.stringify({ error: local.error }), languageRef.current));
      setBusPreview(local);
      setStatus(uiTextRef.current(
        `バス ${local.members.length} 本の経路候補を表示しています。クリックで接続と干渉を確認します`,
        `Showing bus route candidates (${local.members.length} traces). Click to check connections and clearance`,
      ));
    } catch (error) {
      if (!busQueue.current?.isCurrent(generation) || busWantedKey.current !== item.key) return;
      setBusPreview(null); setStatus((error as Error).message);
    }
  });
  useEffect(() => {
    localBus.current?.invalidate(); busQueue.current?.invalidate();
    setBusPreview(null);
  }, [projectId, routingRevision, busAnchors, activeLayer, activeTool, netSettings, traceWidth]);
  useEffect(() => () => { localBus.current?.dispose(); busQueue.current?.invalidate(); }, []);
  useEffect(() => {
    routeDragRef.current = null;
    localDrag.current?.invalidate();
    routeDragQueue.current?.invalidate();
    setRouteDragPreview([]);
    setRouteDragRemovedIds([]);
    busGeneration.current++;
    setBusAnchors([]);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeTool]);

  /// A bus layer change moves the active layer itself and keeps its members.
  const keepBusOnLayerChange = useRef(false);
  useEffect(() => {
    if (keepBusOnLayerChange.current) {
      keepBusOnLayerChange.current = false;
      return;
    }
    localBus.current?.invalidate(); busQueue.current?.invalidate(); viaCompute.current.cancel();
    setBusPreview(null);
    busGeneration.current++;
    setBusAnchors([]);
  }, [projectId, activeLayer]);

  function busRequest(point: { x: number; y: number }, destinationPad: boolean) {
    // A free end moves the bus by a whole number of router steps from its
    // lead member. An arbitrary offset left each member a hair-length last
    // segment at an odd angle, from the router's last node to the exact point.
    const lead = busAnchors[0];
    const BUS_STEP = 0.5;
    const end = destinationPad || !lead ? point : {
      x: lead.x + Math.round((point.x - lead.x) / BUS_STEP) * BUS_STEP,
      y: lead.y + Math.round((point.y - lead.y) / BUS_STEP) * BUS_STEP,
    };
    return JSON.stringify({ sources: busAnchors.map(a => ({ component_id: a.componentId, component_path: a.componentPath ?? null, pin: a.pinNumber, net_name: a.netName, x: a.x, y: a.y, width: netSettings[a.netName]?.traceWidth ?? traceWidth, tip_trace_id: a.tipTraceId ?? null, start_via_id: a.viaId ?? null })), layer: activeLayer, end_x: end.x, end_y: end.y, destination_pad: destinationPad });
  }

  function padAtPointer(point: Point, unitsPerPixel: number): NetAnchor | undefined {
    return nearestPadAtPointer(netAnchors, activeLayer, point, 2 * unitsPerPixel);
  }

  const hoverBusPad = busPointer && busAnchors.length >= 2
    ? padAtPointer(busPointer, busPointer.units) : undefined;
  // A pointer still on the bus's own tip (as it is right after a leg or a via
  // row lands) asks for nothing: a zero-length leg only reported "no route".
  // Less than a couple of tenths of a millimetre is the pointer resting where
  // the click left it, not a new leg.
  const busPointerMoved = !!snappedCursor && busAnchors.length > 0
    && Math.hypot(snappedCursor.x - busAnchors[0].x, snappedCursor.y - busAnchors[0].y) >= 2;
  const hoverBusKey = activeTool === 'route' && busAnchors.length >= 2 && snappedCursor && (hoverBusPad ? busAnchors.some(a => a.netName === hoverBusPad.netName) : busPointerMoved)
    ? busRequest(hoverBusPad ? { x: hoverBusPad.x, y: hoverBusPad.y } : snappedCursor, !!hoverBusPad) : '';
  useEffect(() => {
    busWantedKey.current = hoverBusKey;
    busQueue.current?.invalidate();
    setBusPreview(null);
    if (hoverBusKey) busQueue.current?.submit({ url: `/api/v1/projects/${encodeURIComponent(projectId)}/board/bus-route-preview`, key: hoverBusKey });
  }, [hoverBusKey, projectId, routingRevision, busAnchors, activeLayer, activeTool, netSettings, traceWidth]);

  async function commitBusRoute(end: { x: number; y: number }, destinationPad: boolean) {
    const anchors = busAnchors;
    if (busBusy.current || anchors.length < 2) return;
    const key = busRequest(end, destinationPad);
    const generation = busGeneration.current;
    busBusy.current = true;
    localBus.current?.invalidate(); busQueue.current?.invalidate();
    setStatus(uiText('バス配線の経路と接続を確認しています…', 'Checking bus routes and connections…'));
    try {
      await flushPendingWrite();
      const base = `/api/v1/projects/${encodeURIComponent(projectId)}`;
      const compute = async () => {
        const response = await fetch(`${base}/board/bus-route-preview`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: key });
        if (!response.ok) throw new Error(busRefusal(await response.text(), language));
        return await response.json() as BusRouteResult;
      };
      const { end_x, end_y } = JSON.parse(key);
      const local = await requireLocalPreview<LocalBusResult>({ contextKey: key, url: `${base}/board/bus-route-preview`, body: key, point: { x: end_x, y: end_y } });
      if (local.error) throw new Error(busRefusal(JSON.stringify({ error: local.error }), language));
      const candidate = await compute();
      if (!candidate.preview.candidate_id) throw new Error(uiText('接続またはクリアランスを維持できません', 'Cannot maintain connections or clearance'));
      if (generation !== busGeneration.current) return;
      const applied = await fetch(`${base}/board/candidates/${encodeURIComponent(candidate.preview.candidate_id)}/apply`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' });
      if (!applied.ok) throw new Error(await applied.text());
      const result = await applied.json();
      if (!result.result?.project?.board) throw new Error(uiText('更新後の基板を取得できませんでした', 'Failed to load updated board'));
      applyServerBoard(
        result.result.project.board,
        destinationPad
          ? uiText('バス配線を接続しました', 'Bus route connected')
          : uiText('バス配線を追加しました。クリックで続行、Escで終了', 'Bus route added. Click to continue, Esc to finish'),
      );
      if (generation !== busGeneration.current) return;
      setBusAnchors(destinationPad ? [] : anchors.map(anchor => {
        const member = candidate.members.find(m => m.net_name === anchor.netName);
        if (!member) throw new Error(uiText('配線端を取得できませんでした', 'Failed to resolve route endpoint'));
        return { ...anchor, x: member.end_x, y: member.end_y, tipTraceId: member.tip_trace_id, viaId: undefined };
      }));
    } catch (error) { setStatus(uiText(`バス配線を追加できませんでした: ${describeFailure('ja', error)}`, `Failed to add bus route: ${describeFailure('en', error)}`)); }
    finally { busBusy.current = false; }
  }

  /// The layer key with a bus in hand: fan the members out to a row of vias
  /// and carry on with all of them on `nextLayer`.
  async function busLayerChange(nextLayer: PcbLayerId) {
    const anchors = busAnchors;
    if (busBusy.current || anchors.length < 2) return;
    if (anchors.some(a => !a.tipTraceId)) {
      setStatus(uiText(
        '束の層を変えるには、先に空きスペースをクリックしてパッドから引き出してください',
        'Click open space first to route the bus away from pads before changing layers',
      ));
      return;
    }
    if (anchors.some(a => a.viaId)) {
      setStatus(uiText(
        'ビアを打った直後です。先にこの層で束を引いてください',
        'Just placed vias. Route the bus on this layer before switching again',
      ));
      return;
    }
    const generation = busGeneration.current;
    busBusy.current = true;
    setStatus(uiText('束のビア列を配置しています…', 'Placing bus via row…'));
    try {
      await flushPendingWrite();
      if (generation !== busGeneration.current) return;
      const { result: candidate, board } = await viaCompute.current.commit<BusViaResult>(projectId, { kind: 'bus_via', options: {
          sources: anchors.map(a => ({ component_id: a.componentId, component_path: a.componentPath ?? null, pin: a.pinNumber, net_name: a.netName, x: a.x, y: a.y, width: netSettings[a.netName]?.traceWidth ?? traceWidth, tip_trace_id: a.tipTraceId ?? null })),
          layer: activeLayer, next_layer: nextLayer,
        } });
      applyServerBoard(board, uiText('束をビアで別の層へ移しました', 'Moved bus to another layer with vias'));
      if (generation !== busGeneration.current) return;
      const next = anchors.map(anchor => {
        const member = candidate.members.find(m => m.net_name === anchor.netName);
        if (!member) throw new Error(uiText('ビアの位置を取得できませんでした', 'Failed to resolve via position'));
        return { ...anchor, x: member.end_x, y: member.end_y, tipTraceId: member.tip_trace_id, viaId: member.via_id };
      });
      keepBusOnLayerChange.current = true;
      setBusAnchors(next);
      setActiveLayer(nextLayer);
    } catch (error) { setStatus(uiText(`束の層を切り替えられませんでした: ${describeFailure('ja', error)}`, `Failed to switch bus layer: ${describeFailure('en', error)}`)); }
    finally { busBusy.current = false; }
  }

  function dragRouteInput(drag: NonNullable<typeof routeDragRef.current>): DragRouteInput {
    const tracesInput = drag.group.map(t => ({ id: t.id, layer: t.layer, width: t.width, net_name: t.netName, bulge: t.bulge, x1: t.x1, y1: t.y1, x2: t.x2, y2: t.y2 }));
    if (drag.endpoint) {
      const join = drag.endpoint === 'start' ? { x: drag.trace.x1, y: drag.trace.y1 } : { x: drag.trace.x2, y: drag.trace.y2 };
      return { traces: tracesInput, picked_id: drag.trace.id, grab_x: join.x, grab_y: join.y, cursor_x: drag.last.x, cursor_y: drag.last.y, drag_endpoint: drag.endpoint };
    }
    return { traces: tracesInput, picked_id: drag.trace.id, grab_x: drag.raw.x, grab_y: drag.raw.y, cursor_x: drag.raw.x + drag.last.x - drag.start.x, cursor_y: drag.raw.y + drag.last.y - drag.start.y };
  }

  async function commitConnectedTraceDrag(drag: NonNullable<typeof routeDragRef.current>) {
    if (blocksDragForInteriorContacts(drag, traces, vias, livePads)) {
      setRouteDragPreview([]);
      setRouteDragRemovedIds([]);
      setStatus(uiText(
        '分岐、パッド、ビアのある区間は1本ずつ移動してください。',
        'Move one trace at a time at branches, pads and vias.',
      ));
      return;
    }
    routeDragBusy.current = true;
    setStatus(uiText('配線の接続と干渉を確認しています…', 'Checking trace connections and clearance…'));
    try {
      await flushPendingWrite();
      const base = `/api/v1/projects/${encodeURIComponent(projectId)}`;
      const compute = async () => {
        const response = await fetch(`${base}/board/drag-route-preview`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(dragRouteInput(drag)) });
        if (!response.ok) throw new Error(await response.text());
        return await response.json() as DragRouteResult;
      };
      const input = dragRouteInput(drag);
      const local = await requireLocalPreview<LocalDragResult>({ contextKey: 'commit', url: `${base}/board/drag-route-preview`, body: JSON.stringify(input), point: { x: input.cursor_x, y: input.cursor_y } });
      if (local.error) throw new Error(uiText('この位置を通る経路がありません', 'No clear route through this position'));
      const candidate = await compute();
      if (!candidate.preview.candidate_id) throw new Error(dragValidationRefusal(candidate, language));
      const applied = await fetch(`${base}/board/candidates/${encodeURIComponent(candidate.preview.candidate_id)}/apply`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' });
      if (!applied.ok) throw new Error(await applied.text());
      const result = await applied.json();
      if (!result.result?.project?.board) throw new Error(uiText('更新後の基板を取得できませんでした', 'Failed to load updated board'));
      applyServerBoard(result.result.project.board, uiText('接続を保って配線を移動しました', 'Moved trace while keeping connections'));
      if (drag.fromHandle) {
        const boardTraceIds = new Set((result.result.project.board.traces ?? []).map((t: { id: string }) => t.id));
        const reselected = candidate.traces
          .filter((t) => boardTraceIds.has(t.id) && (!candidate.traces.some(c => c.bulge) || t.id === drag.trace.id))
          .map((t) => ({ kind: 'trace' as const, id: t.id }));
        selectItems(reselected);
      } else if (drag.fromMove) {
        const boardTraceIds = new Set((result.result.project.board.traces ?? []).map((t: { id: string }) => t.id));
        const created = candidate.traces.filter((t) => boardTraceIds.has(t.id));
        const vx = drag.trace.x2 - drag.trace.x1;
        const vy = drag.trace.y2 - drag.trace.y1;
        const vLen = Math.hypot(vx, vy);
        const parallel = created.filter((t) => {
          const tx = t.x2 - t.x1;
          const ty = t.y2 - t.y1;
          const tLen = Math.hypot(tx, ty);
          return vLen > 1e-6 && tLen > 1e-6 && Math.abs(vx * ty - vy * tx) <= 1e-4 * vLen * tLen;
        });
        let chosen: typeof created;
        if (created.some(t => t.bulge)) {
          chosen = created.filter(t => drag.group.some(old => old.id === t.id));
        } else if (drag.group.length === 1) {
          const longest = [...(parallel.length > 0 ? parallel : created)]
            .sort((a, b) => Math.hypot(b.x2 - b.x1, b.y2 - b.y1) - Math.hypot(a.x2 - a.x1, a.y2 - a.y1))[0];
          chosen = longest ? [longest] : [];
        } else {
          chosen = parallel.length > 0 ? parallel : created.slice(0, 1);
        }
        selectItems(chosen.map((t) => ({ kind: 'trace' as const, id: t.id })));
      } else {
        selectItems([]);
      }
    } catch (error) {
      setStatus(uiText(`配線を移動できませんでした: ${describeFailure('ja', error)}`, `Failed to move trace: ${describeFailure('en', error)}`));
    } finally { routeDragBusy.current = false; setRouteDragPreview([]); setRouteDragRemovedIds([]); }
  }

  /** Start dragging one endpoint/corner handle of a routed trace while keeping connections intact. */
  function startEndpointDrag(trace: PcbSegment, endpoint: 'start' | 'end') {
    if (routeDragBusy.current || busBusy.current || !trace.netName) return;
    const join = endpoint === 'start' ? { x: trace.x1, y: trace.y1 } : { x: trace.x2, y: trace.y2 };
    dragContext.current++;
    localDrag.current?.invalidate();
    routeDragQueue.current?.invalidate();
    routeDragRef.current = {
      trace,
      group: [trace],
      endpoint,
      start: join,
      raw: join,
      slack: 0,
      moved: true,
      last: join,
      fromHandle: true,
    };
  }

  /** Start connected mid-segment trace sliding directly from Move mode. */
  function startMoveTraceDrag(
    trace: PcbSegment,
    group: PcbSegment[],
    point: Point,
    raw: Point,
    unitsPerPixel: number,
    selectionOnClick: NonNullable<PcbSelected>[],
  ): boolean {
    if (routeDragBusy.current || busBusy.current || !canConnectedDragTraces(group)) return false;
    dragContext.current++;
    localDrag.current?.invalidate();
    routeDragQueue.current?.invalidate();
    routeDragRef.current = {
      trace,
      group,
      start: point,
      raw,
      slack: 3 * unitsPerPixel,
      moved: false,
      last: point,
      fromMove: true,
      selectionOnClick,
    };
    return true;
  }

  function start(point: Point, { x, y }: Point, unitsPerPixel: number, additive: boolean, clickCount = 1) {
    if (routeDragBusy.current || busBusy.current) return;
    const pickedPad = padAtPointer({ x, y }, unitsPerPixel);
    if (additive && !routeInteraction.pendingStart) {
      if (!pickedPad) { setStatus(uiText('Shiftを押しながら開始パッドをクリックしてください。', 'Hold Shift and click start pads to select them.')); return; }
      if (busAnchors.some(a => a.tipTraceId)) { setStatus(uiText('配線中は開始パッドを変更できません。Escで終了してください。', 'Cannot change start pads while routing. Press Esc to finish.')); return; }
      const exists = busAnchors.some(a => a.key === pickedPad.key);
      if (!exists && busAnchors.some(a => a.netName === pickedPad.netName)) { setStatus(uiText('開始パッドは各ネットから1つ選択してください。', 'Select only one start pad per net.')); return; }
      const next = exists ? busAnchors.filter(a => a.key !== pickedPad.key) : [...busAnchors, pickedPad];
      setBusAnchors(next);
      setStatus(uiText(`バス開始パッド ${next.length} 個。Shift+クリックで追加、クリックで配線。`, `${next.length} bus start pad(s) selected. Shift+click to add, click to route.`));
      return;
    }
    if (busAnchors.length) {
      if (busAnchors.length < 2) { setStatus(uiText('バスの開始パッドを2個以上選択してください。', 'Select at least 2 start pads for bus routing.')); return; }
      if (pickedPad && !busAnchors.some(a => a.netName === pickedPad.netName)) { setStatus(uiText('選んだネットの接続先パッド、または空き領域をクリックしてください。', 'Click a destination pad for the selected nets or click open space.')); return; }
      const end = pickedPad ? { x: pickedPad.x, y: pickedPad.y } : point;
      void commitBusRoute(end, !!pickedPad);
      return;
    }
    if (!routeInteraction.pendingStart) {
      const trace = pickRouteDragTrace(traces, visibleLayers, activeLayer, x, y, unitsPerPixel);
      if (trace) {
        const selectedTraceIds = selectedItems.filter(item => item.kind === 'trace').map(item => item.id);
        const group = selectedTraceIds.includes(trace.id) && selectedTraceIds.length > 1
          ? traces.filter(item => selectedTraceIds.includes(item.id)) : [trace];
        if (group.some(item => item.layer !== trace.layer || !item.netName) || selectedItems.some(item => item.kind !== 'trace') && group.length > 1) {
          setStatus(uiText('同じ銅層の配線だけを選択してください。', 'Select traces on the same copper layer only.'));
          return;
        }
        const endpoint = group.length === 1 ? pickDragEndpoint(trace, x, y, unitsPerPixel) : undefined;
        dragContext.current++; localDrag.current?.invalidate();
        routeDragQueue.current?.invalidate();
        routeDragRef.current = { trace, group, endpoint, start: point, raw: { x, y }, slack: 3 * unitsPerPixel, moved: false, last: point };
        return;
      }
    }
    // A via or trace end is picked at the raw pointer, as selection does:
    // the grid-snapped point can fall off thin copper.
    void routeInteraction.routeAt(point, { point: { x, y }, slack: ROUTE_START_SLACK_PX * unitsPerPixel }, clickCount);
    return;
  }

  function move(point: Point, { x, y }: Point, unitsPerPixel: number): boolean {
    if (activeTool === 'route' && busAnchors.length >= 2) setBusPointer({ x, y, units: unitsPerPixel });

    const drag = routeDragRef.current;
    if (drag) {
      if (Math.hypot(x - drag.raw.x, y - drag.raw.y) > drag.slack) drag.moved = true;
      if (drag.moved) {
        if (drag.trace.layer !== activeLayer) setActiveLayer(drag.trace.layer);
        const nextTarget = drag.endpoint
          ? snapDragEndpointTarget({ trace: drag.trace, endpoint: drag.endpoint, point, raw: { x, y }, unitsPerPixel, netAnchors, vias, traces })
          : point;
        if (nextTarget.x !== drag.last.x || nextTarget.y !== drag.last.y) {
          drag.last = nextTarget;
          routeDragQueue.current?.submit({ url: `/api/v1/projects/${encodeURIComponent(projectId)}/board/drag-route-preview`, body: dragRouteInput(drag), point: nextTarget });
        }
      }
      return true;
    }

    return false;
  }

  function finish(): boolean {
    const drag = routeDragRef.current;
    if (drag) {
      routeDragRef.current = null;
      localDrag.current?.invalidate();
      routeDragQueue.current?.invalidate();
      if (!drag.moved && !drag.fromHandle) {
        setRouteDragPreview([]);
        setRouteDragRemovedIds([]);
        if (drag.fromMove) {
          selectItems(drag.selectionOnClick ?? [{ kind: 'trace', id: drag.trace.id }]);
          return true;
        }
        void routeInteraction.routeAt(drag.start, { point: drag.raw, slack: ROUTE_START_SLACK_PX * drag.slack / 3 });
      } else if (drag.endpoint
        ? Math.hypot(
            drag.last.x - (drag.endpoint === 'start' ? drag.trace.x1 : drag.trace.x2),
            drag.last.y - (drag.endpoint === 'start' ? drag.trace.y1 : drag.trace.y2),
          ) > 1e-6
        : drag.last.x !== drag.start.x || drag.last.y !== drag.start.y) {
        void commitConnectedTraceDrag(drag);
      } else { setRouteDragPreview([]); setRouteDragRemovedIds([]); }
      return true;
    }
    return false;
  }

  function cancel(): boolean {
    const hadActive = routeDragRef.current !== null || busAnchors.length > 0;
    routeDragRef.current = null;
    localDrag.current?.invalidate();
    routeDragQueue.current?.invalidate();
    setRouteDragPreview([]);
    setRouteDragRemovedIds([]);
    localBus.current?.invalidate(); busQueue.current?.invalidate(); viaCompute.current.cancel();
    setBusPreview(null);
    busGeneration.current++;
    setBusAnchors([]);
    return hadActive;
  }

  function isDragBusy(): boolean {
    return routeDragBusy.current || busBusy.current;
  }

  return { start, startEndpointDrag, startMoveTraceDrag, isDragBusy, move, finish, cancel, busLayerChange, routeDragPreview, routeDragRemovedIds, busAnchors, busPreview };
}
