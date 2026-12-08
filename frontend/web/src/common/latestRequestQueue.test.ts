import { describe, expect, it } from 'vitest';
import { LatestRequestQueue } from './latestRequestQueue';

function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>((done) => { resolve = done; });
  return { promise, resolve };
}

async function flushPromises() {
  await Promise.resolve();
  await Promise.resolve();
}

describe('LatestRequestQueue', () => {
  it('starts immediately and coalesces in-flight pointer updates to the latest one', async () => {
    const gates = [deferred(), deferred()];
    const started: number[] = [];
    const queue = new LatestRequestQueue<number>(async (value) => {
      started.push(value);
      await gates[started.length - 1].promise;
    });

    queue.submit(1);
    queue.submit(2);
    queue.submit(3);
    expect(started).toEqual([1]);

    gates[0].resolve();
    await flushPromises();
    expect(started).toEqual([1, 3]);

    gates[1].resolve();
    await flushPromises();
  });

  it('drops queued work on invalidation but accepts a new generation', async () => {
    const gates = [deferred(), deferred()];
    const started: Array<{ value: number; generation: number }> = [];
    const queue = new LatestRequestQueue<number>(async (value, generation) => {
      started.push({ value, generation });
      await gates[started.length - 1].promise;
    });

    queue.submit(1);
    queue.submit(2);
    queue.invalidate();
    queue.submit(3);
    gates[0].resolve();
    await flushPromises();

    expect(started).toEqual([
      { value: 1, generation: 0 },
      { value: 3, generation: 1 },
    ]);

    gates[1].resolve();
    await flushPromises();
  });
});
