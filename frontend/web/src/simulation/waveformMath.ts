/// Axis and decimation math for the waveform viewer, kept pure for tests.

/// 1-2-5 ticks covering [min, max].
export function niceTicks(min: number, max: number, target = 5): number[] {
  if (!Number.isFinite(min) || !Number.isFinite(max)) return [];
  if (min === max) {
    const pad = Math.abs(min) > 0 ? Math.abs(min) * 0.1 : 1;
    min -= pad;
    max += pad;
  }
  const raw = (max - min) / Math.max(1, target);
  const power = 10 ** Math.floor(Math.log10(raw));
  // 5 × 1e-6 is 4.999…e-6 in binary; compare with a relative tolerance.
  const step = [1, 2, 5, 10].map((m) => m * power).find((s) => s >= raw * (1 - 1e-9)) ?? 10 * power;
  const ticks: number[] = [];
  for (let value = Math.ceil(min / step) * step; value <= max + step * 1e-9; value += step) {
    ticks.push(Math.abs(value) < step * 1e-9 ? 0 : Number(value.toPrecision(12)));
  }
  return ticks;
}

export function decadeTicks(min: number, max: number): number[] {
  if (!(min > 0) || !(max > 0)) return [];
  const ticks: number[] = [];
  for (let e = Math.ceil(Math.log10(min) - 1e-9); e <= Math.floor(Math.log10(max) + 1e-9); e++) ticks.push(10 ** e);
  return ticks;
}

/// Y range with a little headroom; a flat trace still gets a visible band.
export function paddedRange(values: number[][]): [number, number] {
  let min = Infinity;
  let max = -Infinity;
  for (const series of values) {
    for (const v of series) {
      if (!Number.isFinite(v)) continue;
      if (v < min) min = v;
      if (v > max) max = v;
    }
  }
  if (!Number.isFinite(min)) return [0, 1];
  if (min === max) {
    const pad = Math.abs(min) > 0 ? Math.abs(min) * 0.1 : 1;
    return [min - pad, max + pad];
  }
  const pad = (max - min) * 0.06;
  return [min - pad, max + pad];
}

/// Min/max decimation into `buckets` x-buckets: keeps every peak a pixel
/// column contains, so a 100k-point transient draws as fast as a 1k one
/// without hiding spikes.
export function decimate(xs: number[], ys: number[], buckets: number): number[] {
  const n = Math.min(xs.length, ys.length);
  if (n <= buckets * 2) return Array.from({ length: n }, (_, i) => i);
  const indices: number[] = [];
  const size = n / buckets;
  for (let b = 0; b < buckets; b++) {
    const start = Math.floor(b * size);
    const end = Math.min(n, Math.floor((b + 1) * size));
    if (start >= end) continue;
    let lo = start;
    let hi = start;
    for (let i = start; i < end; i++) {
      if (ys[i] < ys[lo]) lo = i;
      if (ys[i] > ys[hi]) hi = i;
    }
    if (lo === hi) indices.push(lo);
    else indices.push(Math.min(lo, hi), Math.max(lo, hi));
  }
  if (indices[indices.length - 1] !== n - 1) indices.push(n - 1);
  return indices;
}

/// Index of the sample nearest to x in an ascending (or log) axis.
export function nearestIndex(xs: number[], x: number): number {
  let lo = 0;
  let hi = xs.length - 1;
  if (hi < 0) return -1;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (xs[mid] <= x) lo = mid;
    else hi = mid;
  }
  return Math.abs(xs[lo] - x) <= Math.abs(xs[hi] - x) ? lo : hi;
}
