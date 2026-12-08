import { describe, expect, it } from 'vitest';
import { connectedCopper, type CopperPad } from './connectedCopper';
import type { PcbSegment, PcbVia } from '../types';

const t = (id: string, x1: number, y1: number, x2: number, y2: number, netName = 'A', layer = 'front_copper'): PcbSegment =>
  ({ id, layer: layer as PcbSegment['layer'], width: 2, netName, x1, y1, x2, y2 });
const pad = (x: number, y: number, side = 'front', plated = false): CopperPad => ({ x, y, w: 6, h: 6, side, plated });
const sorted = (ids: string[]) => [...ids].sort();

describe('connectedCopper', () => {
  // pad P1 (0,0) — a — b — pad P2 (40,0) — c — pad P3 (80,0)
  const traces = [t('a', 0, 0, 20, 0), t('b', 20, 0, 40, 0), t('c', 40, 0, 80, 0)];
  const pads = [pad(0, 0), pad(40, 0), pad(80, 0)];

  it('selects the copper between two pads and stops at them', () => {
    const run = connectedCopper({ traceIds: ['a'], viaIds: [] }, traces, [], pads, 'run');
    expect(sorted(run.traceIds)).toEqual(['a', 'b']);
  });

  it('takes the pad-entry stub that lies inside the pad, and stops there', () => {
    // pad at (0,0) is 6 wide: `stub` runs from its centre to just inside its edge.
    const withStub = [t('stub', 0, 0, 2, 0), t('a', 2, 0, 20, 0), t('b', 20, 0, 40, 0), t('other', 0, 0, 0, -20)];
    const run = connectedCopper({ traceIds: ['b'], viaIds: [] }, withStub, [], [pad(0, 0), pad(40, 0)], 'run');
    expect(sorted(run.traceIds)).toEqual(['a', 'b', 'stub']);
  });

  it('takes the whole net on the second press', () => {
    const other = t('x', 0, 50, 10, 50, 'B');
    const net = connectedCopper({ traceIds: ['a'], viaIds: [] }, [...traces, other], [], pads, 'net');
    expect(sorted(net.traceIds)).toEqual(['a', 'b', 'c']);
  });

  it('follows a via to the other layer, and a T onto a track side', () => {
    const via: PcbVia = { id: 'v', x: 20, y: 20, diameter: 6, netName: 'A' };
    const run = connectedCopper(
      { traceIds: ['a'], viaIds: [] },
      [
        t('a', 0, 0, 30, 0),
        t('tee', 15, 0, 20, 20), // ends on the side of `a`
        t('back', 20, 20, 50, 20, 'A', 'back_copper'),
        t('foreignLayerCross', 15, 0, 15, -20, 'A', 'back_copper'),
      ],
      [via],
      [pad(0, 0)],
      'run',
    );
    expect(sorted(run.traceIds)).toEqual(['a', 'back', 'tee']);
    expect(run.viaIds).toEqual(['v']);
  });

  it('starts from a selected via', () => {
    const via: PcbVia = { id: 'v', x: 20, y: 0, diameter: 6 };
    const run = connectedCopper({ traceIds: [], viaIds: ['v'] }, traces, [via], pads, 'run');
    expect(sorted(run.traceIds)).toEqual(['a', 'b']);
  });
});
