import { RoutePreviewWasm } from './routePreviewWasm';

let engine: Promise<RoutePreviewWasm> | undefined;
self.onmessage = async (event: MessageEvent<{ id: number; snapshot?: string; x: number; y: number }>) => {
  const { id, snapshot, x, y } = event.data;
  try {
    engine ??= (async () => {
      const response = await fetch(new URL('./generated/route-preview.wasm', import.meta.url));
      if (!response.ok) throw new Error('route WASM unavailable');
      return RoutePreviewWasm.instantiate(await response.arrayBuffer());
    })();
    const wasm = await engine;
    if (snapshot !== undefined) wasm.load(snapshot);
    self.postMessage({ id, segments: wasm.preview(x, y) });
  } catch (error) {
    self.postMessage({ id, error: String(error) });
  }
};
