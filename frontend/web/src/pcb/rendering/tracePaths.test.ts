import { expect, it } from 'vitest';
import { tracePaths } from './tracePaths';
import type { PcbSegment } from '../types';
it('preserves every independent segment and separates width and opacity', () => {
  const traces = Array.from({length:17000},(_,i)=>({id:String(i),layer:'front_copper',width:i%2?2:3,x1:i,y1:0,x2:i+1,y2:2} as PcbSegment));
  const paths=tracePaths(traces,trace=>Number(trace.id)%3 ? 1 : .16);
  expect(paths).toHaveLength(4);
  expect(paths.flatMap(path=>path.d.split(' ')).sort()).toEqual(traces.map(t=>`M${t.x1},${t.y1}L${t.x2},${t.y2}`).sort());
});
