// Circuit simulations an agent asked the hosted server for. The server never
// runs the simulator. This editor keeps one request open asking for work
// (`watchSimulationRuns`); the server answers it as soon as a run arrives.
// The editor claims the run, simulates it with the same engine as Simulate,
// summarises the result in schematic terms (the summary the MCP server
// returns) and posts that back. Only the summary travels, never the raw
// waveforms.
//
// It asks rather than listening on the project event stream: the production
// web server holds a stream's response back, so nothing would arrive.
import { useSyncExternalStore } from 'react';
import { runSimulation, type SimulationRun } from './simulationClient';
import { summarize, type Analysis, type NetlistResult, type RawResult } from './circuitSummary';

type RunRequest = {
  netlist: string;
  netlist_info: Pick<NetlistResult, 'nodes' | 'elements'>;
  analysis: Analysis;
  nets?: string[];
  max_samples: number;
};
type Claim = { claim_token: string; timeout_s: number; request: RunRequest };

/// Larger summaries are refused by the server; say so instead of failing there.
const MAX_SUMMARY_BYTES = 8 * 1024 * 1024;

let running = 0;
const listeners = new Set<() => void>();
function setRunning(delta: number) {
  running += delta;
  for (const listener of listeners) listener();
}

/// How many agent simulations this tab is computing now.
export function useEditorSimulationCount(): number {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => running,
  );
}

export async function serveSimulationRun(
  projectId: string,
  runId: string,
  deps: { fetch: typeof fetch; run: (netlist: string, timeoutMs: number) => Promise<SimulationRun> } = {
    fetch: (...args) => fetch(...args),
    run: runSimulation,
  },
): Promise<void> {
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}/simulation/runs/${encodeURIComponent(runId)}`;
  const claimed = await deps.fetch(`${base}/claim`, { method: 'POST' }).catch(() => null);
  // Another tab of this user took it, or it ended: nothing to do here.
  if (!claimed?.ok) return;
  const { claim_token, timeout_s, request } = (await claimed.json()) as Claim;
  const answer = (body: { result?: unknown; error?: string }) =>
    deps
      .fetch(`${base}/result`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ claim_token, ...body }),
      })
      .catch(() => null);
  setRunning(1);
  try {
    const run = await deps.run(request.netlist, timeout_s * 1000);
    const summary = summarize(run.result as unknown as RawResult, request.netlist_info as NetlistResult, request.analysis, {
      maxSamples: request.max_samples,
      nets: request.nets,
    });
    const result = { summary, engine_messages: run.errors.slice(-10) };
    if (JSON.stringify(result).length > MAX_SUMMARY_BYTES) {
      await answer({ error: 'the summary is too large to return; pass nets to limit the traces, or lower max_samples' });
    } else {
      await answer({ result });
    }
  } catch (error) {
    await answer({ error: error instanceof Error ? error.message : String(error) });
  } finally {
    setRunning(-1);
  }
}

/// How long the server may hold one request for work open, in seconds.
const WAIT_S = 25;

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/// Ask the server for this user's waiting runs of the project, one request at
/// a time, and hand each new run to `onRun`. While a request is open the
/// server counts this editor as open. Returns a stop function.
export function watchSimulationRuns(
  projectId: string,
  onRun: (runId: string) => void,
  deps: { fetch: typeof fetch; sleep: (ms: number) => Promise<unknown> } = {
    fetch: (...args) => fetch(...args),
    sleep,
  },
): () => void {
  const controller = new AbortController();
  const url = `/api/v1/projects/${encodeURIComponent(projectId)}/simulation/runs?wait_s=${WAIT_S}`;
  const handed = new Set<string>();
  let stopped = false;
  void (async () => {
    let failures = 0;
    while (!stopped) {
      let pause = 0;
      try {
        const response = await deps.fetch(url, { signal: controller.signal, cache: 'no-store' });
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        const { runs } = (await response.json()) as { runs?: unknown };
        failures = 0;
        const fresh = (Array.isArray(runs) ? runs : []).filter(
          (id): id is string => typeof id === 'string' && !handed.has(id),
        );
        for (const id of fresh) {
          handed.add(id);
          if (handed.size > 64) handed.delete(handed.values().next().value as string);
          if (!stopped) onRun(id);
        }
        // Runs already handed over but not yet claimed come back at once;
        // give the claim a moment rather than asking again immediately.
        if (Array.isArray(runs) && runs.length > 0 && fresh.length === 0) pause = 1000;
      } catch {
        if (stopped) return;
        failures += 1;
        pause = Math.min(30_000, 1000 * 2 ** Math.min(failures, 5));
      }
      if (pause > 0 && !stopped) await deps.sleep(pause);
    }
  })();
  return () => {
    stopped = true;
    controller.abort();
  };
}
