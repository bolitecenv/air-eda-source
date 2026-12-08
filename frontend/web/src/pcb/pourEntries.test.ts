import { describe, expect, it } from 'vitest';
import { livePourEntries, pourEntryTitle, type RenderPourEntry } from './pourEntries';
import type { PcbLayerId, PcbSegment } from './types';

const entry: RenderPourEntry = {
  trace_id: 'dfm1106-vin-lane', x: 241.95, y: 174.25, net: 'VIN', layer: 'back_copper', zone_ids: ['zone-vin-b'],
};
const trace: PcbSegment = {
  id: 'dfm1106-vin-lane', layer: 'back_copper', width: 6, netName: 'VIN', x1: 200, y1: 174.25, x2: 241.95, y2: 174.25,
};
const visible = new Set<PcbLayerId>(['front_copper', 'back_copper']);

describe('livePourEntries', () => {
  it('keeps an entry at either end of its trace and carries the trace width', () => {
    expect(livePourEntries([entry], [trace], visible)).toEqual([{ ...entry, width: 6 }]);
    const reversed = { ...trace, x1: trace.x2, y1: trace.y2, x2: trace.x1, y2: trace.y1 };
    expect(livePourEntries([entry], [reversed], visible)).toHaveLength(1);
  });

  it('drops a marker whose trace end has moved, changed layer or been deleted', () => {
    expect(livePourEntries([entry], [{ ...trace, x2: 250 }], visible)).toEqual([]);
    expect(livePourEntries([entry], [{ ...trace, layer: 'front_copper' }], visible)).toEqual([]);
    expect(livePourEntries([entry], [], visible)).toEqual([]);
  });

  it('hides markers on a hidden layer', () => {
    expect(livePourEntries([entry], [trace], new Set<PcbLayerId>(['front_copper']))).toEqual([]);
  });

  it('names the pour net, layer and zone in the tooltip', () => {
    expect(pourEntryTitle(entry, 'B.Cu')).toBe('VIN ベタ接続 · B.Cu (zone-vin-b) — trace dfm1106-vin-lane');
  });
});
