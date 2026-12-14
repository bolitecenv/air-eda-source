import type { Viewport } from '../../common/useCanvasViewport';

// Keep the original device resolution. Spend only spare texture space on
// overscan and bias it toward the leading edge after the first pan step.
export function panBuffer(width: number, height: number, dpr: number) {
  const scale = Math.min(dpr, 4096 / Math.max(width, height), Math.sqrt(8_000_000 / (width * height)));
  const w = Math.max(1, Math.round(width * scale));
  const h = Math.max(1, Math.min(Math.round(height * scale), Math.floor(8_000_000 / w)));
  const extra = Math.max(0, Math.min(0.16, 4096 / Math.max(w, h) - 1, Math.sqrt(8_000_000 / (w * h)) - 1));
  // Centre on whole CSS pixels on standard and Retina displays.
  const step = 2 * Math.ceil(scale);
  return { w, h, dx: Math.floor(w * extra / step) * step, dy: Math.floor(h * extra / step) * step };
}

export function panArea(v: Viewport, size: ReturnType<typeof panBuffer>, prior?: Viewport) {
  const { w, h, dx, dy } = size;
  const width = v.width * (w + dx) / w;
  const height = v.height * (h + dy) / h;
  const same = prior && prior.width === width && prior.height === height;
  if (same && v.x >= prior.x && v.y >= prior.y &&
    v.x + v.width <= prior.x + width && v.y + v.height <= prior.y + height) return prior;
  function start(x: number, span: number, last: number | undefined, pixels: number, extra: number) {
    const fraction = last === undefined ? 0.5 : x < last ? 0.9 : x > last + span * extra / pixels ? 0.1 : 0.5;
    return x - span * Math.round(extra * fraction) / pixels;
  }
  return { x: start(v.x, v.width, same ? prior.x : undefined, w, dx),
    y: start(v.y, v.height, same ? prior.y : undefined, h, dy), width, height };
}
