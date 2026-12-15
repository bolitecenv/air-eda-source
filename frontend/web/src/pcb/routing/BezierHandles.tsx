import { useState } from 'react';

type Point = { x: number; y: number };
export type Handles = [[number, number], [number, number]];
export const sBend: Handles = [[0.33, 0.30], [0.67, -0.30]];
export const arch: Handles = [[0.24, 0.45], [0.76, 0.45]];

export function handleAt(a: Point, b: Point, [u, v]: number[]): Point {
  return { x: a.x + u * (b.x - a.x) - v * (b.y - a.y), y: a.y + u * (b.y - a.y) + v * (b.x - a.x) };
}

// Work in the chord frame shared with Rust. Keep the longitudinal positions
// ordered so that a drag cannot turn the trace into a loop.
export function moveHandle(a: Point, b: Point, handles: Handles, index: number, p: Point): Handles {
  const x = b.x - a.x, y = b.y - a.y, len2 = x * x + y * y;
  if (len2 < 1e-12) return handles;
  const u = ((p.x - a.x) * x + (p.y - a.y) * y) / len2;
  const v = ((p.y - a.y) * x - (p.x - a.x) * y) / len2;
  const next: Handles = [...handles];
  const min = index === 0 ? 0.05 : handles[0][0], max = index === 0 ? handles[1][0] : 0.95;
  next[index] = [Math.min(max, Math.max(min, u)), Math.min(1.5, Math.max(-1.5, v))];
  return next;
}

export function BezierHandles({ start, end, handles, update, scale, blocked }: {
  start: Point; end: Point; handles: Handles; update: (h: Handles) => void; scale: number; blocked: boolean;
}) {
  // Drag locally, then request one authoritative clearance check on release.
  const [draft, setDraft] = useState<Handles | null>(null);
  const points = (draft ?? handles).map(h => handleAt(start, end, h));
  const [a, b] = points;
  return (
    <g data-bezier-editor="" pointerEvents="none">
      <path d={`M${start.x} ${start.y} C${a.x} ${a.y} ${b.x} ${b.y} ${end.x} ${end.y}`}
        stroke={blocked && !draft ? '#fa6262' : '#6ee7ed'} fill="none"
        strokeDasharray={draft ? undefined : '5 4'} strokeWidth={draft ? 3 : 1.5} vectorEffect="non-scaling-stroke" />
      {points.map((point, i) => {
        const anchor = i === 0 ? start : end;
        return <g key={i}>
          <line x1={anchor.x} y1={anchor.y} x2={point.x} y2={point.y} stroke="#bcefff"
            strokeDasharray="4 3" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
          <circle data-bezier-handle={i} cx={point.x} cy={point.y} r={7 * scale}
            fill="#083344" stroke="#67e8f9" strokeWidth={2 * scale} pointerEvents="all"
            style={{ cursor: 'grab', touchAction: 'none' }}
            onMouseDown={e => e.stopPropagation()}
            onPointerDown={e => {
              if (e.button !== 0) return;
              e.preventDefault(); e.stopPropagation();
              e.currentTarget.setPointerCapture(e.pointerId);
              setDraft(handles);
            }}
            onPointerMove={e => {
              if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
              const m = e.currentTarget.getScreenCTM();
              if (m) setDraft(moveHandle(start, end, handles, i,
                new DOMPoint(e.clientX, e.clientY).matrixTransform(m.inverse())));
            }}
            onPointerUp={e => {
              if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
              if (draft) update(draft);
              setDraft(null);
            }}
            onLostPointerCapture={() => setDraft(null)}
          />
        </g>;
      })}
    </g>
  );
}
