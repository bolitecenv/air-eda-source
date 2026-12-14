import { panArea, panBuffer } from './panBuffer';
import { createContext, useContext, useLayoutEffect, useRef } from 'react';
import type { Viewport } from '../../common/useCanvasViewport';
import type { SurfaceBatch } from './surfaceInstances';
import { createCopperRenderer, type PlaneKind } from './copperGL';

export const CopperView = createContext<{
  viewport: Viewport;
  screenWidth: number;
  previews: Set<(v: Viewport) => void>;
  fallback: () => void;
} | null>(null);

// Insert transparent GPU planes at their original SVG paint positions.
// The compositor moves cached pixels with the SVG until the next
// viewport needs more coverage or a different zoom level.
export function CopperPlane({ data, kind, dim }: { dim?: boolean; data: Float32Array | SurfaceBatch | null; kind: PlaneKind }) {
  const { viewport, screenWidth, previews, fallback } = useContext(CopperView)!;
  const canvas = useRef<HTMLCanvasElement>(null);
  const renderer = useRef<ReturnType<typeof createCopperRenderer> | null>(null);

  useLayoutEffect(() => {
    const el = canvas.current!;
    el.addEventListener('webglcontextlost', fallback);
    try {
      renderer.current = createCopperRenderer(el, kind);
    } catch (error) {
      console.warn('PCB: using SVG instead of WebGL', error);
      fallback();
    }
    return () => {
      el.removeEventListener('webglcontextlost', fallback);
      const active = renderer.current;
      active?.dispose();
      renderer.current = null;
      // A development StrictMode replay keeps the same canvas mounted.
      queueMicrotask(() => {
        if (!el.isConnected) active?.release();
      });
    };
  }, [fallback, kind]);

  useLayoutEffect(() => {
    const el = canvas.current!;
    const gpu = renderer.current;
    if (!gpu || !data || !screenWidth) return;
    const height = screenWidth * viewport.height / viewport.width;
    const size = panBuffer(screenWidth, height, window.devicePixelRatio || 1);
    const widthPx = size.w + size.dx, heightPx = size.h + size.dy;
    if (el.width !== widthPx) el.width = widthPx;
    if (el.height !== heightPx) el.height = heightPx;
    if (el.width !== widthPx || el.height !== heightPx) { fallback(); return; }
    let last: Viewport | undefined;
    const px = screenWidth / viewport.width;
    const draw = (v: Viewport) => {
      const area = panArea(v, size, last);
      if (area === last) return;
      last = area;
      el.style.width = `${area.width * px}px`;
      el.style.height = `${area.height * px}px`;
      el.style.transform = `translate(${(area.x - viewport.x)*px}px,${(area.y - viewport.y)*px}px)`;
      if (!gpu.draw(data, area, screenWidth * widthPx / size.w)) fallback();
    };
    draw(viewport);
    previews.add(draw);
    return () => { previews.delete(draw); };
  }, [data, previews, viewport, screenWidth, fallback]);

  return <canvas ref={canvas} className="pcb-gpu-canvas" data-copper-plane={kind}
    style={dim ? { opacity: 0.16 } : undefined} aria-hidden="true" hidden={!data} />;
}
