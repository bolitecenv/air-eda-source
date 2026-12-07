// Circuit simulation for MCP: run the server-built SPICE netlist through the
// same circuit simulator WebAssembly (backend/circuit-sim-rs) the web editor
// uses. The summary lives in
// circuitSummary.ts, shared with the web editor.
import { Worker } from "node:worker_threads";
import type { RawResult } from "./circuitSummary.js";

export * from "./circuitSummary.js";

let running = false;

/// Run one netlist in a worker thread. One run at a time per process; a run
/// past the timeout is terminated (the engine cannot be interrupted otherwise).
export async function runNetlist(netlist: string, timeoutMs = 60_000): Promise<{ result: RawResult; errors: string[] }> {
  if (running) throw new Error("another circuit simulation is already running in this MCP server; retry when it finishes");
  running = true;
  const worker = new Worker(new URL("./circuitSimWorker.js", import.meta.url), { workerData: { netlist } });
  try {
    return await new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        reject(new Error(`circuit simulation exceeded ${Math.round(timeoutMs / 1000)} s and was stopped`));
        void worker.terminate();
      }, timeoutMs);
      worker.once("message", (message: { ok: boolean; result?: RawResult; errors?: string[]; error?: string }) => {
        clearTimeout(timer);
        if (!message.ok) { reject(new Error(message.error ?? "simulation failed")); return; }
        const result = message.result!;
        if (!result || result.numPoints === 0 || result.data.length === 0) {
          reject(new Error(`the circuit simulator returned no data${message.errors?.length ? `: ${message.errors.slice(-5).join(" | ")}` : ""}`));
          return;
        }
        resolve({ result, errors: message.errors ?? [] });
      });
      worker.once("error", (error) => { clearTimeout(timer); reject(error); });
      worker.once("exit", (code) => { clearTimeout(timer); reject(new Error(`simulation worker exited (${code})`)); });
    });
  } finally {
    running = false;
    void worker.terminate();
  }
}
