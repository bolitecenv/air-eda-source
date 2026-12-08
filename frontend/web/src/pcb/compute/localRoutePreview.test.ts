import { afterEach, describe, expect, it, vi } from 'vitest';
import { LocalRoutePreview } from './localRoutePreview';

class FakeWorker {
  onmessage: ((event: MessageEvent) => void) | null = null;
  onerror: (() => void) | null = null;
  onmessageerror: (() => void) | null = null;
  messages: Array<{ id: number; snapshot?: string; x: number; y: number }> = [];
  terminate = vi.fn();
  postMessage(message: typeof this.messages[number]) { this.messages.push(message); }
  reply(segments: unknown = [{ x1: 10, y1: 10, x2: 50, y2: 40 }]) {
    this.onmessage?.({ data: { id: this.messages[this.messages.length - 1]!.id, segments } } as MessageEvent);
  }
}
const request = (key = 'leg-a', x = 50) => ({ contextKey: key, url: '/api/interactive-route', body: JSON.stringify({ x2: x, y2: 40 }) });
async function sent(worker: FakeWorker, count: number) {
  await vi.waitFor(() => expect(worker.messages).toHaveLength(count));
}
afterEach(() => vi.useRealTimers());
describe('local route preview lifecycle', () => {
  it('loads the board once and sends only cursor coordinates afterwards; invalidates on edits', async () => {
    const worker = new FakeWorker();
    const fetcher = vi.fn(async () => new Response('{"scene":"fixture"}'));
    const client = new LocalRoutePreview(() => worker as unknown as Worker, fetcher);
    let result = client.preview(request()); await sent(worker, 1); worker.reply(); expect(await result).toHaveLength(1);
    result = client.preview(request('leg-a', 60)); await sent(worker, 2); worker.reply(); await result;
    expect(fetcher).toHaveBeenCalledTimes(1);
    expect(worker.messages[0].snapshot).toBe('{"scene":"fixture"}');
    expect(worker.messages[1]).toEqual({ id: 2, snapshot: undefined, x: 60, y: 40 });
    client.invalidate();
    result = client.preview(request('leg-b')); await sent(worker, 3); worker.reply(); await result;
    expect(fetcher).toHaveBeenCalledTimes(2);
    client.dispose(); expect(worker.terminate).toHaveBeenCalledOnce();
  });
  it('rejects obsolete replies after revision changes', async () => {
    const worker = new FakeWorker(); const client = new LocalRoutePreview(() => worker as unknown as Worker, async () => new Response('{}'));
    const result = client.preview(request()); await sent(worker, 1); client.invalidate(); worker.reply(); expect(await result).toBeNull();
    client.dispose();
  });
  it('does not retry a missing context endpoint on every cursor move', async () => {
    const worker = new FakeWorker(); const fetcher = vi.fn(async () => new Response('', { status: 404 }));
    const client = new LocalRoutePreview(() => worker as unknown as Worker, fetcher);
    await expect(client.preview(request())).rejects.toThrow('再試行'); await expect(client.preview(request())).rejects.toThrow('再試行');
    expect(fetcher).toHaveBeenCalledOnce(); expect(worker.messages).toHaveLength(0); client.dispose();
  });
  it('reports failures without server compute; restarting the gesture allows retry', async () => {
    const worker = new FakeWorker(); const client = new LocalRoutePreview(() => worker as unknown as Worker, async () => new Response('{}'));
    const result = client.preview(request()); const check = expect(result).rejects.toThrow('画面を更新'); await sent(worker, 1);
    worker.onmessage?.({ data: { id: 1, error: 'build mismatch' } } as MessageEvent);
    await check; await expect(client.preview(request('next'))).rejects.toThrow('画面を更新');
    expect(worker.messages).toHaveLength(1); expect(worker.terminate).toHaveBeenCalled();
    client.invalidate(); const retry = client.preview(request('new')); await sent(worker, 2); worker.reply(); expect(await retry).toHaveLength(1); client.dispose();
  });
  it('reports unavailable Worker before fetching any board', async () => {
    const fetcher = vi.fn(); const client = new LocalRoutePreview(() => { throw new Error('unavailable'); }, fetcher);
    await expect(client.preview(request())).rejects.toThrow('再試行'); expect(fetcher).not.toHaveBeenCalled(); client.dispose();
  });
  it('expires an otherwise unchanged context', async () => {
    const worker = new FakeWorker(); const fetcher = vi.fn(async () => new Response('{}'));
    const client = new LocalRoutePreview(() => worker as unknown as Worker, fetcher);
    const clock = vi.spyOn(Date, 'now').mockReturnValue(100);
    let result = client.preview(request()); await sent(worker, 1); worker.reply(); await result;
    clock.mockReturnValue(16_000);
    result = client.preview(request()); await sent(worker, 2); worker.reply(); await result;
    expect(fetcher).toHaveBeenCalledTimes(2); client.dispose(); clock.mockRestore();
  });
  it('bounds a hung worker and reports retry', async () => {
    vi.useFakeTimers();
    const worker = new FakeWorker(); const client = new LocalRoutePreview(() => worker as unknown as Worker, async () => new Response('{}'));
    const result = client.preview(request()); const check = expect(result).rejects.toThrow('対象範囲を減らして再試行'); await vi.advanceTimersByTimeAsync(3_100);
    await check; expect(worker.terminate).toHaveBeenCalled(); client.dispose();
  });
});

it('handles an exhausted local search without asking the API again', async () => {
  const worker = new FakeWorker(); const fetcher = vi.fn(async () => new Response('{}'));
  const client = new LocalRoutePreview(() => worker as unknown as Worker, fetcher);
  const result = client.preview(request()); await sent(worker, 1); worker.reply([]);
  expect(await result).toEqual([]); expect(fetcher).toHaveBeenCalledOnce(); client.dispose();
});

it('terminates obsolete synchronous searches and restarts on the new leg', async () => {
  const first = new FakeWorker(), second = new FakeWorker();
  const factory = vi.fn().mockReturnValueOnce(first).mockReturnValueOnce(second);
  const client = new LocalRoutePreview(factory, async () => new Response('{}'));
  const old = client.preview(request()); await sent(first, 1);
  client.invalidate(); expect(await old).toBeNull(); expect(first.terminate).toHaveBeenCalledOnce();
  const next = client.preview(request('new-leg')); await sent(second, 1);
  first.reply(); // An old reply may not resolve the new request.
  second.reply(); expect(await next).toHaveLength(1);
  expect(factory).toHaveBeenCalledTimes(2); client.dispose();
});

it('returns advisory drag geometry and sends explicit drag coordinates without reloading the context', async () => {
  const worker = new FakeWorker(); const fetcher = vi.fn(async () => new Response('{"request":{"picked_id":"t"}}'));
  const client = new LocalRoutePreview<{ traces: unknown[]; removed_trace_ids: string[]; error?: string }>(() => worker as unknown as Worker, fetcher);
  const input = { contextKey: 'drag-1', url: '/api/drag-route-preview', body: JSON.stringify({ cursor_x: 75, cursor_y: 30 }), point: { x: 75, y: 30 } };
  const pending = client.preview(input); await sent(worker, 1);
  expect(worker.messages[0]).toMatchObject({ x: 75, y: 30 });
  worker.reply({ traces: [], removed_trace_ids: [], error: 'blocked' });
  expect(await pending).toEqual({ traces: [], removed_trace_ids: [], error: 'blocked' });
  const next = client.preview({ ...input, point: { x: 80, y: 35 } }); await sent(worker, 2);
  expect(worker.messages[1]).toEqual({ id: 2, snapshot: undefined, x: 80, y: 35 });
  worker.reply({ traces: [{ id: 'local-only' }], removed_trace_ids: ['t'] });
  expect(await next).toEqual({ traces: [{ id: 'local-only' }], removed_trace_ids: ['t'] });
  expect(fetcher).toHaveBeenCalledOnce(); client.dispose();
});

it('an unsupported snapshot stops locally and can be retried after a new gesture', async () => {
  const worker = new FakeWorker(); const fetcher = vi.fn(async () => new Response('{}'));
  const client = new LocalRoutePreview(() => worker as unknown as Worker, fetcher);
  const pending = client.preview(request()); const rejected = expect(pending).rejects.toThrow('再試行');
  await sent(worker, 1); worker.reply(null); await rejected;
  expect(fetcher).toHaveBeenCalledOnce(); client.invalidate();
  const retry = client.preview(request('new')); await sent(worker, 2); worker.reply([]);
  expect(await retry).toEqual([]); client.dispose();
});

it('preserves authorization failures instead of misreporting a WASM outage', async () => {
  const worker = new FakeWorker();
  const client = new LocalRoutePreview(() => worker as unknown as Worker, async () => new Response(JSON.stringify({ error: 'このプロジェクトは閲覧専用です。' }), { status: 403 }));
  await expect(client.preview(request())).rejects.toThrow('閲覧専用');
  expect(worker.messages).toHaveLength(0);
  client.dispose();
});
