type Exports = { memory: WebAssembly.Memory; board_input_buffer(length: number): number; board_load_snapshot(): number; board_run_job(): number; board_output_pointer(): number };
let engine: Promise<Exports> | undefined;
let currentId = 0;
self.onmessage = async (event: MessageEvent<{ id: number; snapshot?: string; request: unknown }>) => {
  const { id, snapshot, request } = event.data; currentId = id;
  try {
    engine ??= (async () => {
      const response = await fetch(new URL('./generated/board-compute.wasm', import.meta.url));
      if (!response.ok) throw new Error('board WASM unavailable');
      let api: Exports;
      const result = await WebAssembly.instantiate(await response.arrayBuffer(), { env: {
        compute_now_ms: () => performance.now(),
        compute_progress: (pointer: number, length: number) => {
          const progress = JSON.parse(new TextDecoder().decode(new Uint8Array(api.memory.buffer, pointer, length)));
          self.postMessage({ id: currentId, progress });
        },
      } });
      api = result.instance.exports as unknown as Exports; return api;
    })();
    const wasm = await engine;
    const write = (input: string) => {
      const bytes = new TextEncoder().encode(input); const pointer = wasm.board_input_buffer(bytes.length);
      if (!pointer) throw new Error('board snapshot exceeds browser memory limit');
      new Uint8Array(wasm.memory.buffer, pointer, bytes.length).set(bytes);
    };
    if (snapshot !== undefined) { write(snapshot); if (!wasm.board_load_snapshot()) throw new Error('board computation build mismatch'); }
    write(JSON.stringify(request)); const length = wasm.board_run_job();
    const result = JSON.parse(new TextDecoder().decode(new Uint8Array(wasm.memory.buffer, wasm.board_output_pointer(), length)));
    self.postMessage({ id, ...result });
  } catch (error) { self.postMessage({ id, unavailable: String(error) }); }
};
