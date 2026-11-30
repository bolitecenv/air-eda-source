export type RoutingPoint = {
  x: number;
  y: number;
};

export type RoutingSegment = {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
};

export type OrthogonalRouteMode = 'hvh' | 'vhv';
export type PolylineRouteMode = 'free' | 'orthogonal' | 'angle45';
export type SegmentEndpoint = 'start' | 'end';

function buildAngle45Segments(start: RoutingPoint, end: RoutingPoint): RoutingSegment[] {
  const dx = end.x - start.x;
  const dy = end.y - start.y;
  const step = Math.min(Math.abs(dx), Math.abs(dy));
  const sx = dx === 0 ? 0 : dx > 0 ? 1 : -1;
  const sy = dy === 0 ? 0 : dy > 0 ? 1 : -1;
  const corner = {
    x: start.x + sx * step,
    y: start.y + sy * step,
  };

  if (corner.x === start.x && corner.y === start.y) {
    return [{ x1: start.x, y1: start.y, x2: end.x, y2: end.y }];
  }

  return [
    { x1: start.x, y1: start.y, x2: corner.x, y2: corner.y },
    { x1: corner.x, y1: corner.y, x2: end.x, y2: end.y },
  ];
}

export function buildOrthogonalRoutePoints(
  start: RoutingPoint,
  end: RoutingPoint,
  mode: OrthogonalRouteMode,
  mid: number,
): RoutingPoint[] {
  if (mode === 'hvh') {
    return [
      start,
      { x: mid, y: start.y },
      { x: mid, y: end.y },
      end,
    ];
  }

  return [
    start,
    { x: start.x, y: mid },
    { x: end.x, y: mid },
    end,
  ];
}

export function buildPolylineSegments(start: RoutingPoint, end: RoutingPoint, mode: PolylineRouteMode): RoutingSegment[] {
  if (mode === 'free') {
    // Free mode is also constrained to KiCad-like octolinear routing.
    return buildAngle45Segments(start, end);
  }

  if (mode === 'orthogonal') {
    const elbow = { x: end.x, y: start.y };
    return [
      { x1: start.x, y1: start.y, x2: elbow.x, y2: elbow.y },
      { x1: elbow.x, y1: elbow.y, x2: end.x, y2: end.y },
    ];
  }

  return buildAngle45Segments(start, end);
}

export function resolvePolylineRoutingClick(args: {
  pendingStart: RoutingPoint | null;
  drawChainStart: RoutingPoint | null;
  clickPoint: RoutingPoint;
  clickCount: number;
  mode: PolylineRouteMode;
}): {
  segments: RoutingSegment[];
  pendingStart: RoutingPoint | null;
  drawChainStart: RoutingPoint | null;
  closed: boolean;
} {
  const { pendingStart, drawChainStart, clickPoint, clickCount, mode } = args;

  if (!pendingStart) {
    return {
      segments: [],
      pendingStart: clickPoint,
      drawChainStart: clickPoint,
      closed: false,
    };
  }

  const closeWithDoubleClick = clickCount >= 2 && drawChainStart;
  const endPoint = closeWithDoubleClick ? drawChainStart : clickPoint;
  const segments = buildPolylineSegments(pendingStart, endPoint, mode);

  return {
    segments,
    pendingStart: closeWithDoubleClick ? null : clickPoint,
    drawChainStart: closeWithDoubleClick ? null : drawChainStart,
    closed: !!closeWithDoubleClick,
  };
}

export function updateSegmentEndpoint(segment: RoutingSegment, endpoint: SegmentEndpoint, point: RoutingPoint): RoutingSegment {
  if (endpoint === 'start') {
    return {
      ...segment,
      x1: point.x,
      y1: point.y,
    };
  }

  return {
    ...segment,
    x2: point.x,
    y2: point.y,
  };
}
