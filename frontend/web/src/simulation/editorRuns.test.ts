import { describe, expect, it, vi } from 'vitest';
import { serveSimulationRun, watchSimulationRuns } from './editorRuns';
import { summarize } from './circuitSummary';
import type { SimulationRun } from './simulationClient';

const request = {
  netlist: '* test\nR_R1 N_A 0 1e3\nV_V1 N_A 0 DC 5e0\n.op\n.options savecurrents\n.end\n',
  netlist_info: {
    nodes: [{ node: '0', net: 'GND' }, { node: 'N_A', net: 'A' }],
    elements: [
      { name: 'R_R1', kind: 'resistor', refdes: 'R1', nets: ['A', 'GND'], value: 1000 },
      { name: 'V_V1', kind: 'voltage_source', source_id: 'v1', nets: ['A', 'GND'] },
    ],
  },
  analysis: { kind: 'operating_point' as const },
  max_samples: 50,
};
const raw = {
  header: '', numVariables: 2, variableNames: ['n_a', 'v_v1#branch'], numPoints: 1, dataType: 'real' as const,
  data: [
    { name: 'n_a', type: 'voltage', values: [5] },
    { name: 'v_v1#branch', type: 'current', values: [-0.005] },
  ],
};

function api(claimOk = true) {
  const calls: Array<{ url: string; body?: unknown }> = [];
  const fetch = vi.fn(async (url: RequestInfo | URL, init?: RequestInit) => {
    calls.push({ url: String(url), body: init?.body ? JSON.parse(String(init.body)) : undefined });
    if (String(url).endsWith('/claim')) {
      return claimOk
        ? new Response(JSON.stringify({ claim_token: 'tok', timeout_s: 30, request }), { status: 200 })
        : new Response('{}', { status: 409 });
    }
    return new Response('{"accepted":true}', { status: 200 });
  }) as unknown as typeof globalThis.fetch;
  return { fetch, calls };
}

describe('serveSimulationRun', () => {
  it('claims the run, simulates in this tab and posts back only the summary', async () => {
    const { fetch, calls } = api();
    const run = vi.fn(async (): Promise<SimulationRun> => ({ result: raw, errors: ['warning: x'], info: '' }));
    await serveSimulationRun('proj 1', 'run-1', { fetch, run });
    expect(run).toHaveBeenCalledWith(request.netlist, 30_000);
    expect(calls.map((c) => c.url)).toEqual([
      '/api/v1/projects/proj%201/simulation/runs/run-1/claim',
      '/api/v1/projects/proj%201/simulation/runs/run-1/result',
    ]);
    const posted = calls[1].body as { claim_token: string; result: { summary: unknown; engine_messages: string[] } };
    expect(posted.claim_token).toBe('tok');
    expect(posted.result.engine_messages).toEqual(['warning: x']);
    // The very summary the MCP server would have produced from the same vectors.
    expect(posted.result.summary).toEqual(summarize(raw, { ok: true, netlist: '', models_used: [], diagnostics: [], ...request.netlist_info }, request.analysis, { maxSamples: 50 }));
    expect(posted.result.summary).toMatchObject({ node_voltages: { GND: 0, A: 5 } });
  });

  it('does nothing when another tab took the run', async () => {
    const { fetch, calls } = api(false);
    const run = vi.fn();
    await serveSimulationRun('p', 'run-1', { fetch, run });
    expect(run).not.toHaveBeenCalled();
    expect(calls).toHaveLength(1);
  });

  it('reports an engine failure instead of a result', async () => {
    const { fetch, calls } = api();
    const run = vi.fn(async (): Promise<SimulationRun> => { throw new Error('singular matrix'); });
    await serveSimulationRun('p', 'run-1', { fetch, run });
    expect(calls[1].body).toEqual({ claim_token: 'tok', error: 'singular matrix' });
  });
});

describe('watchSimulationRuns', () => {
  /// A server that answers each request for work from a script.
  function server(answers: Array<unknown[] | number>) {
    const urls: string[] = [];
    let release: () => void = () => {};
    const done = new Promise<void>((resolve) => { release = resolve; });
    const fetch = vi.fn(async (url: RequestInfo | URL, init?: RequestInit) => {
      urls.push(String(url));
      const next = answers.shift();
      if (next === undefined) {
        release();
        // Hold the last request open until the watcher is stopped.
        return new Promise<Response>((_, reject) => init?.signal?.addEventListener('abort', () => reject(new Error('aborted'))));
      }
      return typeof next === 'number'
        ? new Response('{}', { status: next })
        : Response.json({ runs: next });
    }) as unknown as typeof globalThis.fetch;
    const sleep = vi.fn(async () => {});
    return { fetch, sleep, urls, done };
  }

  it('keeps asking and hands each new run over once', async () => {
    const api = server([[], ['run-1'], ['run-1'], ['run-1', 'run-2'], []]);
    const onRun = vi.fn();
    const stop = watchSimulationRuns('proj 1', onRun, api);
    await api.done;
    stop();
    expect(onRun.mock.calls).toEqual([['run-1'], ['run-2']]);
    expect(api.urls[0]).toBe('/api/v1/projects/proj%201/simulation/runs?wait_s=25');
    // A run already handed over is not asked about again at once.
    expect(api.sleep).toHaveBeenCalledWith(1000);
  });

  it('backs off after errors and recovers', async () => {
    const api = server([503, 503, ['run-9']]);
    const onRun = vi.fn();
    const stop = watchSimulationRuns('p', onRun, api);
    await api.done;
    stop();
    expect(api.sleep.mock.calls).toEqual([[2000], [4000]]);
    expect(onRun).toHaveBeenCalledWith('run-9');
  });

  it('stops asking when stopped', async () => {
    const api = server([]);
    const stop = watchSimulationRuns('p', vi.fn(), api);
    await api.done;
    stop();
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(api.fetch).toHaveBeenCalledTimes(1);
  });
});
