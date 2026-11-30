/// <reference lib="webworker" />
/// AIR-eda's circuit simulator (Rust, WebAssembly) off the main thread. The
/// engine is fetched on the first run. Runs are serialised: one instance runs
/// one circuit at a time.
import { CIRCUIT_SIM_ENGINE, instantiateCircuitSim, type CircuitSim } from './circuitSimWasm';

export type SimWorkerRequest = { id: number; netlist: string };
export type SimWorkerResponse =
  | { id: number; ok: true; result: unknown; errors: string[]; info: string }
  | { id: number; ok: false; error: string; errors: string[] };

let engine: Promise<CircuitSim> | null = null;
let queue: Promise<unknown> = Promise.resolve();

function start(): Promise<CircuitSim> {
  engine ??= (async () => {
    const response = await fetch(new URL('./generated/circuit-sim.wasm', import.meta.url));
    if (!response.ok) throw new Error(`circuit simulator could not be loaded (${response.status})`);
    return instantiateCircuitSim(await response.arrayBuffer());
  })();
  engine.catch(() => { engine = null; });
  return engine;
}

async function run({ id, netlist }: SimWorkerRequest): Promise<SimWorkerResponse> {
  try {
    const simulation = await start();
    const result = simulation.run(netlist);
    return { id, ok: true, result, errors: [], info: CIRCUIT_SIM_ENGINE };
  } catch (error) {
    return { id, ok: false, error: error instanceof Error ? error.message : String(error), errors: [] };
  }
}

self.onmessage = (event: MessageEvent<SimWorkerRequest>) => {
  queue = queue.then(() => run(event.data)).then((response) => self.postMessage(response));
};
