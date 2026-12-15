import { expect, it } from 'vitest';
import { STRIDE, traceInstances, viaInstances } from './copperInstances';
import { layerColor } from '../pcbHelpers';

it('packs one record per native arc, retaining sweep, width, layer color and draw order', () => {
  const t = { id: 'T', x1: 1, y1: 2, x2: 3, y2: 4, width: 0.5, layer: 'front_copper' as const };
  const data = traceInstances([{ ...t, bulge: -2 }, { ...t, layer: 'back_copper', bulge: 0.25 }, t]);
  expect(data.length).toBe(3 * STRIDE);
  expect([...data.slice(0, 6)]).toEqual([1, 2, 3, 4, 0.25, -2]);
  expect(data[STRIDE + 5]).toBe(0.25);
  expect(data[2 * STRIDE + 5]).toBe(0);
  expect(data[8]).toBe(parseInt(layerColor('front_copper').slice(1), 16));
  expect(data[STRIDE + 8]).toBe(parseInt(layerColor('back_copper').slice(1), 16));
});

it('preserves the stack order, landing colors, dimming and non-scaling through ring', () => {
  const via = { id: 'v', x: 12, y: 20, diameter: 6, drill: 2 };
  const stack = { kind: 'micro' as const, start_layer: 'front_copper', end_layer: 'in1_copper' };
  const data = viaInstances([{ via: { ...via, stack }, onLayer: false }, { via, onLayer: true }], 0.3);
  expect(data.length).toBe(2 * STRIDE);
  expect([...data.slice(0, 7)]).toEqual([12, 20, 12, 20, 3, 0, 1]);
  expect(data[8]).toBe(parseInt(layerColor('front_copper').slice(1), 16));
  expect(data[9]).toBe(parseInt(layerColor('in1_copper').slice(1), 16));
  expect(data[11]).toBeCloseTo(0.3);
  expect(data[STRIDE + 7]).toBe(-1);
  expect(data[STRIDE + 11]).toBe(1);
});

it('dims other copper layers without changing geometry, color or visibility', () => {
  const t = { id: 't', x1: 1, y1: 2, x2: 3, y2: 4, width: 2, layer: 'front_copper' as const };
  const traces = [t, { ...t, id: 'b', layer: 'back_copper' as const, bulge: 0.5 }];
  const focused = traceInstances(traces, 'back_copper');
  const normal = traceInstances(traces);
  expect(focused[11]).toBeCloseTo(0.16);
  expect(normal[11]).toBe(1);
  focused[11] = 1;
  expect(focused).toEqual(normal);
});
