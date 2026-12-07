// One circuit simulation in a worker thread, so a run past its timeout can be
// terminated: the WebAssembly engine cannot be interrupted from outside.
import { readFile } from "node:fs/promises";
import { parentPort, workerData } from "node:worker_threads";
import { instantiateCircuitSim } from "./circuitSimWasm.js";

const { netlist } = workerData as { netlist: string };

try {
  // Built by scripts/build-circuit-wasm.mjs next to dist/.
  const simulation = await instantiateCircuitSim(await readFile(new URL("../generated/circuit-sim.wasm", import.meta.url)));
  parentPort?.postMessage({ ok: true, result: simulation.run(netlist), errors: [] });
} catch (error) {
  parentPort?.postMessage({ ok: false, error: error instanceof Error ? error.message : String(error) });
}
