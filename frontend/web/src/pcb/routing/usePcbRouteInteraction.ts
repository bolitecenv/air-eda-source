import { describeFailure } from '../../common/messages';
import { LocalRoutePreview, requireLocalPreviewWithVia } from '../compute/localRoutePreview';
import type { ViaClearanceViolation } from '../compute/routePreviewWasm';
import { useEffect, useRef, useState } from 'react';
import { type Language, useLanguage, useText } from '../../common/language';
import type { NetAnchor } from '../usePcbConnectivityGeometry';
import { copperStackup, isCopperLayer, layerLongLabel } from '../types';
import type { PcbLayerId, PcbSegment, PcbVia } from '../types';
import type { RoutingPoint, RoutingSegment } from '../../common/routing';
import type { BoardDto } from '../boardSync';
import { LatestRequestQueue } from '../../common/latestRequestQueue';

type Point = { x: number; y: number };
type RouteAnchorIntent = {
  component_id: string;
  component_path?: string;
  pin: string;
};
type InteractiveRouteAnchor = RouteAnchorIntent & {
  net_name: string;
  x: number;
  y: number;
};
type InteractiveRouteResponse = {
  segments: RoutingSegment[];
  net_name: string;
  layer: PcbLayerId;
  width: number;
  start: Point;
  end: Point;
  end_anchor?: InteractiveRouteAnchor | null;
};
type InteractiveRouteContinuation = { trace_id: string; endpoint: string; via_id?: string };
type InteractiveRouteCommitResponse = Omit<InteractiveRouteResponse, 'segments'> & {
  board: BoardDto;
  trace_ids: string[];
  continuation?: InteractiveRouteContinuation | null;
  completed: boolean;
  /// The leg ended on this net's existing copper (a via or a track, which the
  /// server split there if it was reached part-way along).
  end_connected?: boolean;
};

export type PendingViaPreview = {
  x: number;
  y: number;
  targetLayer: PcbLayerId;
  diameter: number;
  drill: number;
  violation?: ViaClearanceViolation | null;
};

export function formatViaViolation(
  violation: ViaClearanceViolation,
  uiText: (ja: string, en: string) => string,
): string {
  const gapMm = (violation.gap / 10).toFixed(3);
  const reqMm = (violation.required / 10).toFixed(3);
  const target = violation.target ? ` (${violation.target})` : '';
  switch (violation.kind) {
    case 'pad_short':
      return uiText(`ビアがパッドと重なります${target}`, `Via overlaps pad${target}`);
    case 'pad_clearance':
      return uiText(
        `ビアとパッドの間隔が不足しています (${gapMm} mm < ${reqMm} mm)${target}`,
        `Via-to-pad clearance ${gapMm} mm < ${reqMm} mm${target}`,
      );
    case 'same_net_pad_slit':
      return uiText(
        `同ネットパッドとの隙間が狭すぎます (${gapMm} mm < ${reqMm} mm)${target}`,
        `Same-net pad slit ${gapMm} mm < ${reqMm} mm${target}`,
      );
    case 'track_short':
      return uiText(`ビアが配線と重なります${target}`, `Via overlaps trace${target}`);
    case 'track_clearance':
      return uiText(
        `ビアと配線の間隔が不足しています (${gapMm} mm < ${reqMm} mm)${target}`,
        `Via-to-track clearance ${gapMm} mm < ${reqMm} mm${target}`,
      );
    case 'via_short':
      return uiText(`既存のビアと重なります${target}`, `Via overlaps existing via${target}`);
    case 'via_clearance':
      return uiText(
        `ビア同士の間隔が不足しています (${gapMm} mm < ${reqMm} mm)${target}`,
        `Via-to-via clearance ${gapMm} mm < ${reqMm} mm${target}`,
      );
    case 'via_hole_clearance':
      return uiText(
        `ビアドリル同士の間隔が不足しています (${gapMm} mm < ${reqMm} mm)${target}`,
        `Via drill spacing ${gapMm} mm < ${reqMm} mm${target}`,
      );
    case 'hole_copper_clearance':
      return uiText(
        `ビアドリルと配線の間隔が不足しています (${gapMm} mm < ${reqMm} mm)${target}`,
        `Via drill-to-copper clearance ${gapMm} mm < ${reqMm} mm${target}`,
      );
    case 'outside_outline':
      return uiText('ビアが基板外形外です', 'Via is outside board outline');
    case 'edge_clearance':
      return uiText(
        `ビアと基板端の間隔が不足しています (${gapMm} mm < ${reqMm} mm)`,
        `Via-to-edge clearance ${gapMm} mm < ${reqMm} mm`,
      );
  }
}

/** Advance the target layer for an armed pending via, wrapping past the current
 * layer to cancel pending-via placement (`null`). */
export function nextPendingViaLayer(
  currentLayer: PcbLayerId,
  pendingViaLayer: PcbLayerId | null,
  layerCount: number,
): PcbLayerId | null {
  const stackup = copperStackup(layerCount);
  if (stackup.length < 2) return null;
  if (pendingViaLayer === null) {
    const index = stackup.indexOf(currentLayer);
    const next = stackup[(index + 1) % stackup.length];
    return next && next !== currentLayer ? next : null;
  }
  const pendingIndex = stackup.indexOf(pendingViaLayer);
  if (pendingIndex < 0) return null;
  const next = stackup[(pendingIndex + 1) % stackup.length];
  return !next || next === currentLayer ? null : next;
}

/** Where a pending via attaches right now: the end of the live route
 * candidate, falling back to the route start when the cursor is still there. */
export function resolvePendingViaEndpoint(
  previewSegments: readonly RoutingSegment[],
  pendingStart: Point | null,
): Point | null {
  const last = previewSegments[previewSegments.length - 1];
  if (last) return { x: last.x2, y: last.y2 };
  return pendingStart;
}

/** A committed leg ends the route when it finished the net or joined this
 * net's existing copper, as KiCad stops once a track reaches same-net copper.
 * A leg that reached a pad of an unfinished net carries on from that pad. */
export function routeLegFinishes(result: { completed: boolean; end_connected?: boolean }): boolean {
  return result.completed || result.end_connected === true;
}

/** The server's reason for refusing a request, for the status line. */
async function refusalReason(response: Response): Promise<string> {
  const text = await response.text().catch(() => '');
  try {
    const parsed = JSON.parse(text) as { error?: string; message?: string };
    return parsed.error ?? parsed.message ?? (text || `HTTP ${response.status}`);
  } catch {
    return text || `HTTP ${response.status}`;
  }
}

/** Names one hand-routed track to the server, which keeps all of its writes
 * (legs, a via, taking the via back) as a single undo step. */
function newRouteSession(): string {
  const random = typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
    ? crypto.randomUUID()
    : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 12)}`;
  return `r-${random}`;
}

function routeWriteHeaders(session: string | null): Record<string, string> {
  return session
    ? { 'Content-Type': 'application/json', 'x-air-eda-route-session': session }
    : { 'Content-Type': 'application/json' };
}

function routeAnchorIntent(anchor: NetAnchor | InteractiveRouteAnchor): RouteAnchorIntent {
  if ('componentId' in anchor) {
    return {
      component_id: anchor.componentId,
      component_path: anchor.componentPath,
      pin: anchor.pinNumber,
    };
  }
  return {
    component_id: anchor.component_id,
    component_path: anchor.component_path,
    pin: anchor.pin,
  };
}

export function routeAnchorKey(anchor: NetAnchor | InteractiveRouteAnchor): string {
  const { componentPath, componentId, pin } = 'componentId' in anchor
    ? { componentPath: anchor.componentPath, componentId: anchor.componentId, pin: anchor.pinNumber }
    : { componentPath: anchor.component_path, componentId: anchor.component_id, pin: anchor.pin };
  const x = Math.round(anchor.x * 1000);
  const y = Math.round(anchor.y * 1000);
  return `${componentPath ?? componentId}:${pin.trim()}@${x},${y}`;
}

/** Whether `point` lies on or immediately adjacent to `anchor`'s physical pad. */
export function isPointOnAnchorPad(point: Point, anchor: NetAnchor, margin = 1.5): boolean {
  const dx = point.x - anchor.x;
  const dy = point.y - anchor.y;
  if (!(anchor.padW > 0 && anchor.padH > 0)) {
    return Math.hypot(dx, dy) <= margin;
  }
  const rad = -((anchor.angle ?? 0) * Math.PI) / 180;
  const c = Math.cos(rad);
  const s = Math.sin(rad);
  const lx = dx * c - dy * s;
  const ly = dx * s + dy * c;
  const ox = Math.max(0, Math.abs(lx) - anchor.padW / 2);
  const oy = Math.max(0, Math.abs(ly) - anchor.padH / 2);
  return Math.hypot(ox, oy) <= margin;
}

/** Where a click with no route in progress begins one: a pad, a saved via, or
 * a saved copper trace endpoint (a vertex between segments or an open end). */
export type RouteStartTarget =
  | { kind: 'pad'; anchor: NetAnchor }
  | { kind: 'via'; via: PcbVia & { netName: string } }
  | { kind: 'trace_end'; trace: PcbSegment & { netName: string }; endpoint: 'start' | 'end' };

const DEFAULT_VIA_DIAMETER = 6;

/** Pick the route start under a click. The closest copper wins; at equal
 * distance a pad beats a via, and a via beats a trace end, so a fanout trace
 * that ends on a pad or a via still starts from that pad or via. Among trace
 * ends at one vertex, one on the active layer is preferred. `slack` is the
 * pointer tolerance in board units beyond the copper itself. */
export function pickRouteStart({
  point,
  anchor,
  vias,
  traces,
  activeLayer,
  slack,
}: {
  point: Point;
  anchor: NetAnchor | null;
  vias: PcbVia[];
  traces: PcbSegment[];
  activeLayer: PcbLayerId;
  slack: number;
}): RouteStartTarget | null {
  const EPS = 1e-6;
  let best: { target: RouteStartTarget; distance: number; rank: number } | null = null;
  const offer = (target: RouteStartTarget, distance: number, rank: number) => {
    if (
      !best
      || distance < best.distance - EPS
      || (Math.abs(distance - best.distance) <= EPS && rank < best.rank)
    ) {
      best = { target, distance, rank };
    }
  };
  if (anchor) offer({ kind: 'pad', anchor }, Math.hypot(anchor.x - point.x, anchor.y - point.y), 0);
  for (const via of vias) {
    if (!via.netName) continue;
    const distance = Math.hypot(via.x - point.x, via.y - point.y);
    if (distance > (via.diameter ?? DEFAULT_VIA_DIAMETER) / 2 + slack) continue;
    offer({ kind: 'via', via: via as PcbVia & { netName: string } }, distance, 1);
  }
  for (const trace of traces) {
    if (!trace.netName || !isCopperLayer(trace.layer)) continue;
    for (const endpoint of ['start', 'end'] as const) {
      const x = endpoint === 'start' ? trace.x1 : trace.x2;
      const y = endpoint === 'start' ? trace.y1 : trace.y2;
      const distance = Math.hypot(x - point.x, y - point.y);
      if (distance > trace.width / 2 + slack) continue;
      offer(
        { kind: 'trace_end', trace: trace as PcbSegment & { netName: string }, endpoint },
        distance,
        trace.layer === activeLayer ? 2 : 3,
      );
    }
  }
  return (best as { target: RouteStartTarget } | null)?.target ?? null;
}

/** Route state for the first click of a new route. */
export type RouteStartPlan = {
  start: Point;
  layer: PcbLayerId;
  netName: string;
  anchorKey: string | null;
  sourceAnchor: RouteAnchorIntent | null;
  continuation: InteractiveRouteContinuation | null;
  startViaId: string | null;
  startIsAnchor: boolean;
  status: string;
};

export function routeStartPlan(
  target: RouteStartTarget,
  activeLayer: PcbLayerId,
  language: Language = 'ja',
): RouteStartPlan {
  const en = language === 'en';
  if (target.kind === 'via') {
    // A through via has copper on every layer: the route leaves it on the
    // active layer, and the server re-resolves its net and centre by ID.
    const { via } = target;
    return {
      start: { x: via.x, y: via.y },
      layer: activeLayer,
      netName: via.netName,
      anchorKey: null,
      sourceAnchor: null,
      continuation: null,
      startViaId: via.id,
      startIsAnchor: false,
      status: en ? `Routing ${via.netName} from via` : `${via.netName} をビアから配線中`,
    };
  }
  if (target.kind === 'trace_end') {
    // A trace end exists only on its own layer. The server continuation
    // token locks the leg to that layer until a via is placed, so the route
    // starts there, as a pad on the far side does.
    const { trace, endpoint } = target;
    const layer = trace.layer;
    return {
      start: endpoint === 'start' ? { x: trace.x1, y: trace.y1 } : { x: trace.x2, y: trace.y2 },
      layer,
      netName: trace.netName,
      anchorKey: null,
      sourceAnchor: null,
      continuation: { trace_id: trace.id, endpoint },
      startViaId: null,
      startIsAnchor: false,
      status: en
        ? (layer === activeLayer
          ? `Routing ${trace.netName} from trace end`
          : `Routing ${trace.netName} on ${layerLongLabel(layer)} (trace is on that layer)`)
        : (layer === activeLayer
          ? `${trace.netName} を配線の端から配線中`
          : `${trace.netName} を ${layerLongLabel(layer)} で配線中（配線がその層にあります）`),
    };
  }
  const { anchor } = target;
  // An SMD pad has copper on its own outer layer only. Starting from one
  // while another layer is active used to leave every preview refused
  // ("cannot be routed on F.Cu") — the common case for a part mounted on
  // the back. Like KiCad, the route starts on the pad's own layer.
  const padLayer: PcbLayerId | null = anchor.plated || !anchor.side
    ? null
    : anchor.side === 'back' ? 'back_copper' : 'front_copper';
  const layer = padLayer && padLayer !== activeLayer ? padLayer : activeLayer;
  return {
    start: { x: anchor.x, y: anchor.y },
    layer,
    netName: anchor.netName,
    anchorKey: routeAnchorKey(anchor),
    sourceAnchor: routeAnchorIntent(anchor),
    continuation: null,
    startViaId: null,
    startIsAnchor: true,
    status: en
      ? (layer === activeLayer
        ? `Routing ${anchor.netName}`
        : `Routing ${anchor.netName} on ${layerLongLabel(layer)} (pad is on that side)`)
      : (layer === activeLayer
        ? `${anchor.netName} を配線中`
        : `${anchor.netName} を ${layerLongLabel(layer)} で配線中（パッドがその面にあります）`),
  };
}

/** A via undo returns the persisted source layer; never derive it by cycling
 * the current stackup because that is wrong for an inner-layer route. */
export function restoredRouteLayer(restoredLayer: string | undefined): PcbLayerId | null {
  const layer = restoredLayer as PcbLayerId;
  return restoredLayer && isCopperLayer(layer) ? layer : null;
}

/** Restrict the UI shortcut to the inscribed circle of a real plated pad. */
export function startsOnPlatedPad(point:Point, netName:string|null, anchor:NetAnchor|null):boolean {
  return !!anchor && anchor.plated===true && anchor.netName===netName
    && Math.hypot(point.x-anchor.x,point.y-anchor.y)<=Math.min(anchor.padW,anchor.padH)/2+1e-6;
}

/** Multi-click copper routing gesture, including KiCad-style via layer changes. */
export function usePcbRouteInteraction({
  curve,
  projectId,
  previewCursor: liveCursor,
  routingRevision,
  activeLayer,
  setActiveLayer,
  autoViaEnabled,
  layerCount,
  nearestAnchor,
  vias = [],
  traces = [],
  viaSize,
  applyServerBoard,
  setStatus,
}: {
  projectId: string;
  curve?: { kind: 'bezier'; handles: import('./BezierHandles').Handles } | { kind: 'arc'; sweep_deg: number } | { kind: 'rounded'; radius_mm: number };
  /** Snapped pointer position supplied by the UI. */
  previewCursor: RoutingPoint | null;
  /** Changes on board, footprint or design-rule updates. */
  routingRevision: object;
  activeLayer: PcbLayerId;
  setActiveLayer: (layer: PcbLayerId) => void;
  autoViaEnabled: boolean;
  layerCount: number;
  nearestAnchor: (x: number, y: number, radius?: number) => NetAnchor | null;
  /** Saved vias and copper traces a new route may also start from. */
  vias?: PcbVia[];
  traces?: PcbSegment[];
  viaSize?: (netName: string | null) => { diameter: number; drill: number };
  applyServerBoard: (board: BoardDto, status: string, recordHistory?: boolean) => void;
  setStatus: (status: string) => void;
}) {
  const language = useLanguage();
  const uiText = useText();
  const uiTextRef = useRef(uiText);
  uiTextRef.current = uiText;
  const [bezierEnd, setBezierEnd] = useState<Point | null>(null);
  const previewCursor = bezierEnd ?? liveCursor;
  useEffect(() => {
    if (curve?.kind !== 'bezier') setBezierEnd(null);
  }, [curve?.kind]);
  const [pendingStart, setPendingStart] = useState<Point | null>(null);
  const [pendingRouteLayer, setPendingRouteLayer] = useState<PcbLayerId | null>(null);
  const [pendingRouteNetName, setPendingRouteNetName] = useState<string | null>(null);
  const [pendingRouteAnchorKey, setPendingRouteAnchorKey] = useState<string | null>(null);
  const [pendingRouteSourceAnchor, setPendingRouteSourceAnchor] = useState<RouteAnchorIntent | null>(null);
  const [pendingContinuation, setPendingContinuation] = useState<InteractiveRouteContinuation | null>(null);
  const [pendingStartIsAnchor, setPendingStartIsAnchor] = useState(false);
  /// A saved via the route began at; cleared once the first leg commits.
  const [pendingStartViaId, setPendingStartViaId] = useState<string | null>(null);
  // A newly placed pad via is reversible until the first outgoing leg.
  // Saved vias used as route starts must never be removed by the layer key.
  const [newPadVia, setNewPadVia] = useState<{ id: string; layer: PcbLayerId; anchor: RouteAnchorIntent | null } | null>(null);
  /// When set during routing, a live via preview tracks the candidate end until
  /// left-click commits both the candidate leg and the via at that endpoint.
  const [pendingViaTargetLayer, setPendingViaTargetLayer] = useState<PcbLayerId | null>(null);
  const [pendingViaViolation, setPendingViaViolation] = useState<ViaClearanceViolation | null>(null);
  const layerBusyRef = useRef(false);
  const queuedLayerToggleRef = useRef(false);
  const [layerOperation, setLayerOperation] = useState(0);
  const [previewSegments, setPreviewSegments] = useState<RoutingSegment[]>([]);
  /// The newest answer for this leg found no clear route to the cursor. On a
  /// dense board that is most of the sheet, and an empty preview alone read as
  /// the editor not keeping up.
  const [previewBlocked, setPreviewBlocked] = useState(false);
  /// Identifies the route leg a preview belongs to. A reply for an earlier leg
  /// (another start, layer or continuation) is dropped; a reply for an earlier
  /// cursor position on this leg is painted, and the newest position follows.
  const previewContextRef = useRef<string | null>(null);
  /// A leg is being committed. A click in that window still sees the old leg
  /// start, and committing from it laid a second path beside the first (a
  /// double-click left a closed loop of copper).
  const commitBusyRef = useRef(false);
  /// The second click of a double-click arrived while its first click was
  /// still committing: end the route once that leg lands.
  const finishAfterCommitRef = useRef(false);
  /// Legs committed since this route began, for the message when it is aborted.
  const committedLegsRef = useRef(0);
  /// The track being routed, from its first click until it ends.
  const routeSessionRef = useRef<string | null>(null);
  const localPreviewRef = useRef<LocalRoutePreview | null>(null);
  const routingRevisionRef = useRef({ value: routingRevision, serial: 0 });
  if (routingRevisionRef.current.value !== routingRevision) {
    routingRevisionRef.current = { value: routingRevision, serial: routingRevisionRef.current.serial + 1 };
  }
  const previewQueueRef = useRef<LatestRequestQueue<{
    contextKey: string;
    url: string;
    body: string;
    checkVia?: boolean;
    viaFallback?: { x: number; y: number };
  }> | null>(null);
  if (previewQueueRef.current === null) {
    previewQueueRef.current = new LatestRequestQueue(async (request, generation) => {
      const stillWanted = () =>
        previewQueueRef.current?.isCurrent(generation) && previewContextRef.current === request.contextKey;
      try {
        localPreviewRef.current ??= new LocalRoutePreview();
        const local = await localPreviewRef.current.preview(request);
        const violation = request.checkVia ? (localPreviewRef.current.lastViaViolation ?? null) : null;
        if (!stillWanted()) return;
        if (local === null) return;
        setPendingViaViolation(violation);
        setPreviewSegments(local);
        setPreviewBlocked(local.length === 0);
      } catch (error) {
        if (stillWanted()) {
          setPendingViaViolation(null);
          setPreviewSegments([]);
          setPreviewBlocked(true);
          setStatus(uiTextRef.current(
            `経路プレビューを取得できませんでした: ${(error as Error).message}`,
            `Failed to load route preview: ${(error as Error).message}`,
          ));
        }
      }
    });
  }
  useEffect(() => () => {
    previewQueueRef.current?.invalidate();
    localPreviewRef.current?.dispose();
    localPreviewRef.current = null;
  }, []);
  // A second V can undo a just-created via only before routing continues from it.

  /// A via placed by the layer key that no leg has left yet. Dropping the
  /// route would otherwise leave it on the board, connected to nothing new.
  const removeUnusedVia = async (continuation: InteractiveRouteContinuation, session: string | null) => {
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/board/interactive-route/via/undo`, {
        method: 'POST', headers: routeWriteHeaders(session), body: JSON.stringify(continuation),
      });
      if (!response.ok) throw new Error(await refusalReason(response));
      const result = await response.json() as { board: BoardDto; restored_layer?: PcbLayerId };
      applyServerBoard(
        result.board,
        uiText('配線を中止しました。使わなかったビアは取り消しました', 'Routing cancelled. Removed unused via'),
        false,
      );
      // Back on the layer the route was on before that via, as the layer key's undo does.
      const restoredLayer = restoredRouteLayer(result.restored_layer);
      if (restoredLayer) setActiveLayer(restoredLayer);
    } catch (error) {
      setStatus(uiText(
        `配線を中止しました（ビアは残っています: ${(error as Error).message}）`,
        `Routing cancelled (via remains: ${(error as Error).message})`,
      ));
    }
  };

  const cancelRoute = (options?: { dropUnusedVia?: boolean }) => {
    const unusedVia = options?.dropUnusedVia && !commitBusyRef.current && pendingContinuation?.via_id
      ? pendingContinuation
      : null;
    const session = routeSessionRef.current;
    routeSessionRef.current = null;
    committedLegsRef.current = 0;
    finishAfterCommitRef.current = false;
    if (unusedVia) void removeUnusedVia(unusedVia, session);
    previewContextRef.current = null;
    localPreviewRef.current?.invalidate();
    previewQueueRef.current?.invalidate();
    setPreviewSegments([]);
    setPreviewBlocked(false);
    setPendingStart(null);
    setBezierEnd(null);
    setPendingRouteLayer(null);
    setPendingRouteNetName(null);
    setPendingRouteAnchorKey(null);
    setPendingRouteSourceAnchor(null);
    setPendingContinuation(null);
    setPendingStartIsAnchor(false);
    setPendingStartViaId(null);
    setNewPadVia(null);
    setPendingViaTargetLayer(null);
    setPendingViaViolation(null);
  };

  /// Esc or a tool change: drop the route in progress. Committed legs stay,
  /// as in KiCad; a via nothing was routed from is taken back.
  const abortRoute = () => {
    if (!pendingStart) {
      cancelRoute();
      return;
    }
    const legs = committedLegsRef.current;
    cancelRoute({ dropUnusedVia: true });
    setStatus(legs > 0
      ? uiText(
        '配線を中止しました。確定済みの配線・ビアは残っています（Cmd/Ctrl+Z で取り消せます）',
        'Routing cancelled. Committed traces and vias remain (Cmd/Ctrl+Z to undo)',
      )
      : uiText('配線を中止しました', 'Routing cancelled'));
  };

  // Layer buttons may be used instead of V. A plated source pad already
  // reaches the selected layer, so its live preview must follow that layer.
  useEffect(() => {
    if (!pendingStart || pendingContinuation?.via_id || !isCopperLayer(activeLayer)) return;
    if (startsOnPlatedPad(pendingStart,pendingRouteNetName,nearestAnchor(pendingStart.x,pendingStart.y))) {
      setPendingRouteLayer(activeLayer);
    }
  }, [activeLayer,pendingStart,pendingRouteNetName,pendingContinuation,nearestAnchor]);

  // A cursor move runs shared Rust routing and endpoint snapping in a Worker.
  // Browser failures stop the preview; server validation remains at commit.
  // Coalesce to the latest pointer while either calculation is in flight.
  useEffect(() => {
    if (!pendingStart || !previewCursor || !isCopperLayer(activeLayer)) {
      previewContextRef.current = null;
      localPreviewRef.current?.invalidate();
      previewQueueRef.current?.invalidate();
      setPreviewSegments([]);
      setPreviewBlocked(false);
      setPendingViaViolation(null);
      return;
    }
    const layer = pendingRouteLayer ?? activeLayer;
    const leg = {
      curve,
      x1: pendingStart.x, y1: pendingStart.y,
      requested_layer: layer,
      source_anchor: pendingRouteSourceAnchor,
      start_is_anchor: pendingStartIsAnchor,
      continuation: pendingContinuation,
      start_via_id: pendingStartViaId,
    };
    const contextKey = `${projectId}|${routingRevisionRef.current.serial}|${JSON.stringify(leg)}`;
    if (previewContextRef.current !== contextKey) {
      // A new leg or changed board: discard its prepared geometry too.
      localPreviewRef.current?.invalidate();
      previewQueueRef.current?.invalidate();
      previewContextRef.current = contextKey;
      setPreviewSegments([]);
      setPreviewBlocked(false);
      setPendingViaViolation(null);
    }
    if (pendingViaTargetLayer === null) {
      setPendingViaViolation(null);
    }
    // Coordinates are pointer intent. Shared Rust resolves pads/vias/tracks
    // and routes around foreign copper. Commit resolves this intent again
    // against the server's current board.
    previewQueueRef.current?.submit({
      contextKey,
      url: `/api/v1/projects/${projectId}/board/interactive-route`,
      body: JSON.stringify({ ...leg, x2: previewCursor.x, y2: previewCursor.y }),
      checkVia: pendingViaTargetLayer !== null,
      viaFallback: pendingStart,
    });
  }, [
    curve, activeLayer, pendingContinuation, pendingRouteLayer, pendingRouteSourceAnchor, pendingStart,
    pendingStartIsAnchor, pendingStartViaId, pendingViaTargetLayer, previewCursor, projectId, routingRevision,
  ]);

  const commitVia = async (
    nextLayer: PcbLayerId,
    continuation = pendingContinuation,
  ): Promise<InteractiveRouteContinuation | null> => {
    if (!continuation) return null;
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/board/interactive-route/via`, {
        method: 'POST', headers: routeWriteHeaders(routeSessionRef.current),
        body: JSON.stringify({ continuation, requested_layer: nextLayer }),
      });
      if (!response.ok) throw new Error(await refusalReason(response));
      const result = await response.json() as { board: BoardDto; continuation: InteractiveRouteContinuation };
      applyServerBoard(
        result.board,
        uiText(
          `ビアを配置し ${layerLongLabel(nextLayer)} に切り替えました（同じキーをもう一度押すと取り消し）`,
          `Via placed and switched to ${layerLongLabel(nextLayer)} (press key again to undo)`,
        ),
        false,
      );
      setPendingContinuation(result.continuation);
      setPendingRouteLayer(nextLayer);
      setPendingStartIsAnchor(false);
      return result.continuation;
    } catch (error) {
      setStatus(uiText(`ビアを配置できませんでした: ${describeFailure('ja', error)}`, `Failed to place via: ${describeFailure('en', error)}`));
      return null;
    }
  };

  const placeViaOnStartPad = async (nextLayer: PcbLayerId) => {
    if (!pendingStart) return;
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/board/via`, {
        method: 'POST', headers: routeWriteHeaders(routeSessionRef.current),
        body: JSON.stringify({ x: pendingStart.x, y: pendingStart.y }),
      });
      if (!response.ok) throw new Error(await refusalReason(response));
      const result = await response.json() as { board: BoardDto; via_id: string };
      applyServerBoard(
        result.board,
        uiText(
          `パッド上にビアを配置し ${layerLongLabel(nextLayer)} に切り替えました（もう一度 V で取り消し）`,
          `Via placed on pad and switched to ${layerLongLabel(nextLayer)} (press V again to undo)`,
        ),
        false,
      );
      committedLegsRef.current += 1;
      setNewPadVia({ id: result.via_id, layer: pendingRouteLayer ?? activeLayer, anchor: pendingRouteSourceAnchor });
      setPendingStartViaId(result.via_id);
      setPendingStartIsAnchor(false);
      setPendingRouteSourceAnchor(null);
      setPendingRouteLayer(nextLayer);
      setActiveLayer(nextLayer);
      setPendingViaTargetLayer(null);
    } catch (error) {
      setStatus(uiText(`ビアを配置できませんでした: ${describeFailure('ja', error)}`, `Failed to place via: ${describeFailure('en', error)}`));
    }
  };

  const undoVia = async (): Promise<PcbLayerId | null> => {
    if (!pendingContinuation?.via_id) return null;
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/board/interactive-route/via/undo`, {
        method: 'POST', headers: routeWriteHeaders(routeSessionRef.current), body: JSON.stringify(pendingContinuation),
      });
      if (!response.ok) throw new Error(await refusalReason(response));
      const result = await response.json() as {
        board: BoardDto;
        continuation: InteractiveRouteContinuation;
        restored_layer?: PcbLayerId;
      };
      const restoredLayer = restoredRouteLayer(result.restored_layer);
      if (!restoredLayer) throw new Error('invalid restored layer');
      applyServerBoard(result.board, uiText('ビアを取り消しました', 'Via undone'), false);
      setPendingContinuation(result.continuation);
      return restoredLayer;
    } catch (error) {
      setStatus(uiText(`ビアを取り消せませんでした: ${describeFailure('ja', error)}`, `Failed to undo via: ${describeFailure('en', error)}`));
      return null;
    }
  };

  /// `hit` is the raw pointer position and its pixel tolerance, for picking a
  /// via or trace end; grid snapping would move the click off thin copper.
  /// `clickCount` is the press's click count: a double-click ends the route
  /// where its first click put the leg.
  const routeAt = async (point: Point, hit?: { point: Point; slack: number }, clickCount = 1, confirmCurve = false) => {
    if (layerBusyRef.current) return;
    if (!isCopperLayer(activeLayer)) {
      setStatus(uiText(
        `配線は銅層で行います（現在の層: ${layerLongLabel(activeLayer)}）`,
        `Routing requires a copper layer (current: ${layerLongLabel(activeLayer)})`,
      ));
      return;
    }
    if (commitBusyRef.current) {
      if (clickCount >= 2) finishAfterCommitRef.current = true;
      return;
    }
    if (!pendingStart) {
      const target = pickRouteStart({
        point: hit?.point ?? point,
        anchor: nearestAnchor(point.x, point.y),
        vias,
        traces,
        activeLayer,
        slack: hit?.slack ?? 1,
      });
      if (!target) {
        setStatus(uiText(
          'パッド・ビア・配線の端をクリックして配線を開始してください',
          'Click a pad, via, or trace end to start routing',
        ));
        return;
      }
      const plan = routeStartPlan(target, activeLayer, language);
      routeSessionRef.current = newRouteSession();
      if (plan.layer !== activeLayer) setActiveLayer(plan.layer);
      setPendingStart(plan.start);
      setPendingRouteLayer(plan.layer);
      setPendingRouteNetName(plan.netName);
      setPendingRouteAnchorKey(plan.anchorKey);
      setPendingRouteSourceAnchor(plan.sourceAnchor);
      setPendingContinuation(plan.continuation);
      setPendingStartIsAnchor(plan.startIsAnchor);
      setPendingStartViaId(plan.startViaId);
      setPreviewSegments([]);
      setStatus(plan.status);
      return;
    }

    if (bezierEnd && !confirmCurve) return;
    const clickedAnchor = nearestAnchor(point.x, point.y);
    if (
      pendingRouteAnchorKey
      && clickedAnchor
      && routeAnchorKey(clickedAnchor) === pendingRouteAnchorKey
      && isPointOnAnchorPad(point, clickedAnchor)
    ) {
      if (pendingViaTargetLayer !== null) {
        if (pendingContinuation) {
          const targetLayer = pendingViaTargetLayer;
          const placed = await commitVia(targetLayer);
          setPendingViaTargetLayer(null);
          if (placed) setActiveLayer(targetLayer);
          return;
        }
        if (startsOnPlatedPad(pendingStart, pendingRouteNetName, clickedAnchor)) {
          setPendingRouteLayer(pendingViaTargetLayer);
          setActiveLayer(pendingViaTargetLayer);
          setPendingViaTargetLayer(null);
          setStatus(uiText(
            `スルーホールパッドから ${layerLongLabel(pendingViaTargetLayer)} で配線します`,
            `Routing from through-hole pad on ${layerLongLabel(pendingViaTargetLayer)}`,
          ));
          return;
        }
        if (pendingStartIsAnchor && !pendingStartViaId) {
          await placeViaOnStartPad(pendingViaTargetLayer);
          return;
        }
      }
      cancelRoute();
      setStatus(uiText('配線を終了しました', 'Routing finished'));
      return;
    }
    if (clickCount >= 2) {
      cancelRoute();
      setStatus(uiText('ダブルクリックで配線を終了しました', 'Routing finished on double-click'));
      return;
    }

    if (curve?.kind === 'bezier' && !confirmCurve && Math.hypot(point.x - pendingStart.x, point.y - pendingStart.y) > 1e-6) {
      setBezierEnd(point);
      setStatus(uiText('水色のハンドルで調整し、Enter・Space・空白のダブルクリックで確定', 'Adjust the handles, then press Enter or Space or double-click empty space'));
      return;
    }
    const requestedLayer = pendingRouteLayer ?? activeLayer;
    // WASM candidates are advisory. Send only intent: the backend recomputes
    // from stored geometry and enforces design rules before applying copper.
    commitBusyRef.current = true;
    try {
      const intent = {
        curve,
        x1: pendingStart.x, y1: pendingStart.y, x2: point.x, y2: point.y,
        requested_layer: requestedLayer, source_anchor: pendingRouteSourceAnchor,
        start_is_anchor: pendingStartIsAnchor, continuation: pendingContinuation,
        start_via_id: pendingStartViaId,
      };
      const { result: segments, viaViolation } = await requireLocalPreviewWithVia<RoutingSegment[]>({
        contextKey: 'commit',
        url: `/api/v1/projects/${projectId}/board/interactive-route`,
        body: JSON.stringify(intent),
        checkVia: pendingViaTargetLayer !== null,
        viaFallback: pendingStart,
      });
      if (pendingViaTargetLayer !== null) {
        if (viaViolation !== null) {
          setPendingViaViolation(viaViolation);
          throw new Error(formatViaViolation(viaViolation, uiText));
        }
        if (segments.length === 0) {
          if (pendingContinuation) {
            const targetLayer = pendingViaTargetLayer;
            const placed = await commitVia(targetLayer);
            setPendingViaTargetLayer(null);
            if (placed) setActiveLayer(targetLayer);
            return;
          }
          const startAnchor = nearestAnchor(pendingStart.x, pendingStart.y);
          if (startsOnPlatedPad(pendingStart, pendingRouteNetName, startAnchor)) {
            setPendingRouteLayer(pendingViaTargetLayer);
            setActiveLayer(pendingViaTargetLayer);
            setPendingViaTargetLayer(null);
            setStatus(uiText(
              `スルーホールパッドから ${layerLongLabel(pendingViaTargetLayer)} で配線します`,
              `Routing from through-hole pad on ${layerLongLabel(pendingViaTargetLayer)}`,
            ));
            return;
          }
          if (pendingStartIsAnchor && !pendingStartViaId) {
            await placeViaOnStartPad(pendingViaTargetLayer);
            return;
          }
          throw new Error(uiText('この位置にビアを配置できません', 'Cannot place via at this position'));
        }
      }
      if (!segments.length) throw new Error(uiText('この位置を通る経路がありません', 'No clear route through this position'));
      const commitIntent = pendingViaTargetLayer !== null
        ? { ...intent, x2: segments[segments.length - 1].x2, y2: segments[segments.length - 1].y2 }
        : intent;
      const response = await fetch(`/api/v1/projects/${projectId}/board/interactive-route/commit`, {
        method: 'POST', headers: routeWriteHeaders(routeSessionRef.current), body: JSON.stringify(commitIntent),
      });
      if (!response.ok) throw new Error(await refusalReason(response));
      const result = await response.json() as InteractiveRouteCommitResponse;
      setBezierEnd(null);
      const legsSoFar = committedLegsRef.current + 1;
      const finishRequested = finishAfterCommitRef.current;
      setPendingStartViaId(null);
      setNewPadVia(null);
      const sourceLayer = result.layer;
      const routeNetName = result.net_name;
      const endPoint = result.end;
      const endAnchor = result.end_anchor ?? null;
      applyServerBoard(result.board, `Routed ${routeNetName}`, false);
      if (routeLegFinishes(result)) {
        cancelRoute();
        setStatus(result.completed
          ? uiText(`${routeNetName} の配線が完了しました`, `Completed routing ${routeNetName}`)
          : uiText(
            `配線を終了しました: ${routeNetName} の既存の銅に接続`,
            `Finished route: connected to existing ${routeNetName} copper`,
          ));
        return;
      }
      if (finishRequested) {
        cancelRoute();
        setStatus(uiText('ダブルクリックで配線を終了しました', 'Routing finished on double-click'));
        return;
      }
      committedLegsRef.current = legsSoFar;
      const nextAnchorKey = endAnchor ? routeAnchorKey(endAnchor) : pendingRouteAnchorKey;
      const nextSourceAnchor = endAnchor ? routeAnchorIntent(endAnchor) : pendingRouteSourceAnchor;
      const nextStartIsAnchor = !!endAnchor;
      const viaTargetLayer = pendingViaTargetLayer && pendingViaTargetLayer !== sourceLayer
        ? pendingViaTargetLayer
        : (autoViaEnabled && sourceLayer !== activeLayer ? activeLayer : null);
      if (viaTargetLayer) {
        const viaContinuation = await commitVia(viaTargetLayer, result.continuation ?? null);
        setPendingViaTargetLayer(null);
        if (!viaContinuation) {
          setPendingStart(endPoint);
          setPendingRouteLayer(sourceLayer);
          setPendingRouteNetName(routeNetName);
          setPendingRouteAnchorKey(nextAnchorKey);
          setPendingRouteSourceAnchor(nextSourceAnchor);
          setPendingContinuation(result.continuation ?? null);
          setPendingStartIsAnchor(nextStartIsAnchor);
          return;
        }
        setActiveLayer(viaTargetLayer);
        setPendingStart(endPoint);
        setPendingRouteLayer(viaTargetLayer);
        setPendingRouteNetName(routeNetName);
        setPendingRouteAnchorKey(nextAnchorKey);
        setPendingRouteSourceAnchor(nextSourceAnchor);
        setPendingContinuation(viaContinuation);
        setPendingStartIsAnchor(false);
        setStatus(uiText(
          `ビアを配置し ${layerLongLabel(viaTargetLayer)} に切り替えました。クリックで配線を続けます`,
          `Via placed and switched to ${layerLongLabel(viaTargetLayer)}. Click to continue routing`,
        ));
        return;
      }
      setPendingStart(endPoint);
      setPendingRouteLayer(activeLayer);
      setPendingRouteNetName(routeNetName);
      setPendingRouteAnchorKey(nextAnchorKey);
      setPendingRouteSourceAnchor(nextSourceAnchor);
      setPendingContinuation(result.continuation ?? null);
      setPendingStartIsAnchor(nextStartIsAnchor);
      setStatus(endAnchor
        ? uiText(
          `${routeNetName} を配線中（同じピンの再クリック・ダブルクリック・Esc で終了）`,
          `Routing ${routeNetName} (click same pin again, double-click, or Esc to finish)`,
        )
        : uiText(
          `${routeNetName} を配線中（ダブルクリックまたは Esc で終了）`,
          `Routing ${routeNetName} (double-click or Esc to finish)`,
        ));
      return;
    } catch (error) {
      setStatus(uiText(`配線を確定できませんでした: ${describeFailure('ja', error)}`, `Failed to commit route: ${describeFailure('en', error)}`));
      return;
    } finally {
      commitBusyRef.current = false;
      finishAfterCommitRef.current = false;
    }
  };

  const toggleRouteLayer = async (routeToolActive: boolean) => {
    if (bezierEnd) return;
    if (layerBusyRef.current) {
      queuedLayerToggleRef.current = !queuedLayerToggleRef.current;
      return;
    }
    if (commitBusyRef.current) return;
    layerBusyRef.current = true;
    try {
      const stackup = copperStackup(layerCount);
      const index = stackup.indexOf(activeLayer);
      const nextLayer = stackup[(index + 1) % stackup.length] ?? 'front_copper';
      if (routeToolActive && pendingStart) {
        const currentLayer = pendingRouteLayer ?? activeLayer;
        if (pendingViaTargetLayer !== null) {
          const next = nextPendingViaLayer(currentLayer, pendingViaTargetLayer, layerCount);
          setPendingViaTargetLayer(next);
          setStatus(next
            ? uiText(
              `ビア配置モード（→ ${layerLongLabel(next)}）: 位置を合わせてクリックで確定`,
              `Via placement (→ ${layerLongLabel(next)}): click to place at route end`,
            )
            : uiText('ビア配置をキャンセルしました', 'Cancelled pending via placement'));
          return;
        }
        if (previewSegments.length === 0) {
          if (newPadVia && pendingStartViaId === newPadVia.id) {
            try {
              // Preview this exact removal on the current server revision, then
              // apply its single-use candidate. No history rewind or board PUT.
              const base = `/api/v1/projects/${encodeURIComponent(projectId)}/board`;
              const preview = await fetch(`${base}/changeset-preview`, {
                method: 'POST', headers: routeWriteHeaders(routeSessionRef.current),
                body: JSON.stringify({ id: `undo-${newPadVia.id}`, author: 'web', created_at: new Date().toISOString(),
                  rationale: 'V: take back the unused pad via', operations: [{ op: 'remove_via', via_id: newPadVia.id }] }),
              });
              if (!preview.ok) throw new Error(await refusalReason(preview));
              const candidate = await preview.json() as { candidate_id: string };
              if (!candidate.candidate_id) throw new Error(uiText('取り消し候補を取得できませんでした', 'Failed to obtain undo candidate'));
              const applied = await fetch(`${base}/candidates/${encodeURIComponent(candidate.candidate_id)}/apply`, {
                method: 'POST', headers: routeWriteHeaders(routeSessionRef.current), body: '{}',
              });
              if (!applied.ok) throw new Error(await refusalReason(applied));
              const result = await applied.json() as { result: { project: { board: BoardDto } } };
              applyServerBoard(
                result.result.project.board,
                uiText(
                  `ビアを取り消し、${layerLongLabel(newPadVia.layer)} に戻りました`,
                  `Via undone, returned to ${layerLongLabel(newPadVia.layer)}`,
                ),
                false,
              );
              setPendingStartViaId(null);
              setPendingStartIsAnchor(true);
              setPendingRouteSourceAnchor(newPadVia.anchor);
              setPendingRouteLayer(newPadVia.layer);
              setActiveLayer(newPadVia.layer);
              committedLegsRef.current = Math.max(0, committedLegsRef.current - 1);
              setNewPadVia(null);
            } catch (error) {
              setStatus(uiText(`ビアを取り消せませんでした: ${describeFailure('ja', error)}`, `Failed to undo via: ${describeFailure('en', error)}`));
            }
            return;
          }
          if (!pendingContinuation?.via_id && startsOnPlatedPad(pendingStart, pendingRouteNetName, nearestAnchor(pendingStart.x, pendingStart.y))) {
            setPendingRouteLayer(nextLayer);
            setActiveLayer(nextLayer);
            setStatus(uiText(
              `スルーホールパッドから ${layerLongLabel(nextLayer)} で配線します`,
              `Routing from through-hole pad on ${layerLongLabel(nextLayer)}`,
            ));
            return;
          }
          if (pendingStartViaId && !pendingContinuation) {
            // Nothing routed yet from a saved via: it already joins every layer,
            // so V only picks the layer the first leg leaves on.
            setPendingRouteLayer(nextLayer);
            setActiveLayer(nextLayer);
            setStatus(uiText(
              `ビアから ${layerLongLabel(nextLayer)} で配線します`,
              `Routing from via on ${layerLongLabel(nextLayer)}`,
            ));
            return;
          }
          if (pendingContinuation?.via_id) {
            const restoredLayer = await undoVia();
            if (!restoredLayer) return;
            setPendingRouteLayer(restoredLayer);
            setActiveLayer(restoredLayer);
            setStatus(uiText(
              `ビアを取り消し、${layerLongLabel(restoredLayer)} に戻りました`,
              `Via undone, returned to ${layerLongLabel(restoredLayer)}`,
            ));
            return;
          }
        }
        const target = nextPendingViaLayer(currentLayer, null, layerCount);
        if (!target) return;
        setPendingViaTargetLayer(target);
        setStatus(uiText(
          `ビア配置モード（→ ${layerLongLabel(target)}）: 位置を合わせてクリックで確定（もう一度押すとキャンセル）`,
          `Via placement (→ ${layerLongLabel(target)}): click to place at route end (press again to cancel)`,
        ));
        return;
      }
      setActiveLayer(nextLayer);
      setStatus(uiText(`アクティブ層: ${layerLongLabel(nextLayer)}`, `Active layer: ${layerLongLabel(nextLayer)}`));
    } finally {
      layerBusyRef.current = false;
      setLayerOperation(n => n + 1);
    }
  };

  // A quick second keypress can arrive before the POST returns. Handle it
  // with the updated continuation/via ID after React commits that response.
  useEffect(() => {
    if (queuedLayerToggleRef.current && !layerBusyRef.current) {
      queuedLayerToggleRef.current = false;
      void toggleRouteLayer(Boolean(pendingStart));
    }
  }, [layerOperation]);

  const routePreview = (): RoutingSegment[] => previewSegments;

  const pendingViaPreview: PendingViaPreview | null = (() => {
    if (!pendingStart || !pendingViaTargetLayer) return null;
    const endpoint = resolvePendingViaEndpoint(previewSegments, pendingStart);
    if (!endpoint) return null;
    const size = viaSize?.(pendingRouteNetName) ?? { diameter: DEFAULT_VIA_DIAMETER, drill: 3 };
    return {
      x: endpoint.x,
      y: endpoint.y,
      targetLayer: pendingViaTargetLayer,
      diameter: size.diameter > 0 ? size.diameter : DEFAULT_VIA_DIAMETER,
      drill: size.drill > 0 ? size.drill : 3,
      violation: pendingViaViolation,
    };
  })();

  return {
    previewBlocked,
    bezierEnd,
    confirmBezier: () => { if (!previewBlocked && previewSegments.length && bezierEnd && curve?.kind === 'bezier') void routeAt(bezierEnd, undefined, 1, true); },
    resetBezierEnd: () => setBezierEnd(null),
    pendingStart,
    pendingRouteNetName,
    pendingViaPreview,
    /// The layer key would take back the via it just placed.
    viaUndoable: Boolean(pendingStart && !pendingViaTargetLayer && previewSegments.length === 0 && (pendingContinuation?.via_id || newPadVia)),
    routeAt,
    cancelRoute,
    abortRoute,
    toggleRouteLayer,
    routePreview,
  };
}
