import type { RoutingSegment } from '../../common/routing';

/** Rust-owned buffers. Calls run sequentially inside a dedicated Worker. */
type RouteExports = {
  memory: WebAssembly.Memory;
  input_buffer: (length: number) => number;
  load_snapshot: () => number;
  preview: (x: number, y: number) => number;
  output_pointer: () => number;
};
export class RoutePreviewWasm {
  constructor(private readonly wasm: RouteExports) {}
  load(snapshot: string) {
    const data = new TextEncoder().encode(snapshot);
    const pointer = this.wasm.input_buffer(data.length);
    if (!pointer) throw new Error('route snapshot exceeds the WASM limit');
    new Uint8Array(this.wasm.memory.buffer, pointer, data.length).set(data);
    if (!this.wasm.load_snapshot()) throw new Error('route engine build mismatch or invalid snapshot');
  }
  preview<T = RoutingSegment[]>(x: number, y: number): T | null {
    const length = this.wasm.preview(x, y);
    // A WASM call may grow memory: always obtain the current buffer afterwards.
    const bytes = new Uint8Array(this.wasm.memory.buffer, this.wasm.output_pointer(), length);
    return JSON.parse(new TextDecoder().decode(bytes)) as T | null;
  }
  static async instantiate(bytes: BufferSource) {
    const { instance } = await WebAssembly.instantiate(bytes, {});
    return new RoutePreviewWasm(instance.exports as unknown as RouteExports);
  }
}
