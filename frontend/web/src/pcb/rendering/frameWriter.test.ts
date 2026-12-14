import { afterEach, expect, it, vi } from 'vitest';
import { frameWriter } from './frameWriter';

afterEach(() => vi.unstubAllGlobals());

it('paints only the latest sample and accepts another burst after paint', () => {
  const frames: FrameRequestCallback[] = [];
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => frames.push(cb) - 1);
  const write = vi.fn();
  const writer = frameWriter<number>(write);
  for (let i = 0; i < 100; i++) writer.schedule(i);
  expect(write).not.toHaveBeenCalled();
  expect(frames).toHaveLength(1);
  frames[0](16);
  expect(write).toHaveBeenCalledWith(99);
  writer.schedule(101);
  frames[1](32);
  expect(write).toHaveBeenLastCalledWith(101);
});

it('cancels a pending preview on release or leave even for frame ID zero', () => {
  const request = vi.fn(() => 0);
  const cancel = vi.fn();
  vi.stubGlobal('requestAnimationFrame', request);
  vi.stubGlobal('cancelAnimationFrame', cancel);
  const writer = frameWriter<number>(vi.fn());
  writer.schedule(123);
  writer.cancel();
  writer.cancel();
  expect(cancel).toHaveBeenCalledTimes(1);
  expect(cancel).toHaveBeenCalledWith(0);
  writer.schedule(456);
  expect(request).toHaveBeenCalledTimes(2);
});
