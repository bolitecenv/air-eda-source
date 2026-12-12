import { afterEach, expect, it, vi } from 'vitest';
import { LocalBoardCompute, type ComputeRequest } from './localBoardCompute';
class WorkerStub {
  onmessage: ((e: MessageEvent) => void) | null = null;
  onerror: (() => void) | null = null;
  onmessageerror: (() => void) | null = null;
  messages: Array<{ id: number; snapshot?: string; request: unknown }> = [];
  terminate = vi.fn();
  postMessage(m: typeof this.messages[number]) { this.messages.push(m); }
  reply(body: object) { this.onmessage?.({ data: { id: this.messages[this.messages.length - 1]!.id, ...body } } as MessageEvent); }
}
const request: ComputeRequest = { kind: 'autoroute', options: { max_iterations: 1 } };
const output = { operations: [{ op: 'add_trace', trace: { id: 'route' } }], result: { nets_routed: 1 } };
const safe = { candidate_id: 'reviewed', safe_to_apply: true, regression_issue_count: 0, diff_pair_metrics: [] };
const response = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status });
function setup(validate = safe) {
  const worker = new WorkerStub();
  const fetcher = vi.fn(async (url: RequestInfo | URL) => {
    const path = String(url);
    if (path.endsWith('/context')) return response({ context_id: 'context', snapshot: { engine_build: 'engine' } });
    if (path.endsWith('/validate')) return response(validate);
    return response({ result: { project: { board: { traces: [{ id: 'server' }] } } } });
  });
  const client = new LocalBoardCompute(() => worker as unknown as Worker, fetcher);
  return { client, worker, fetcher, paths: () => fetcher.mock.calls.map(c => String(c[0])) };
}
const sent = async (worker: WorkerStub, count = 1) => { await vi.waitFor(() => expect(worker.messages).toHaveLength(count)); };
afterEach(() => vi.useRealTimers());
it('runs locally, validates exactly its operations and applies only the server board', async () => {
  const { client, worker, fetcher, paths } = setup(); const progress = vi.fn();
  const result = client.commit('a/b', request, progress); await sent(worker);
  worker.reply({ progress: { running: true } }); expect(progress).toHaveBeenCalledOnce(); expect(paths()).toHaveLength(1);
  worker.reply({ output }); expect((await result).board.traces![0].id).toBe('server');
  expect(paths()).toEqual(['/api/v1/projects/a%2Fb/board/compute/context', '/api/v1/projects/a%2Fb/board/compute/validate', '/api/v1/projects/a%2Fb/board/candidates/reviewed/apply']);
  expect(JSON.parse((fetcher.mock.calls[1] as unknown as [string, RequestInit])[1].body as string).operations).toEqual(output.operations); client.dispose();
});
it.each([{ ...safe, safe_to_apply: false }, { ...safe, regression_issue_count: 1 }, { ...safe, diff_pair_metrics: [{ new_signal_issues: ['regression'] }] }])('applies a candidate with candidate_id even when advisory DRC flags are set %#', async advisory => {
  const { client, worker, paths } = setup(advisory as typeof safe); const result = client.commit('p', request);
  await sent(worker); worker.reply({ output }); await result; expect(paths().some(p => p.endsWith('/apply'))).toBe(true); client.dispose();
});
it('never applies when candidate_id is missing', async () => {
  const { client, worker, paths } = setup({ ...safe, candidate_id: '' }); const result = client.commit('p', request); const check = expect(result).rejects.toThrow('適用候補');
  await sent(worker); worker.reply({ output }); await check; expect(paths().some(p => p.endsWith('/apply'))).toBe(false); client.dispose();
});
it('terminates cancelled work and ignores its late response without fallback or apply', async () => {
  const { client, worker, paths } = setup(); const result = client.commit('p', request); const check = expect(result).rejects.toMatchObject({ name: 'AbortError' });
  await sent(worker); client.cancel(); worker.reply({ output }); await check; expect(worker.terminate).toHaveBeenCalledOnce(); expect(paths()).toHaveLength(1);
});
it('a cancelled preview cannot be applied later', async () => {
  const { client, worker, paths } = setup(); const pending = client.plan('p', request); await sent(worker); worker.reply({ output }); const plan = await pending;
  client.cancel(); await expect(client.apply(plan)).rejects.toMatchObject({ name: 'AbortError' }); expect(paths()).toHaveLength(2);
});
it('WASM unavailability reports a reload hint without server compute, validation or apply, and can retry', async () => {
  const { client, worker, paths } = setup();
  const failed = client.commit('p', request); const check = expect(failed).rejects.toThrow('画面を更新');
  await sent(worker); worker.reply({ unavailable: 'mismatch' }); await check;
  expect(paths().map(p => p.split('/').pop())).toEqual(['context']);
  const retry = client.commit('p', request); await sent(worker, 2); worker.reply({ output }); await retry;
  expect(paths().map(p => p.split('/').pop())).toEqual(['context', 'context', 'validate', 'apply']); client.dispose();
});
it('geometry errors do not run the native optimizer a second time', async () => {
  const { client, worker, paths } = setup(); const result = client.commit('p', request); const check = expect(result).rejects.toThrow('invalid bus');
  await sent(worker); worker.reply({ error: 'invalid bus' }); await check; expect(paths()).toHaveLength(1); client.dispose();
});
it('stale validation stops before apply', async () => {
  const { client, worker, fetcher, paths } = setup(); fetcher.mockImplementation(async url => String(url).endsWith('/context') ? response({ context_id: 'c', snapshot: { engine_build: 'e' } }) : response({ error: 'board changed' }, 409));
  const result = client.commit('p', request); const check = expect(result).rejects.toThrow('board changed'); await sent(worker); worker.reply({ output }); await check;
  expect(paths()).toHaveLength(2); client.dispose();
});
it('length previews reuse their snapshot, send only parameters and never validate or apply', async () => {
  const { client, worker, paths } = setup(); let preview = client.preview('p', { x: 1 }); await sent(worker); worker.reply({ output }); await preview;
  preview = client.preview('p', { x: 2 }); await sent(worker, 2); worker.reply({ output }); await preview;
  expect(worker.messages[1].snapshot).toBeUndefined(); expect(paths()).toHaveLength(1); client.dispose();
});
it('a timed-out Worker terminates and reports retry without contacting native compute', async () => {
  vi.useFakeTimers(); const { client, worker, paths } = setup(); const result = client.commit('p', request);
  const check = expect(result).rejects.toThrow('対象範囲を減らして再試行');
  await vi.advanceTimersByTimeAsync(0); expect(worker.messages).toHaveLength(1); await vi.advanceTimersByTimeAsync(120_001); await check;
  expect(worker.terminate).toHaveBeenCalled(); expect(paths().map(p => p.split('/').pop())).toEqual(['context']); client.dispose();
});
it('cancel during the context fetch cannot start a Worker', async () => {
  const { client, worker, fetcher, paths } = setup(); let release!: (r: Response) => void;
  fetcher.mockImplementation(() => new Promise(r => { release = r; })); const result = client.commit('p', request); const check = expect(result).rejects.toMatchObject({ name: 'AbortError' });
  client.cancel(); release(response({ context_id: 'c', snapshot: { engine_build: 'e' } })); await check; expect(worker.messages).toHaveLength(0); expect(paths()).toHaveLength(1);
});
it('checks the reverse bus candidate when the forward candidate is unsafe', async () => {
  const { client, worker, fetcher, paths } = setup(); let validations = 0;
  fetcher.mockImplementation(async url => {
    if (String(url).endsWith('/context')) return response({ context_id: 'c', snapshot: { engine_build: 'e' } });
    if (String(url).endsWith('/validate')) return response(++validations === 1 ? { ...safe, safe_to_apply: false } : safe);
    return response({ result: { project: { board: {} } } });
  });
  const result = client.commit('p', { kind: 'bus_via', options: {} }); await sent(worker);
  worker.reply({ output: { operations: [], result: { alternatives: [output] } } }); await result;
  expect(validations).toBe(2); expect(paths().filter(p => p.endsWith('/apply'))).toHaveLength(1); client.dispose();
});
