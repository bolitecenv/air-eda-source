import { localText } from '../../common/catalog';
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
  let reason = body;
  try { reason = (JSON.parse(body) as { error?: string }).error ?? body; } catch { /* plain text */ }
  const blocked = /^no clear route for (.+)$/.exec(reason);
  if (blocked) {
    return localText(language, 'ui.no_clear_route_found_for_0_remove', blocked[1]);
  }
  const unmatched = /^no matching destination pad for (.+)$/.exec(reason);
  if (unmatched) {
    return localText(language, 'ui.no_matching_destination_pad_for_0_on', unmatched[1]);
  }
  const open = /^route for (.+) does not connect its endpoints$/.exec(reason);
  if (open) {
    return localText(language, 'ui.cannot_connect_0_between_both_endpoints', open[1]);
  }
  if (reason === 'bus route fails board validation') {
    return localText(language, 'ui.cannot_route_bus_because_the_result_violates');
  }
  if (reason === 'no clear bus route') {
    return localText(language, 'ui.no_clear_route_around_obstacles');
  }
  if (reason === 'route the bus away from its pads before changing layer') {
    return localText(language, 'ui.click_open_space_first_to_route_the');
  }
  if (reason === 'no room for the via row') {
    return localText(language, 'ui.no_room_for_the_via_row_route');
  }
  if (reason === 'the via row fails board validation') {
    return localText(language, 'ui.the_via_row_violates_design_rules_route');
  }
  return reason || (localText(language, 'ui.no_clear_route_around_obstacles'));
}

/** Human-readable explanation when server board validation rejects a trace drag. */
export function dragValidationRefusal(result: DragRouteResult, language: Language = 'ja'): string {
  const issue = result.preview.regression_issues?.[0];
  if (!issue) {
    return localText(language, 'ui.cannot_maintain_connections_or_clearance');
  }
  switch (issue.code) {
    case 'DFM_TRACE_SPACING':
    case 'DFM_TRACE_PAD_SPACING':
    case 'DFM_VIA_SPACING':
    case 'DFM_VIA_TO_PAD':
      return localText(language, 'ui.dragClearance', issue.message
        ? issue.code + ': ' + diagnosticMessage({ code: issue.code, message: issue.message }, language)
        : issue.code);
    case 'DFM_SHORT_SEGMENT':
      return localText(language, 'ui.cannot_move_trace_would_create_a_short');
    case 'DFM_ACUTE_CORNER':
      return localText(language, 'ui.cannot_move_trace_would_create_an_acute');
    case 'DFM_NON_45_SEGMENT':
      return localText(language, 'ui.cannot_move_trace_would_create_a_non');
    case 'DFM_BOARD_EDGE':
      return localText(language, 'ui.cannot_maintain_clearance_from_board_outline');
    default:
      return issue.message ? diagnosticMessage({code:issue.code ?? "",message:issue.message},language) : (localText(language, 'ui.cannot_maintain_connections_or_clearance'));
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
      if (local.error) throw new Error(uiTextRef.current('ui.no_clear_route_through_this_position'));
      setRouteDragPreview(local.traces.map(t => ({ ...t, netName: t.net_name })));
      setRouteDragRemovedIds(local.removed_trace_ids ?? []);
      setStatus(uiTextRef.current('ui.dragCandidate'));
    } catch (error) {
      if (!routeDragQueue.current?.isCurrent(generation) || !routeDragRef.current) return;
      setRouteDragPreview([]);
      setRouteDragRemovedIds([]);
      setStatus(uiTextRef.current('ui.routeError', (error as Error).message));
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
    setStatus(uiText('ui.checking_bus_routes_and_connections'));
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
      if (!candidate.preview.candidate_id) throw new Error(uiText('ui.cannot_maintain_connections_or_clearance'));
      if (generation !== busGeneration.current) return;
      const applied = await fetch(`${base}/board/candidates/${encodeURIComponent(candidate.preview.candidate_id)}/apply`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' });
      if (!applied.ok) throw new Error(await applied.text());
      const result = await applied.json();
      if (!result.result?.project?.board) throw new Error(uiText('ui.failed_to_load_updated_board'));
      applyServerBoard(
        result.result.project.board,
        destinationPad
          ? uiText('ui.bus_route_connected')
          : uiText('ui.bus_route_added_click_to_continue_esc'),
      );
      if (generation !== busGeneration.current) return;
      setBusAnchors(destinationPad ? [] : anchors.map(anchor => {
        const member = candidate.members.find(m => m.net_name === anchor.netName);
        if (!member) throw new Error(uiText('ui.failed_to_resolve_route_endpoint'));
        return { ...anchor, x: member.end_x, y: member.end_y, tipTraceId: member.tip_trace_id, viaId: undefined };
      }));
    } catch (error) { setStatus(uiText('ui.failed_to_add_bus_route_0', (locale: import('../../common/messages').Language) => [describeFailure(locale, error)])); }
    finally { busBusy.current = false; }
  }

  /// The layer key with a bus in hand: fan the members out to a row of vias
  /// and carry on with all of them on `nextLayer`.
  async function busLayerChange(nextLayer: PcbLayerId) {
    const anchors = busAnchors;
    if (busBusy.current || anchors.length < 2) return;
    if (anchors.some(a => !a.tipTraceId)) {
      setStatus(uiText('ui.click_open_space_first_to_route_the_2'));
      return;
    }
    if (anchors.some(a => a.viaId)) {
      setStatus(uiText('ui.just_placed_vias_route_the_bus_on'));
      return;
    }
    const generation = busGeneration.current;
    busBusy.current = true;
    setStatus(uiText('ui.placing_bus_via_row'));
    try {
      await flushPendingWrite();
      if (generation !== busGeneration.current) return;
      const { result: candidate, board } = await viaCompute.current.commit<BusViaResult>(projectId, { kind: 'bus_via', options: {
          sources: anchors.map(a => ({ component_id: a.componentId, component_path: a.componentPath ?? null, pin: a.pinNumber, net_name: a.netName, x: a.x, y: a.y, width: netSettings[a.netName]?.traceWidth ?? traceWidth, tip_trace_id: a.tipTraceId ?? null })),
          layer: activeLayer, next_layer: nextLayer,
        } });
      applyServerBoard(board, uiText('ui.moved_bus_to_another_layer_with_vias'));
      if (generation !== busGeneration.current) return;
      const next = anchors.map(anchor => {
        const member = candidate.members.find(m => m.net_name === anchor.netName);
        if (!member) throw new Error(uiText('ui.failed_to_resolve_via_position'));
        return { ...anchor, x: member.end_x, y: member.end_y, tipTraceId: member.tip_trace_id, viaId: member.via_id };
      });
      keepBusOnLayerChange.current = true;
      setBusAnchors(next);
      setActiveLayer(nextLayer);
    } catch (error) { setStatus(uiText('ui.failed_to_switch_bus_layer_0', (locale: import('../../common/messages').Language) => [describeFailure(locale, error)])); }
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
      setStatus(uiText('ui.move_one_trace_at_a_time_at'));
      return;
    }
    routeDragBusy.current = true;
    setStatus(uiText('ui.checking_trace_connections_and_clearance'));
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
      if (local.error) throw new Error(uiText('ui.no_clear_route_through_this_position'));
      const candidate = await compute();
      if (!candidate.preview.candidate_id) throw new Error(dragValidationRefusal(candidate, language));
      const applied = await fetch(`${base}/board/candidates/${encodeURIComponent(candidate.preview.candidate_id)}/apply`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' });
      if (!applied.ok) throw new Error(await applied.text());
      const result = await applied.json();
      if (!result.result?.project?.board) throw new Error(uiText('ui.failed_to_load_updated_board'));
      applyServerBoard(result.result.project.board, uiText('ui.moved_trace_while_keeping_connections'));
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
      setStatus(uiText('ui.failed_to_move_trace_0', (locale: import('../../common/messages').Language) => [describeFailure(locale, error)]));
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
      if (!pickedPad) { setStatus(uiText('ui.hold_shift_and_click_start_pads_to')); return; }
      if (busAnchors.some(a => a.tipTraceId)) { setStatus(uiText('ui.cannot_change_start_pads_while_routing_press')); return; }
      const exists = busAnchors.some(a => a.key === pickedPad.key);
      if (!exists && busAnchors.some(a => a.netName === pickedPad.netName)) { setStatus(uiText('ui.select_only_one_start_pad_per_net')); return; }
      const next = exists ? busAnchors.filter(a => a.key !== pickedPad.key) : [...busAnchors, pickedPad];
      setBusAnchors(next);
      setStatus(uiText('ui.0_bus_start_pad_s_selected_shift', next.length));
      return;
    }
    if (busAnchors.length) {
      if (busAnchors.length < 2) { setStatus(uiText('ui.select_at_least_2_start_pads_for')); return; }
      if (pickedPad && !busAnchors.some(a => a.netName === pickedPad.netName)) { setStatus(uiText('ui.click_a_destination_pad_for_the_selected')); return; }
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
          setStatus(uiText('ui.select_traces_on_the_same_copper_layer'));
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
