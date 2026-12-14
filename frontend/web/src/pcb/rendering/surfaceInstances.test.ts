import { expect, it } from 'vitest';
import type { RenderPour } from '../types';
import { STRIDE } from './copperInstances';
import { ELLIPSE, padInstances, pourInstances, requiresSvgPour, TRIANGLE } from './surfaceInstances';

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
    layer:'back' as const, x:100, y:10, flipped:true, rotation:90 };
  const pad = { pin:'1', x:1, y:2, w:4, h:2, round:false, shape:'right_triangle', angle:30 };
  const shape = { width:20, height:10, bodyX:0, bodyY:0, bodyW:0, bodyH:0, bodyRound:0,
    pads:[pad, { ...pad, pin:'', x:9, holeWidth:4, holeHeight:2 }] };
  const data = padInstances([part], () => shape, false,true,true);
  expect(data.length).toBe(2 * STRIDE);
  expect([...data.slice(0,4)]).toEqual([112,22,-2,1]);
  expect(data[5]).toBeCloseTo(Math.PI/3);
  expect(data[6]).toBe(TRIANGLE);
  const hidden = padInstances([part], () => shape, true,false,false);
  expect(hidden.length).toBe(STRIDE);
  expect(hidden[6]).toBe(ELLIPSE);
});
