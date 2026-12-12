import { describe, expect, it } from 'vitest';
import { connectedCopper, findUnconnectedCopper, type CopperPad, type CopperPadWithNet } from './connectedCopper';
import type { PcbSegment, PcbVia } from '../types';

const t = (id: string, x1: number, y1: number, x2: number, y2: number, netName = 'A', layer = 'front_copper'): PcbSegment =>
  ({ id, layer: layer as PcbSegment['layer'], width: 2, netName, x1, y1, x2, y2 });
const pad = (x: number, y: number, side = 'front', plated = false): CopperPad => ({ x, y, w: 6, h: 6, side, plated });
const netPad = (x: number, y: number, net: string, side = 'front', plated = false): CopperPadWithNet => ({ x, y, w: 6, h: 6, side, plated, net });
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

describe('findUnconnectedCopper', () => {
  it('prunes broken multi-segment + via chains while keeping completed routes', () => {
    const vias: PcbVia[] = [
      { id: 'v-dead', x: 40, y: 20, diameter: 6, netName: 'A' },
      { id: 'v-live', x: 100, y: 100, diameter: 6, netName: 'B' },
    ];
    const traces = [
      // Broken chain left behind after middle segment was deleted: pad (0,0) -> (20,0) -> (40,0) -> (40,20) [v-dead] -> back (60,20)
      t('stub1', 0, 0, 20, 0, 'A'),
      t('stub2', 20, 0, 40, 0, 'A'),
      t('stub3', 40, 0, 40, 20, 'A'),
      t('stubBack', 40, 20, 60, 20, 'A', 'back_copper'),
      // Complete route on net B: pad (80,100) -> v-live (100,100) -> back -> pad (140,100)
      t('okFront', 80, 100, 100, 100, 'B'),
      t('okBack', 100, 100, 140, 100, 'B', 'back_copper'),
    ];
    const pads = [netPad(0, 0, 'A'), netPad(80, 100, 'B'), netPad(140, 100, 'B', 'back')];
    const result = findUnconnectedCopper(traces, vias, pads);
    expect(sorted(result.traceIds)).toEqual(['stub1', 'stub2', 'stub3', 'stubBack']);
    expect(result.viaIds).toEqual(['v-dead']);
  });

  it('prunes leftover copper when a part is moved away from its old pads', () => {
    const traces = [t('old1', 0, 0, 30, 0, 'SIG'), t('old2', 30, 0, 30, 30, 'SIG')];
    // Part was moved so its pad is now at (200, 200), leaving old1/old2 stranded (pad at (30,30) only touches one end).
    const pads = [netPad(200, 200, 'SIG'), netPad(30, 30, 'SIG')];
    const result = findUnconnectedCopper(traces, [], pads);
    expect(sorted(result.traceIds)).toEqual(['old1', 'old2']);
  });

  it('prunes a dangling T-stub while preserving a T-junction trunk connecting two pads', () => {
    const traces = [
      t('trunk', 0, 0, 40, 0, 'SIG'),
      t('teeOk', 20, 0, 20, 40, 'SIG'),
      t('teeStub', 10, 0, 10, -20, 'SIG'),
    ];
    const pads = [netPad(0, 0, 'SIG'), netPad(20, 40, 'SIG')];
    const result = findUnconnectedCopper(traces, [], pads);
    expect(result.traceIds).toEqual(['teeStub']);
  });

  it('preserves SMD pad escapes into a matching copper pour, and prunes them when moved away', () => {
    const gndZone = { layer: 'back_copper', netName: 'GND', outline: [[0, 0], [100, 0], [100, 100], [0, 100]] as [number, number][] };
    const via: PcbVia = { id: 'gnd-via', x: 30, y: 20, diameter: 6, netName: 'GND' };
    const escapeTrace = [t('esc', 10, 20, 30, 20, 'GND')];

    expect(findUnconnectedCopper(escapeTrace, [via], [netPad(10, 20, 'GND')], [gndZone])).toEqual({ traceIds: [], viaIds: [] });

    // Move pad away so esc+via no longer connect to any pad
    const movedAway = findUnconnectedCopper(escapeTrace, [via], [netPad(90, 90, 'GND')], [gndZone]);
    expect(movedAway.traceIds).toEqual(['esc']);
    expect(movedAway.viaIds).toEqual(['gnd-via']);
  });

  it('removes floating loops and single-pad loops, and skips pruning until pads load', () => {
    const floatingLoop = [
      t('l1', 10, 10, 30, 10, 'SIG'),
      t('l2', 30, 10, 30, 30, 'SIG'),
      t('l3', 30, 30, 10, 10, 'SIG'),
    ];
    expect(findUnconnectedCopper(floatingLoop, [], [netPad(10, 10, 'SIG')]).traceIds).toHaveLength(3);
    expect(findUnconnectedCopper(floatingLoop, [], [], [], true)).toEqual({ traceIds: [], viaIds: [] });
  });
});
