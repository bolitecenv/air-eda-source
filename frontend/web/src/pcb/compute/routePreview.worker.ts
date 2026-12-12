import { RoutePreviewWasm, type ViaClearanceViolation } from './routePreviewWasm';

let engine: Promise<RoutePreviewWasm> | undefined;
self.onmessage = async (
  event: MessageEvent<{
    id: number;
    snapshot?: string;
    x: number;
    y: number;
    checkVia?: boolean;
    viaFallback?: { x: number; y: number };
  }>,
) => {
  const { id, snapshot, x, y, checkVia, viaFallback } = event.data;
  try {
    engine ??= (async () => {
      const response = await fetch(new URL('./generated/route-preview.wasm', import.meta.url));
      if (!response.ok) throw new Error('route WASM unavailable');
      return RoutePreviewWasm.instantiate(await response.arrayBuffer());
    })();
    const wasm = await engine;
    if (snapshot !== undefined) wasm.load(snapshot);
    const segments = checkVia ? wasm.previewForVia(x, y) : wasm.preview(x, y);
    let viaViolation: ViaClearanceViolation | null = null;
    if (checkVia) {
      let viaPoint: { x: number; y: number } | null = viaFallback ?? null;
      if (Array.isArray(segments) && segments.length > 0) {
        const last = segments[segments.length - 1] as { x2?: unknown; y2?: unknown };
        if (typeof last?.x2 === 'number' && typeof last?.y2 === 'number') {
          viaPoint = { x: last.x2, y: last.y2 };
        }
      }
      if (viaPoint) {
        viaViolation = wasm.checkVia(viaPoint.x, viaPoint.y);
      }
    }
    self.postMessage({ id, segments, viaViolation });
  } catch (error) {
    self.postMessage({ id, error: String(error) });
  }
};
