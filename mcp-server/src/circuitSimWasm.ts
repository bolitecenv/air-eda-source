/// AIR-eda's circuit simulator (backend/circuit-sim-rs) built to WebAssembly.
/// The caller writes the netlist into the engine's input buffer, runs it and
/// reads JSON back. One instance runs one circuit at a time. Keep this file
/// identical to frontend/web/src/simulation/circuitSimWasm.ts apart from the RawResult import.
import type { RawResult } from './circuitSummary.js';

/// Names the engine in run info.
export const CIRCUIT_SIM_ENGINE = 'AIR-eda circuit simulator';

// Only the part of the WebAssembly API used here, so the file also compiles
// for Node without the DOM library.
declare const WebAssembly: {
  instantiate(bytes: ArrayBuffer | Uint8Array, imports: object): Promise<{ instance: { exports: unknown } }>;
};

type Exports = {
  memory: { buffer: ArrayBuffer };
  sim_input_buffer(length: number): number;
  sim_run(): number;
  sim_output_pointer(): number;
};

export type CircuitSim = { run(netlist: string): RawResult };

export async function instantiateCircuitSim(bytes: ArrayBuffer | Uint8Array): Promise<CircuitSim> {
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const wasm = instance.exports as Exports;
  return {
    run(netlist) {
      const input = new TextEncoder().encode(netlist);
      const pointer = wasm.sim_input_buffer(input.length);
      if (!pointer) throw new Error('netlist is too large for the circuit simulator');
      new Uint8Array(wasm.memory.buffer, pointer, input.length).set(input);
      const length = wasm.sim_run();
      const output = new Uint8Array(wasm.memory.buffer, wasm.sim_output_pointer(), length);
      const parsed = JSON.parse(new TextDecoder().decode(output)) as { result?: RawResult; error?: string };
      if (parsed.error !== undefined || !parsed.result) throw new Error(parsed.error ?? 'circuit simulator returned nothing');
      return parsed.result;
    },
  };
}
