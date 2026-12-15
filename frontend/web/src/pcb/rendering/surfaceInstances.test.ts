import { expect, it } from 'vitest';
import type { RenderPour } from '../types';
import { STRIDE } from './copperInstances';
import { ELLIPSE, preparePads, pourInstances, requiresSvgPour, TRIANGLE } from './surfaceInstances';

const plane: RenderPour = {
  id: 'p', layer: 'front_copper', net: 'GND', edgeClearance: 1,
  outline: [[0,0],[12,0],[12,10],[0,10],[0,0]], knockouts: [], spokes: [],
};

it('separates rectangular clipping, parity holes and unclipped spokes', () => {
  const { pours, data } = pourInstances([
    { ...plane, spokes: [{ x: 2, y: 2, w: 8, h: 1 }] },
    { ...plane, regions: [{ outline: plane.outline, holes: [[[1,1],[2,1],[2,2]]] }] },
  ], 'front_copper');
  expect(pours[0].bounds).toEqual([0,0,12,10]);
  expect(pours[0].end - pours[0].clippedEnd).toBe(1);
  expect(pours[1].first).toBe(pours[0].end);
  expect(pours[1].bounds).toBeUndefined();
  expect(pours[1].evenOdd).toBe(true);
  expect(pours[1].maskEnd - pours[1].first).toBe(4);
  expect(pours[1].end * STRIDE).toBe(data.length);
});

it('keeps mitered inner corners and stale outlines in SVG', () => {
  expect(requiresSvgPour(plane)).toBe(false);
  expect(requiresSvgPour({ ...plane, fill_stale: true })).toBe(true);
  const concave: RenderPour = { ...plane, outline: [[0,0],[10,0],[5,5],[10,10],[0,10],[0,0]] };
  expect(requiresSvgPour(concave)).toBe(true);
  expect(requiresSvgPour({ ...concave, edgeClearance: 0 })).toBe(false);
});

it('mirrors before rotating and keeps drills visible with hidden copper', () => {
  const part = { id:'a', componentId:'c', refdes:'J1', sourceKey:'k', footprint:'test',
    layer:'parts_name' as const, x:100, y:10, flipped:true, rotation:90 };
  const pad = { pin:'1', x:1, y:2, w:4, h:2, round:false, shape:'right_triangle', angle:30 };
  const shape = { width:20, height:10, bodyX:0, bodyY:0, bodyW:0, bodyH:0, bodyRound:0,
    pads:[pad, { ...pad, pin:'', x:9, holeWidth:4, holeHeight:2 }] };
  const data = preparePads([part], () => shape, false,true,true)(null);
  expect(data.length).toBe(2 * STRIDE);
  expect([...data.slice(0,4)]).toEqual([112,22,-2,1]);
  expect(data[5]).toBeCloseTo(Math.PI/3);
  expect(data[6]).toBe(TRIANGLE);
  const hidden = preparePads([part], () => shape, true,false,false)(null);
  expect(hidden.length).toBe(STRIDE);
  expect(hidden[6]).toBe(ELLIPSE);
});

it('highlights selected parts and hovered pins, using hierarchical paths for pad focus', () => {
  const part = { id:'p', componentId:'u', componentPath:'/A/u', refdes:'U1', sourceKey:'k',
    footprint:'test', layer:'parts_name' as const, x:0, y:0 };
  const pad = { pin:'1', x:1, y:2, w:4, h:2, round:false };
  const geometry = { width:20, height:10, bodyX:0, bodyY:0, bodyW:20, bodyH:10, bodyRound:0,
    pads:[pad, { ...pad, pin:'2', x:9 }] };
  const focus = { selectedParts:new Set(['p']), hoveredPinNumber:'2' };
  const focused = preparePads([part], () => geometry, true, true, false, { ...focus, layer: 'back_copper' });
  expect(focused(new Set(['/A/u:1']))[STRIDE + 10]).toBeCloseTo(-0.16);
  const data = preparePads([part], () => geometry, true, true, false, focus)(null);
  expect(data[8]).toBe(0xd6e5f0);
  expect(data[STRIDE + 8]).toBe(0xf4d578);
  expect(data[2*STRIDE + 8]).toBe(0xfef08a);
  const prepare = preparePads([part], () => geometry, true, true, false);
  const dim = prepare(new Set(['/A/u:1', '/B/u:2']));
  expect(prepare(null)[2*STRIDE + 10]).toBe(0);
  expect(prepare(new Set())[STRIDE + 10]).toBeCloseTo(-0.16);
  expect(dim[STRIDE + 10]).toBe(0);
  expect(dim[2*STRIDE + 10]).toBeCloseTo(-0.16);
});

it('switches focus across compound lands without mutating previous GPU buffers', () => {
  const part = { id:'p', componentId:'u', refdes:'U1', sourceKey:'k', footprint:'test',
    layer:'parts_name' as const, x:0, y:0 };
  const land = { pin:'1', x:0, y:0, w:4, h:4, round:false };
  const geometry = { width:12, height:6, bodyX:0, bodyY:0, bodyW:0, bodyH:0, bodyRound:0,
    pads:[land, { ...land, x:1, w:2 }, { ...land, pin:'2', x:7 }] };
  const prepare = preparePads([part], () => geometry, true, true, false);
  const first = prepare(new Set(['u:1']));
  const second = prepare(new Set(['u:2']));
  for (const slot of [10, STRIDE + 10]) {
    expect(first[slot]).toBe(0);
    expect(second[slot]).toBeCloseTo(-0.16);
  }
  expect(first[2*STRIDE + 10]).toBeCloseTo(-0.16);
  expect(second[2*STRIDE + 10]).toBe(0);
  expect(prepare(null)[10]).toBe(0);
});

it('dims only off-layer zone fills and spokes without changing their masks', () => {
  const planes = [plane, { ...plane, id: 'b', layer: 'back_copper' as const }];
  const { data, pours } = pourInstances(planes, 'front_copper', 'back_copper');
  expect(data[pours[0].maskEnd * STRIDE + 11]).toBeCloseTo(0.16);
  expect(data[pours[1].maskEnd * STRIDE + 11]).toBeCloseTo(0.3);
  expect(pours).toEqual(pourInstances(planes, 'front_copper').pours);
});
