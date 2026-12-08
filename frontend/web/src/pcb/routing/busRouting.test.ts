import { expect, test } from 'vitest';
import { buildBusSegments, type BusAnchor } from './busRouting';
const start = (key:string, netName:string, x:number, y:number): BusAnchor => ({key,netName,x,y,componentId:key,pinNumber:'1',padW:5,padH:5,side:'front'});
test('each bus member follows the same corners and keeps its pitch and width', () => {
  const segments=buildBusSegments([start('a','A',0,0),start('b','B',0,20)],{x:100,y:50},'angle45','front_copper',net=>net==='A'?2:3);
  expect(segments).toHaveLength(4);
  for(let i=0;i<2;i++) {
    expect(segments[i+2].x1-segments[i].x1).toBe(0);
    expect(segments[i+2].y1-segments[i].y1).toBe(20);
    expect(segments[i+2].x2-segments[i].x2).toBe(0);
    expect(segments[i+2].y2-segments[i].y2).toBe(20);
  }
  expect(segments.map(s=>s.width)).toEqual([2,2,3,3]);
});
