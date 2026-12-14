import { describe, expect, it } from 'vitest';
import { canConnectedDragTraces, connectedTraceDrag, connectedTraceGroupDrag, hasInteriorContacts, pickDragEndpoint, pickRouteDragTrace, pickSelectedSegmentEndpoint, resolveMoveTraceDragGroup } from './dragConnectedTrace';
import { collectSelectedSegmentEndpoints } from './usePcbSelectionDetails';
import { padSupportsCopperLayer, type PcbSegment } from './types';

const trace: PcbSegment = {id:'t',layer:'front_copper',netName:'N',width:2,x1:0,y1:0,x2:100,y2:0};
describe('connected trace dragging', () => {
  it('picks short traces and endpoints and prefers the closest visible track', () => {
    const short:PcbSegment={...trace,id:'short',x1:0,x2:2};
    const other:PcbSegment={...short,id:'other',layer:'back_copper',y1:4,y2:4};
    expect(pickRouteDragTrace([short,other],new Set(['front_copper','back_copper']),'front_copper',1,0,0.25)?.id).toBe('short');
    expect(pickRouteDragTrace([short,other],new Set(['front_copper','back_copper']),'front_copper',1,4,0.25)?.id).toBe('other');
    expect(pickRouteDragTrace([short,other],new Set(['front_copper']),'front_copper',1,4,0.25)).toBeUndefined();
  });
  it('uses a screen-sized endpoint target while keeping the centre draggable', () => {
    expect(pickDragEndpoint(trace,7,0,1)).toBe('start');
    expect(pickDragEndpoint(trace,93,0,1)).toBe('end');
    expect(pickDragEndpoint(trace,11,0,1)).toBeUndefined();
    expect(pickDragEndpoint(trace,4,0,0.5)).toBe('start');
    expect(pickRouteDragTrace([trace],new Set(['front_copper']),'front_copper',-7,0,1)?.id).toBe('t');
    const short:PcbSegment={...trace,x2:10};
    expect(pickDragEndpoint(short,3,0,1)).toBe('start');
    expect(pickDragEndpoint(short,5,0,1)).toBeUndefined();
    expect(pickDragEndpoint(short,7,0,1)).toBe('end');
  });
  it('moves sideways while retaining both original endpoints', () => {
    const [a,b,c] = connectedTraceDrag(trace, {x:20,y:10});
    expect([a.x1,a.y1,a.x2,a.y2]).toEqual([0,0,0,10]);
    expect([b.x1,b.y1,b.x2,b.y2]).toEqual([0,10,100,10]);
    expect([c.x1,c.y1,c.x2,c.y2]).toEqual([100,10,100,0]);
    expect(connectedTraceDrag(trace,{x:5,y:0})).toEqual([]);
  });
  it('rejects interior branches and vias but permits a joint at an endpoint', () => {
    const branch: PcbSegment = {...trace,id:'branch',x1:50,y1:0,x2:50,y2:30};
    const joint: PcbSegment = {...branch,x1:100,x2:100};
    expect(hasInteriorContacts(trace,[trace,branch],[],[])).toBe(true);
    expect(hasInteriorContacts(trace,[trace,joint],[],[])).toBe(false);
    expect(hasInteriorContacts(trace,[trace],[{id:'v',x:50,y:0,diameter:6,netName:'N'}],[])).toBe(true);
  });
  it('allows the short overlapping escape segments present at a track endpoint', () => {
    const vertical: PcbSegment={...trace,id:'trace-25',netName:'+5V',x1:522.65,y1:412.5,x2:522.65,y2:475};
    const stub: PcbSegment={...vertical,id:'trace-26',x1:522.65,y1:475,x2:522.5,y2:474.75};
    const next: PcbSegment={...vertical,id:'trace-27',x1:522.5,y1:474.75,x2:541.5,y2:493.75};
    expect(hasInteriorContacts(vertical,[vertical,stub,next],[],[])).toBe(false);
    const realBranch: PcbSegment={...vertical,id:'branch',x1:522.65,y1:450,x2:550,y2:450};
    expect(hasInteriorContacts(vertical,[vertical,stub,next,realBranch],[],[])).toBe(true);
  });
  it('moves parallel nets together without changing their pitch', () => {
    const second: PcbSegment = {...trace,id:'t2',netName:'M',y1:20,y2:20};
    const pieces=connectedTraceGroupDrag(trace,[trace,second],{x:0,y:10},[trace,second],[],[]);
    expect(pieces).toHaveLength(6);
    expect(pieces[0].y1).toBe(10);
    expect(pieces[1].y1).toBe(30);
    expect(pieces.filter(p=>p.netName==='N')).toHaveLength(3);
    expect(pieces.filter(p=>p.netName==='M')).toHaveLength(3);
  });
  it('moves a shared bend once and only reconnects the outer endpoints', () => {
    const bend: PcbSegment = {...trace,id:'t2',x1:100,y1:0,x2:100,y2:50};
    const pieces=connectedTraceGroupDrag(trace,[trace,bend],{x:0,y:10},[trace,bend],[],[]);
    expect(pieces).toHaveLength(4);
    expect([pieces[0].x2,pieces[0].y2]).toEqual([pieces[1].x1,pieces[1].y1]);
  });
});

describe('collectSelectedSegmentEndpoints', () => {
  it('shows deduplicated endpoint and corner handles for multi-selected traces in move mode only', () => {
    const seg1: PcbSegment = { id: 'ar-USB_CC1-673', layer: 'front_copper', netName: 'USB_CC1', width: 1.6, x1: 90.05, y1: 181.6, x2: 71.85, y2: 181.6 };
    const seg2: PcbSegment = { id: 'ar-USB_CC1-675', layer: 'front_copper', netName: 'USB_CC1', width: 1.6, x1: 71.75, y1: 181.5, x2: 77.75, y2: 175.5 };
    const selectedItems = [{ kind: 'trace' as const, id: seg1.id }, { kind: 'trace' as const, id: seg2.id }];

    const handles = collectSelectedSegmentEndpoints('move', null, selectedItems, [seg1, seg2], []);
    expect(handles).toHaveLength(3);
    expect(handles).toEqual([
      { kind: 'trace', id: seg1.id, endpoint: 'start', x: 90.05, y: 181.6 },
      { kind: 'trace', id: seg1.id, endpoint: 'end', x: 71.85, y: 181.6 },
      { kind: 'trace', id: seg2.id, endpoint: 'end', x: 77.75, y: 175.5 },
    ]);
    expect(collectSelectedSegmentEndpoints('route', null, selectedItems, [seg1, seg2], [])).toEqual([]);
  });

  it('produces both start and end handles for a short single-selected trace', () => {
    const short: PcbSegment = { ...trace, id: 'short-1', x1: 10, y1: 20, x2: 12, y2: 20 };
    const handles = collectSelectedSegmentEndpoints('move', { kind: 'trace', id: 'short-1' }, [{ kind: 'trace', id: 'short-1' }], [short], []);
    expect(handles).toEqual([
      { kind: 'trace', id: 'short-1', endpoint: 'start', x: 10, y: 20 },
      { kind: 'trace', id: 'short-1', endpoint: 'end', x: 12, y: 20 },
    ]);
  });
});

describe('padSupportsCopperLayer', () => {
  it('matches front/back SMD and plated through-hole rules across outer and inner layers', () => {
    expect(padSupportsCopperLayer({ side: 'front', plated: false }, 'front_copper')).toBe(true);
    expect(padSupportsCopperLayer({ side: 'front', plated: false }, 'back_copper')).toBe(false);
    expect(padSupportsCopperLayer({ side: 'front', plated: false }, 'in1_copper')).toBe(false);
    expect(padSupportsCopperLayer({ side: 'back', plated: false }, 'back_copper')).toBe(true);
    expect(padSupportsCopperLayer({ side: 'back', plated: false }, 'in1_copper')).toBe(false);
    expect(padSupportsCopperLayer({ side: 'front', plated: true }, 'in1_copper')).toBe(true);
    expect(padSupportsCopperLayer({ side: 'front', plated: true }, 'back_copper')).toBe(true);
  });
});

describe('canConnectedDragTraces', () => {
  it('validates whether traces qualify for connected Move-mode sliding', () => {
    const parallel: PcbSegment = { ...trace, id: 't2', netName: 'M', y1: 10, y2: 10 };
    const perp: PcbSegment = { ...trace, id: 't3', x1: 0, y1: 0, x2: 0, y2: 50 };
    const back: PcbSegment = { ...parallel, id: 't4', layer: 'back_copper' };
    const netless: PcbSegment = { ...trace, id: 't5', netName: undefined };
    const silk: PcbSegment = { ...trace, id: 't6', layer: 'silkscreen' };

    expect(canConnectedDragTraces([])).toBe(false);
    expect(canConnectedDragTraces([trace])).toBe(true);
    expect(canConnectedDragTraces([trace, parallel])).toBe(true);
    expect(canConnectedDragTraces([trace, perp])).toBe(false);
    expect(canConnectedDragTraces([trace, back])).toBe(false);
    expect(canConnectedDragTraces([netless])).toBe(false);
    expect(canConnectedDragTraces([silk])).toBe(false);
  });
});

describe('resolveMoveTraceDragGroup', () => {
  const routed: PcbSegment = { ...trace, id: 't1', layer: 'front_copper', netName: 'BTN1' };
  const parallel: PcbSegment = { ...routed, id: 't2', netName: 'PIN_27', y1: 10, y2: 10 };
  const corner: PcbSegment = { ...routed, id: 't3', x1: 100, y1: 0, x2: 100, y2: 50 };

  it('uses connected drag for a single trace and ignores stale deleted selection IDs', () => {
    const liveIds = new Set(['t1']);
    const stalePlan = resolveMoveTraceDragGroup(
      routed,
      [{ kind: 'trace', id: 't1' }, { kind: 'part', id: 'deleted-part' }],
      [routed],
      (item) => liveIds.has(item.id),
    );
    expect(stalePlan).toEqual({
      mode: 'connected',
      group: [routed],
      selection: [{ kind: 'trace', id: 't1' }],
    });
  });

  it('narrows non-parallel traces-only selections (e.g. L-corners) to the picked trace', () => {
    const cornerPlan = resolveMoveTraceDragGroup(
      routed,
      [{ kind: 'trace', id: 't1' }, { kind: 'trace', id: 't3' }],
      [routed, corner],
      () => true,
    );
    expect(cornerPlan).toEqual({
      mode: 'connected',
      group: [routed],
      selection: [{ kind: 'trace', id: 't1' }],
    });
  });

  it('keeps parallel trace groups together and preserves rigid move only for mixed, netless, or non-copper', () => {
    expect(
      resolveMoveTraceDragGroup(
        routed,
        [{ kind: 'trace', id: 't1' }, { kind: 'trace', id: 't2' }],
        [routed, parallel],
        () => true,
      ),
    ).toEqual({
      mode: 'connected',
      group: [routed, parallel],
      selection: [{ kind: 'trace', id: 't1' }, { kind: 'trace', id: 't2' }],
    });

    expect(
      resolveMoveTraceDragGroup(
        routed,
        [{ kind: 'trace', id: 't1' }, { kind: 'part', id: 'U1' }],
        [routed],
        () => true,
      ),
    ).toEqual({ mode: 'rigid' });

    expect(resolveMoveTraceDragGroup({ ...routed, netName: undefined }, [], [routed], () => true)).toEqual({ mode: 'rigid' });
    expect(resolveMoveTraceDragGroup({ ...routed, layer: 'silkscreen' }, [], [routed], () => true)).toEqual({ mode: 'rigid' });
  });
});

describe('pickSelectedSegmentEndpoint', () => {
  it('picks start handle near R12.2 pad outward and slightly inward, while leaving the middle for sliding', () => {
    const seg: PcbSegment = {
      id: 'drag-trace-16',
      layer: 'front_copper',
      netName: 'BTN1',
      width: 1.6,
      x1: 271.7215,
      y1: 98.8031,
      x2: 271.7215,
      y2: 119.3727,
    };
    const handles = collectSelectedSegmentEndpoints(
      'move',
      { kind: 'trace', id: seg.id },
      [{ kind: 'trace', id: seg.id }],
      [seg],
      [],
    );

    // Outward side (toward R12.2 pad) within 10px at unitsPerPixel=0.25 -> radius=2.5 board units.
    expect(pickSelectedSegmentEndpoint(handles, [seg], [], 271.0, 97.0, 0.25)?.endpoint).toBe('start');
    // Slightly inward along the trace within pick radius.
    expect(pickSelectedSegmentEndpoint(handles, [seg], [], 271.7215, 100.5, 0.25)?.endpoint).toBe('start');
    // Middle of the segment stays free for connected trace sliding.
    expect(pickSelectedSegmentEndpoint(handles, [seg], [], 271.7215, 109.0, 0.25)).toBeNull();
    // Further away on the pad/part returns null.
    expect(pickSelectedSegmentEndpoint(handles, [seg], [], 268.0, 95.25, 0.25)).toBeNull();
  });

  it('picks endpoints on a short segment while leaving the exact middle free', () => {
    const shortSeg: PcbSegment = {
      id: 'short-1',
      layer: 'front_copper',
      netName: 'BTN1',
      width: 1.6,
      x1: 10,
      y1: 20,
      x2: 12,
      y2: 20,
    };
    const handles = collectSelectedSegmentEndpoints(
      'move',
      { kind: 'trace', id: shortSeg.id },
      [{ kind: 'trace', id: shortSeg.id }],
      [shortSeg],
      [],
    );

    // Outward side of start handle picks 'start'.
    expect(pickSelectedSegmentEndpoint(handles, [shortSeg], [], 8.8, 20, 0.2)?.endpoint).toBe('start');
    // Exact on end handle picks 'end'.
    expect(pickSelectedSegmentEndpoint(handles, [shortSeg], [], 12, 20, 0.2)?.endpoint).toBe('end');
    // Exact middle (x = 11) stays draggable as a segment.
    expect(pickSelectedSegmentEndpoint(handles, [shortSeg], [], 11, 20, 0.2)).toBeNull();
  });

  it('picks the closest handle across multiple selected segments', () => {
    const seg1: PcbSegment = { id: 'seg-1', layer: 'front_copper', netName: 'N', width: 1.6, x1: 0, y1: 0, x2: 20, y2: 0 };
    const seg2: PcbSegment = { id: 'seg-2', layer: 'front_copper', netName: 'N', width: 1.6, x1: 20, y1: 0, x2: 30, y2: 10 };
    const handles = collectSelectedSegmentEndpoints(
      'move',
      null,
      [{ kind: 'trace', id: 'seg-1' }, { kind: 'trace', id: 'seg-2' }],
      [seg1, seg2],
      [],
    );

    expect(pickSelectedSegmentEndpoint(handles, [seg1, seg2], [], 19.5, 0.4, 0.25)?.id).toBe('seg-1');
    expect(pickSelectedSegmentEndpoint(handles, [seg1, seg2], [], 29.8, 10.6, 0.25)?.id).toBe('seg-2');
    expect(pickSelectedSegmentEndpoint(handles, [seg1, seg2], [], 0.3, -0.5, 0.25)?.endpoint).toBe('start');
  });
});

it('picks the arc sweep and accepts the adjoining legs as a connected drag group', () => {
  const arc = {...trace,id:'arc',x1:100,x2:120,y2:20,bulge:Math.tan(Math.PI/8)};
  const exit = {...trace,id:'exit',x1:120,x2:120,y1:20,y2:50};
  expect(canConnectedDragTraces([trace,arc,exit])).toBe(true);
  expect(canConnectedDragTraces([arc,{...exit,netName:'other'}])).toBe(false);
  expect(pickRouteDragTrace([arc],new Set(['front_copper']),'front_copper',114.142,5.858,0.05)).toBe(arc);
  expect(pickRouteDragTrace([arc],new Set(['front_copper']),'front_copper',110,10,0.05)).toBeUndefined();
});
