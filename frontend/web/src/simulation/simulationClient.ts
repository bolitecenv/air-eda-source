import type { RawResult } from './simulationModel';
import type { SimWorkerRequest, SimWorkerResponse } from './simWorker';

export type SimulationRun = { result: RawResult; errors: string[]; info: string };

export class SimulationError extends Error {
  constructor(message: string, readonly errors: string[] = []) {
    super(message);
  }
}

let worker: Worker | null = null;
let nextId = 1;
const pending = new Map<number, { resolve: (run: SimulationRun) => void; reject: (error: Error) => void }>();

function failAll(error: Error) {
  for (const { reject } of pending.values()) reject(error);
  pending.clear();
}

function ensureWorker(): Worker {
  if (worker) return worker;
  worker = new Worker(new URL('./simWorker.ts', import.meta.url), { type: 'module' });
  worker.onmessage = (event: MessageEvent<SimWorkerResponse>) => {
    const response = event.data;
    const waiter = pending.get(response.id);
    if (!waiter) return;
    pending.delete(response.id);
    if (!response.ok) {
      waiter.reject(new SimulationError(response.error, response.errors));
      return;
    }
    const result = response.result as RawResult;
    // Convergence failures and singular matrices come back as errors; an
    // empty vector set is never shown as a result either.
    if (!result || result.numPoints === 0 || result.data.length === 0) {
      waiter.reject(new SimulationError('the circuit simulator returned no data', response.errors));
      return;
    }
    waiter.resolve({ result, errors: response.errors, info: response.info });
  };
  worker.onerror = (event) => {
    failAll(new SimulationError(`simulation engine failed: ${event.message || 'unknown error'}`));
    stopSimulationEngine();
  };
  return worker;
}

/// Discard the engine. A hung or timed-out engine cannot be interrupted from
/// outside, so the worker is terminated and recreated on the next run.
export function stopSimulationEngine() {
  worker?.terminate();
  worker = null;
  failAll(new SimulationError('simulation stopped'));
}

export function runSimulation(netlist: string, timeoutMs = 60_000): Promise<SimulationRun> {
  const target = ensureWorker();
  const id = nextId++;
  return new Promise<SimulationRun>((resolve, reject) => {
    const timer = window.setTimeout(() => {
      if (!pending.has(id)) return;
      pending.delete(id);
      reject(new SimulationError(`simulation exceeded ${Math.round(timeoutMs / 1000)} s and was stopped`));
      stopSimulationEngine();
    }, timeoutMs);
    pending.set(id, {
      resolve: (run) => { window.clearTimeout(timer); resolve(run); },
      reject: (error) => { window.clearTimeout(timer); reject(error); },
    });
    target.postMessage({ id, netlist } satisfies SimWorkerRequest);
  });
}
