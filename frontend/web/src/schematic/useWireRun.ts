/// A wire being drawn from one geometric endpoint to another.
///
/// A run may begin at a component pin, a module terminal, or a free-standing
/// label.  Only pins carry a pin id, but every origin uses this one waypoint,
/// snap, preview, and finish state.  Keeping a second state machine for labels
/// made a wire from one of them silently ignore its intermediate corners.
///
/// A run is a sequence of presses, not a drag: click a pin, click corners,
/// click the far pin. Closing on a pin makes the connection *and re-arms from
/// there*, so a chain of pins can be wired without going back to the tool —
/// which is why ending the run needs a gesture of its own (double-click, or
/// Escape), and why `finish` exists at all.
///
/// Ending in open sheet does not throw the run away. There is no second pin, so
/// there is no connection to record — but the operator drew a line, and a line
/// that vanishes on release reads as the tool failing. It is kept as a drawing
/// instead, which is precisely what it is.

import { useEffect, useRef, useState } from 'react';
import type { PinAnchor } from './pinGeometry';
import type { SchematicPoint } from './types';
import { LatestRequestQueue } from '../common/latestRequestQueue';

export type RoutePoint = { x: number; y: number };
type WireTarget = {
  kind: 'pin' | 'label' | 'wire' | 'none';
  pin: string | null;
  x: number;
  y: number;
};
type WireTargetPurpose = 'wire' | 'net_label' | 'hier_label';

type Params = {
  projectId: string | null | undefined;
  moduleId: string | null | undefined;
  /// Where the sheet drew each pin. Used to re-find a pin already snapped to,
  /// which must win over "nearest to the cursor" — the cursor may have drifted
  /// off it between the move and the press.
  pinAnchors: PinAnchor[];
  gridStepPx: number;
  onClearSelectedPins: () => void;
  onTogglePinSelection: (pin: string) => void;
  /// Commit the exact line just drawn. Pin ids are optional because a module
  /// terminal or a free-standing label is an endpoint too; the points are what
  /// make the connection.
  onConnectPins: (pinA: string | null, pinB: string | null, points: RoutePoint[]) => void;
  /// A run ended in open sheet, handed over as it was drawn — start point,
  /// corners, end point — so the committed line is the one being previewed.
  onDrawLooseWire: (start: SchematicPoint, waypoints: RoutePoint[], end: SchematicPoint) => void;
};

type WireTargetRequest = {
  projectId: string;
  moduleId?: string;
  excludePin?: string;
  point: SchematicPoint;
  purpose: WireTargetPurpose;
  request: number;
};

type WirePreviewRequest = {
  projectId: string;
  moduleId?: string;
  points: RoutePoint[];
  contextKey: string;
};

async function postWireTarget(request: WireTargetRequest): Promise<WireTarget> {
  const response = await fetch(`/api/v1/projects/${request.projectId}/schematic/wire-target`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      x: request.point.x,
      y: request.point.y,
      module_id: request.moduleId,
      exclude_pin: request.excludePin,
      purpose: request.purpose,
    }),
  });
  if (!response.ok) throw new Error(`${response.status}`);
  return await response.json() as WireTarget;
}

async function postWirePreview(request: WirePreviewRequest): Promise<RoutePoint[]> {
  const response = await fetch(`/api/v1/projects/${request.projectId}/schematic/canonicalize-wire`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    // The sheet lets the server turn the elbow away from pins and wires
    // already there — the same choice the commit makes.
    body: JSON.stringify({ points: request.points, module_id: request.moduleId }),
  });
  if (!response.ok) throw new Error(`${response.status}`);
  const result = await response.json() as { points: RoutePoint[] };
  return result.points;
}

export function useWireRun(params: Params) {
  const [startPin, setStartPin] = useState<string | null>(null);
  const [startPoint, setStartPoint] = useState<SchematicPoint | null>(null);
  const [waypoints, setWaypoints] = useState<RoutePoint[]>([]);
  const [cursor, setCursor] = useState<SchematicPoint | null>(null);
  const [snapPin, setSnapPin] = useState<string | null>(null);
  const [target, setTarget] = useState<WireTarget | null>(null);
  const [previewPoints, setPreviewPoints] = useState<RoutePoint[]>([]);
  const targetRequestRef = useRef(0);
  const previewContextRef = useRef<string | null>(null);
  const lastTrackedPointRef = useRef<SchematicPoint | null>(null);
  const targetQueueRef = useRef<LatestRequestQueue<WireTargetRequest> | null>(null);
  const previewQueueRef = useRef<LatestRequestQueue<WirePreviewRequest> | null>(null);

  if (targetQueueRef.current === null) {
    targetQueueRef.current = new LatestRequestQueue(async (request, generation) => {
      try {
        const resolved = await postWireTarget(request);
        if (
          targetQueueRef.current?.isCurrent(generation)
          && targetRequestRef.current === request.request
        ) {
          setCursor((previous) => (
            previous?.x === resolved.x && previous.y === resolved.y
              ? previous
              : { x: resolved.x, y: resolved.y }
          ));
          setSnapPin(resolved.pin);
          setTarget(resolved);
        }
      } catch {
        // Hover targeting is advisory. A click re-resolves explicitly.
      }
    });
  }

  if (previewQueueRef.current === null) {
    previewQueueRef.current = new LatestRequestQueue(async (request, generation) => {
      try {
        const points = await postWirePreview(request);
        if (
          previewQueueRef.current?.isCurrent(generation)
          && previewContextRef.current === request.contextKey
        ) {
          // It is useful to paint the latest completed server response even if
          // the pointer moved during its request. The queue immediately follows
          // it with the newest position, producing continuous trailing updates.
          setPreviewPoints(points);
        }
      } catch {
        // An obsolete or failed preview is replaced by the newest queued one.
      }
    });
  }

  const targetQueue = targetQueueRef.current;
  const previewQueue = previewQueueRef.current;

  const pinPoint = (pin: string): SchematicPoint | null => {
    const anchor = params.pinAnchors.find((candidate) => candidate.pin === pin);
    return anchor ? { x: anchor.x, y: anchor.y } : null;
  };

  async function fetchWireTarget(
    point: SchematicPoint,
    purpose: WireTargetPurpose = 'wire',
  ): Promise<WireTarget | null> {
    if (!params.projectId) return null;
    return postWireTarget({
      projectId: params.projectId,
      moduleId: params.moduleId ?? undefined,
      excludePin: startPin ?? undefined,
      point,
      purpose,
      request: targetRequestRef.current,
    });
  }

  function adoptWireTarget(resolved: WireTarget) {
    setCursor((previous) => (
      previous?.x === resolved.x && previous.y === resolved.y
        ? previous
        : { x: resolved.x, y: resolved.y }
    ));
    setSnapPin(resolved.pin);
    setTarget(resolved);
  }

  function invalidateWireTargetRequests() {
    targetQueue.invalidate();
    targetRequestRef.current += 1;
  }

  // Explicit clicks need their own answer even when the pointer has moved on
  // before it arrives. They may update hover state only while still latest;
  // otherwise the caller consumes the matching response directly.
  async function resolveWireTarget(
    point: SchematicPoint,
    purpose: WireTargetPurpose = 'wire',
  ) {
    targetQueue.invalidate();
    const request = targetRequestRef.current + 1;
    targetRequestRef.current = request;
    const resolved = await fetchWireTarget(point, purpose);
    if (resolved && targetRequestRef.current === request) adoptWireTarget(resolved);
    return resolved;
  }

  function requestWireTarget(point: SchematicPoint) {
    if (!params.projectId) return;
    const request = targetRequestRef.current + 1;
    targetRequestRef.current = request;
    targetQueue.submit({
      projectId: params.projectId,
      moduleId: params.moduleId ?? undefined,
      excludePin: startPin ?? undefined,
      point,
      purpose: 'wire',
      request,
    });
  }

  useEffect(() => () => {
    invalidateWireTargetRequests();
    previewContextRef.current = null;
    previewQueue.invalidate();
  }, []);

  // Preview the same server-canonical geometry that will be saved. The first
  // grid-cell change is sent immediately; while it is in flight, additional
  // mousemoves collapse to the newest one instead of postponing work until the
  // pointer has stopped. The browser still does not choose the routed elbow.
  useEffect(() => {
    if (!params.projectId || !startPoint || !cursor) {
      previewContextRef.current = null;
      previewQueue.invalidate();
      setPreviewPoints([]);
      return;
    }
    const contextKey = [
      params.projectId,
      `${startPoint.x},${startPoint.y}`,
      ...waypoints.map((point) => `${point.x},${point.y}`),
    ].join('|');
    previewContextRef.current = contextKey;
    previewQueue.submit({
      projectId: params.projectId,
      moduleId: params.moduleId ?? undefined,
      points: [startPoint, ...waypoints, cursor],
      contextKey,
    });
  }, [params.projectId, params.moduleId, startPoint, waypoints, cursor]);
  /// Drop the run's own state.
  function clear() {
    invalidateWireTargetRequests();
    previewContextRef.current = null;
    previewQueue.invalidate();
    lastTrackedPointRef.current = null;
    setStartPin(null);
    setStartPoint(null);
    setWaypoints([]);
    setCursor(null);
    setSnapPin(null);
    setTarget(null);
    setPreviewPoints([]);
  }

  /// Put the tool back to idle, keeping it selected so the next click starts a
  /// fresh run. The pins the run had highlighted go with it.
  function end() {
    params.onClearSelectedPins();
    clear();
  }

  function beginAt(point: SchematicPoint, pin: string | null = null) {
    if (!pin) {
      params.onClearSelectedPins();
    }
    setStartPin(pin);
    setStartPoint(point);
    setWaypoints([]);
    setCursor(point);
    setSnapPin(pin);
    setTarget({ kind: pin ? 'pin' : 'none', pin, x: point.x, y: point.y });
  }

  function connectTo(point: SchematicPoint, endPin: string | null): boolean {
    if (!startPoint) {
      return false;
    }
    params.onConnectPins(
      startPin,
      endPin,
      [startPoint, ...waypoints, point],
    );
    return true;
  }

  /// The run reached a pin.
  function clickPin(pin: string) {
    const target = pinPoint(pin);
    if (!target) {
      return;
    }

    if (!startPoint) {
      params.onClearSelectedPins();
      params.onTogglePinSelection(pin);
      beginAt(target, pin);
      return;
    }

    // Back to where it started: the operator changed their mind.
    if (startPin === pin) {
      end();
      return;
    }

    const pinOrigin = startPin;
    if (pinOrigin) {
      params.onClearSelectedPins();
      params.onTogglePinSelection(pinOrigin);
      params.onTogglePinSelection(pin);
    }
    connectTo(target, pin);

    // Pin-to-pin wiring stays chained. A non-pin source is one completed
    // geometric gesture, just like closing a wire on a terminal or label.
    if (pinOrigin) {
      beginAt(target, pin);
    } else {
      end();
    }
  }

  /// Close a run on an endpoint that has a point but no component-pin id.
  function closeAt(point: SchematicPoint): boolean {
    if (!connectTo(point, null)) {
      return false;
    }
    end();
    return true;
  }

  /// A press on open sheet: a corner, or the pin it landed near.
  function pressOnSheet(point: SchematicPoint) {
    // A target is resolved by the server on pointer movement. If its answer is
    // not back yet, this is a waypoint — never a locally guessed pin.
    const snapped = snapPin ? params.pinAnchors.find((anchor) => anchor.pin === snapPin) : null;

    if (snapped) {
      setCursor({ x: snapped.x, y: snapped.y });
      setSnapPin(snapped.pin);
      clickPin(snapped.pin);
      return;
    }

    // Labels and existing wire runs are targetable electrical geometry too.
    // Their projection was selected by the server; do not reproduce that
    // calculation from the SVG path here.
    if (target && target.kind !== 'none') {
      const resolved = { x: target.x, y: target.y };
      if (startPoint) {
        closeAt(resolved);
      } else {
        beginAt(resolved);
      }
      return;
    }

    if (startPoint) {
      setWaypoints((previous) => [...previous, point]);
    }
    setCursor(point);
    setSnapPin(null);
    setTarget(null);
  }

  /// The pointer moved: the rubber band follows it, and snaps to a pin in reach
  /// so the operator can see what a press would connect to.
  function trackCursor(point: SchematicPoint) {
    const previous = lastTrackedPointRef.current;
    if (previous?.x === point.x && previous.y === point.y) return;
    lastTrackedPointRef.current = point;
    setCursor(point);
    setSnapPin(null);
    // Until the server resolves *this* pointer location, a press is an open
    // waypoint. In particular, it must not close on the prior label or wire.
    setTarget(null);
    requestWireTarget(point);
  }

  /// Finish the run, the way a double-click ends a polyline in any CAD tool.
  /// Landing on a pin makes that last connection first.
  ///
  /// Without this the tool never comes to rest: connecting to a pin immediately
  /// re-arms from it, so the only way to stop was Escape.
  function finish(point: SchematicPoint) {
    if (!startPoint) {
      return;
    }
    // The first press of the double-click that ends the run was taken for a
    // corner — at press time there is nothing to tell the two apart. Drop it: a
    // corner where the run already stops is not a corner, and left in it puts a
    // doubled point in the committed line.
    const corners = waypoints.filter(
      (waypoint) => Math.hypot(waypoint.x - point.x, waypoint.y - point.y) > 1e-6,
    );
    const snapped = snapPin ? params.pinAnchors.find((anchor) => anchor.pin === snapPin) : null;

    // A double-click on a pin has already connected on its first press, which
    // left that pin as the new start; there is nothing more to join.
    if (snapped && snapped.pin !== startPin) {
      const target = pinPoint(snapped.pin);
      if (target) {
        params.onConnectPins(startPin, snapped.pin, [startPoint, ...corners, target]);
      }
    } else {
      params.onDrawLooseWire(startPoint, corners, point);
    }
    end();
  }

  /// The pointer left the sheet. The run stands — only the rubber band goes,
  /// because there is nowhere on the drawing for it to run to.
  function clearCursor() {
    lastTrackedPointRef.current = null;
    invalidateWireTargetRequests();
    setCursor(null);
    setSnapPin(null);
    setTarget(null);
  }

  /// Backspace while drawing: take back the last corner rather than the run.
  function dropLastWaypoint() {
    setWaypoints((previous) => previous.slice(0, -1));
  }

  return {
    startPin,
    startPoint,
    waypoints,
    cursor,
    snapPin,
    previewPoints,
    clickPin,
    beginAt,
    closeAt,
    pressOnSheet,
    trackCursor,
    finish,
    end,
    clear,
    clearCursor,
    dropLastWaypoint,
    resolveWireTarget,
  };
}
