import { describe, expect, it } from 'vitest';
import { isPointOnAnchorPad, nextPendingViaLayer, pickRouteStart, resolvePendingViaEndpoint, restoredRouteLayer, routeAnchorKey, routeLegFinishes, routeStartPlan, startsOnPlatedPad } from './usePcbRouteInteraction';
import type { NetAnchor } from '../usePcbConnectivityGeometry';
import type { PcbSegment, PcbVia } from '../types';

describe('interactive-route via undo', () => {
  it('uses the server-restored inner layer instead of cycling from the active layer', () => {
    // On a four-layer board a second V while active on In2 must return to In1,
    // not advance from In2 to B.Cu.
    expect(restoredRouteLayer('in1_copper')).toBe('in1_copper');
    expect(restoredRouteLayer('back_copper')).toBe('back_copper');
    expect(restoredRouteLayer('silkscreen')).toBeNull();
  });
});

const pad = (x: number, y: number): NetAnchor => ({
  key: 'r1:1', netName: 'SIG', componentId: 'r1', pinNumber: '1', x, y, padW: 8, padH: 8, side: 'front',
});

describe('through-hole layer changes', () => {
  it('recognizes only same-net plated physical pads under the route start', () => {
    const through={...pad(10,20),plated:true};
    expect(startsOnPlatedPad({x:10,y:20},'SIG',through)).toBe(true);
    expect(startsOnPlatedPad({x:13,y:20},'SIG',through)).toBe(true);
    expect(startsOnPlatedPad({x:15,y:20},'SIG',through)).toBe(false);
    expect(startsOnPlatedPad({x:10,y:20},'OTHER',through)).toBe(false);
    expect(startsOnPlatedPad({x:10,y:20},'SIG',pad(10,20))).toBe(false);
    expect(startsOnPlatedPad({x:10,y:20},'SIG',null)).toBe(false);
  });
});
const trace = (id: string, layer: PcbSegment['layer'], x1: number, y1: number, x2: number, y2: number): PcbSegment => ({
  id, layer, width: 2, netName: 'SIG', x1, y1, x2, y2,
});
const via = (id: string, x: number, y: number): PcbVia => ({ id, x, y, diameter: 6, drill: 3, netName: 'SIG' });

describe('interactive-route start target', () => {
  // A leg ending in open board, then another leg: the vertex at (60, 20) and
  // the open end at (60, 50) are not pads.
  const routed = [
    trace('trace-1', 'front_copper', 10, 20, 60, 20),
    trace('trace-2', 'front_copper', 60, 20, 60, 50),
  ];

  it('starts from a trace vertex between segments, not from the nearest pad', () => {
    // The pad 12 units away is inside the 14-unit pad anchor radius; a click
    // on the vertex itself used to start from that pad instead.
    const target = pickRouteStart({
      point: { x: 60.5, y: 20 }, anchor: pad(60, 32), vias: [], traces: routed, activeLayer: 'front_copper', slack: 1,
    });
    expect(target?.kind).toBe('trace_end');
    const plan = routeStartPlan(target!, 'front_copper');
    expect(plan.start).toEqual({ x: 60, y: 20 });
    expect(plan.netName).toBe('SIG');
    expect(plan.layer).toBe('front_copper');
    expect(plan.continuation?.trace_id).toMatch(/^trace-[12]$/);
    expect(plan.startViaId).toBeNull();
    expect(plan.startIsAnchor).toBe(false);
  });

  it('starts from an open trace end on that trace\'s own layer', () => {
    const backTrace = [trace('trace-9', 'back_copper', 0, 0, 0, 40)];
    const target = pickRouteStart({
      point: { x: 0.8, y: 40.4 }, anchor: null, vias: [], traces: backTrace, activeLayer: 'front_copper', slack: 1,
    });
    const plan = routeStartPlan(target!, 'front_copper');
    expect(plan.layer).toBe('back_copper');
    expect(plan.continuation).toEqual({ trace_id: 'trace-9', endpoint: 'end' });
    expect(plan.start).toEqual({ x: 0, y: 40 });
  });

  it('prefers a trace end on the active layer at a shared vertex', () => {
    const stacked = [
      trace('trace-f', 'front_copper', 0, 0, 30, 0),
      trace('trace-b', 'back_copper', 30, 0, 30, 30),
    ];
    const target = pickRouteStart({
      point: { x: 30, y: 0 }, anchor: null, vias: [], traces: stacked, activeLayer: 'back_copper', slack: 1,
    });
    expect(target).toMatchObject({ kind: 'trace_end', trace: { id: 'trace-b' }, endpoint: 'start' });
  });

  it('starts from a provisionally placed via on the active layer', () => {
    // A via on its own, plus a trace ending on it: the via wins, so the route
    // may leave on any layer instead of being locked to the trace's layer.
    const target = pickRouteStart({
      point: { x: 81, y: 41 },
      anchor: pad(80, 52),
      vias: [via('via-3', 80, 40)],
      traces: [trace('trace-5', 'front_copper', 40, 40, 80, 40)],
      activeLayer: 'in1_copper',
      slack: 1,
    });
    expect(target?.kind).toBe('via');
    const plan = routeStartPlan(target!, 'in1_copper');
    expect(plan).toMatchObject({
      start: { x: 80, y: 40 }, layer: 'in1_copper', netName: 'SIG', startViaId: 'via-3', continuation: null, sourceAnchor: null,
    });
  });

  it('still starts from a pad that a fanout trace begins at', () => {
    const target = pickRouteStart({
      point: { x: 10, y: 20 }, anchor: pad(10, 20), vias: [], traces: routed, activeLayer: 'front_copper', slack: 1,
    });
    expect(target?.kind).toBe('pad');
    expect(routeStartPlan(target!, 'front_copper').startIsAnchor).toBe(true);
  });

  it('ignores netless copper and clicks away from any end', () => {
    expect(pickRouteStart({
      point: { x: 35, y: 20 }, anchor: null, vias: [{ ...via('via-x', 80, 40), netName: undefined }], traces: routed,
      activeLayer: 'front_copper', slack: 1,
    })).toBeNull();
    expect(pickRouteStart({
      point: { x: 80, y: 40 }, anchor: null, vias: [{ ...via('via-x', 80, 40), netName: undefined }], traces: [],
      activeLayer: 'front_copper', slack: 1,
    })).toBeNull();
  });
});

describe('interactive-route leg end', () => {
  it('finishes the route once a leg joins its own copper, like KiCad', () => {
    expect(routeLegFinishes({ completed: false, end_connected: true })).toBe(true);
    expect(routeLegFinishes({ completed: true })).toBe(true);
    // A free-space end, or a pad of a net still being wired, carries on.
    expect(routeLegFinishes({ completed: false, end_connected: false })).toBe(false);
    expect(routeLegFinishes({ completed: false })).toBe(false);
  });
});

describe('multi-pad same-pin route anchor keys', () => {
  it('distinguishes separate physical pads sharing one component pin and matches backend anchors', () => {
    const padLeft: NetAnchor = {
      key: '/top/c/sw4:1',
      netName: 'BTN2',
      componentId: 'sw4',
      componentPath: '/top/c/sw4',
      pinNumber: '1',
      x: 185.25,
      y: 315.25,
      padW: 10.5,
      padH: 6.5,
      side: 'front',
    };
    const padRight: NetAnchor = { ...padLeft, x: 226.75, y: 315.25 };
    const planLeft = routeStartPlan({ kind: 'pad', anchor: padLeft }, 'front_copper');
    const planRight = routeStartPlan({ kind: 'pad', anchor: padRight }, 'front_copper');

    expect(routeAnchorKey(padLeft)).not.toBe(routeAnchorKey(padRight));
    expect(planLeft.anchorKey).not.toBe(planRight.anchorKey);
    expect(routeAnchorKey(padRight)).toBe(routeAnchorKey({
      component_id: 'sw4',
      component_path: '/top/c/sw4',
      pin: '1',
      net_name: 'BTN2',
      x: 226.75,
      y: 315.25,
    }));
  });
});

describe('isPointOnAnchorPad', () => {
  it('detects clicks on the actual pad rectangle while leaving adjacent gap space free', () => {
    const r7Pin1: NetAnchor = {
      key: '/top/c/r7:1',
      netName: 'PIN_20_BOOT1',
      componentId: 'r7',
      componentPath: '/top/c/r7',
      pinNumber: '1',
      x: 357.75,
      y: 128,
      padW: 8,
      padH: 9.5,
      side: 'front',
    };
    expect(isPointOnAnchorPad({ x: 357.75, y: 128 }, r7Pin1)).toBe(true);
    expect(isPointOnAnchorPad({ x: 362.5, y: 128 }, r7Pin1)).toBe(true);
    expect(isPointOnAnchorPad({ x: 366, y: 128 }, r7Pin1)).toBe(false);

    const rotatedPad: NetAnchor = {
      ...r7Pin1,
      x: 100,
      y: 200,
      padW: 14,
      padH: 4,
      angle: 90,
    };
    expect(isPointOnAnchorPad({ x: 100, y: 207 }, rotatedPad)).toBe(true);
    expect(isPointOnAnchorPad({ x: 105, y: 200 }, rotatedPad)).toBe(false);
  });
});

describe('pending via placement helpers', () => {
  it('cycles through stackup layers and wraps back to null to cancel', () => {
    expect(nextPendingViaLayer('front_copper', null, 2)).toBe('back_copper');
    expect(nextPendingViaLayer('front_copper', 'back_copper', 2)).toBeNull();

    expect(nextPendingViaLayer('front_copper', null, 4)).toBe('in1_copper');
    expect(nextPendingViaLayer('front_copper', 'in1_copper', 4)).toBe('in2_copper');
    expect(nextPendingViaLayer('front_copper', 'in2_copper', 4)).toBe('back_copper');
    expect(nextPendingViaLayer('front_copper', 'back_copper', 4)).toBeNull();
  });

  it('places pending via at the end of preview segments or falls back to pendingStart', () => {
    expect(resolvePendingViaEndpoint([], { x: 10, y: 20 })).toEqual({ x: 10, y: 20 });
    expect(resolvePendingViaEndpoint([
      { x1: 10, y1: 20, x2: 25, y2: 20 },
      { x1: 25, y1: 20, x2: 35, y2: 30 },
    ], { x: 10, y: 20 })).toEqual({ x: 35, y: 30 });
    expect(resolvePendingViaEndpoint([], null)).toBeNull();
  });
});
