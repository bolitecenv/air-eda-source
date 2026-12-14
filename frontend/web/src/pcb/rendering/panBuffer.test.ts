import { expect, it } from 'vitest';
import { panArea, panBuffer } from './panBuffer';
import { topViaTargets } from './viaLabels';

it('reuses the same projection for nearby pans and refreshes on zoom', () => {
  const size = panBuffer(1200, 800, 2);
  const v = { x: -4, y: 7, width: 120, height: 80 };
  const first = panArea(v, size);
  expect(panArea({ ...v, x: 1 }, size, first)).toBe(first);
  expect(panArea({ ...v, width: 60, height: 40 }, size, first)).not.toBe(first);
  const right = panArea({ ...v, x: 10 }, size, first);
  expect(right).not.toBe(first);
  expect(panArea({ ...v, x: 24 }, size, right)).toBe(right);
});

it('covers the entire view across direction changes with capped textures', () => {
  for (const [w,h,dpr] of [[1200,800,2], [4000,2400,2], [900,1600,1.25], [3900,800,1]]) {
    const size = panBuffer(w,h,dpr);
    expect(Math.max(size.w + size.dx, size.h + size.dy)).toBeLessThanOrEqual(4096);
    expect((size.w + size.dx)*(size.h + size.dy)).toBeLessThanOrEqual(8_000_000);
    let area;
    for (const x of [0, 3, 30, -4, -38, -90, 1000]) {
      const v = { x, y: -x*2, width: 100, height: 100*h/w };
      area = panArea(v, size, area);
      expect(area.x).toBeLessThanOrEqual(v.x);
      expect(area.y).toBeLessThanOrEqual(v.y);
      expect(area.x + area.width).toBeGreaterThanOrEqual(v.x + v.width - 1e-9);
      expect(area.y + area.height).toBeGreaterThanOrEqual(v.y + v.height - 1e-9);
    }
  }
});

it('keeps the exposed outer via, topmost tooltip and nearby targets', () => {
  const vias = [8,4,6,6,3].map((diameter, i) => ({
    via: { id: String(i), x: i === 4 ? 0.1 : 0, y: 2, diameter },
  }));
  expect(topViaTargets(vias)).toEqual(new Set(['0','3','4']));
});
