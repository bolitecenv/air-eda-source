import type { Viewport } from '../../common/useCanvasViewport';
import type { PcbSegment, PourKnockout } from '../types';
export const DETAIL_WIDTH = 600;

// Leave room for the compositor to pan without rebuilding SVG on every move.
// Snap outwards so neighboring viewports share the same mounted artwork.
export function paintWindow(v: Viewport) {
  const longSide = Math.max(1, v.width, v.height);
  const tile = 2 ** Math.floor(Math.log2(longSide / 8));
  // At reading scale keep enough copper mounted for a drag of over
  // half a screen plus a guard band. Bound the extra area as we zoom
  // out so intermediate scales don't mount a second board's worth of SVG.
  const detailSpan = 360;
  const extra = Math.min(0.75, (detailSpan / longSide - 1) / 2);
  const margin = Math.max(1 / 6, Math.min(1 / 3, 50 / Math.max(1, v.width)), extra);
  const marginY = Math.max(margin, Math.min(0.5, 50 / Math.max(1, v.height)));
  return {
    left: Math.floor((v.x - v.width * margin) / tile) * tile,
    top: Math.floor((v.y - v.height * marginY) / tile) * tile,
    right: Math.ceil((v.x + v.width * (1 + margin)) / tile) * tile,
    bottom: Math.ceil((v.y + v.height * (1 + marginY)) / tile) * tile,
  };
}

export type PaintWindow = ReturnType<typeof paintWindow>;

export function intersectsTrace(box: PaintWindow, t: Pick<PcbSegment, 'x1'|'y1'|'x2'|'y2'|'width'|'bulge'>) {
  // The sagitta bounds the excursion beyond the chord, including major arcs.
  const margin = t.width / 2 + (t.bulge ? Math.abs(t.bulge) * Math.hypot(t.x2 - t.x1, t.y2 - t.y1) / 2 : 0);
  return Math.min(t.x1, t.x2) <= box.right + margin && Math.max(t.x1, t.x2) >= box.left - margin &&
    Math.min(t.y1, t.y2) <= box.bottom + margin && Math.max(t.y1, t.y2) >= box.top - margin;
}

export function intersectsCutout(box: PaintWindow, cut: PourKnockout) {
  if (cut.kind === 'track') return intersectsTrace(box, cut);
  if (cut.kind === 'disc') {
    return cut.x + cut.r >= box.left && cut.x - cut.r <= box.right &&
      cut.y + cut.r >= box.top && cut.y - cut.r <= box.bottom;
  }
  return cut.x + cut.w >= box.left && cut.x <= box.right &&
    cut.y + cut.h >= box.top && cut.y <= box.bottom;
}

// SVG uses nonzero winding. A window whose boundary and interior are
// untouched by polygon edges has the same winding at every point.
export function pourCoverage(box: PaintWindow, outline: readonly [number, number][]) {
  let winding = 0;
  for (let i = 0; i < outline.length; i++) {
    const [x, y] = outline[i];
    const [u, v] = outline[(i + 1) % outline.length];
    if (Math.min(x, u) <= box.right && Math.max(x, u) >= box.left &&
        Math.min(y, v) <= box.bottom && Math.max(y, v) >= box.top) return 'edge';
    if (Math.min(x, u) > box.right) {
      if (y <= box.top && v > box.top) winding++;
      if (v <= box.top && y > box.top) winding--;
    }
  }
  return winding ? 'inside' : 'outside';
}
