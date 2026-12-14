import { it, expect } from 'vitest';
import { traceCommand, traceDistance, traceChords } from './traceArc';

it('draws and picks the swept side of each semicircle, excluding the chord', () => {
  for (const b of [-1,1]) {
    const t = {x1:0,y1:0,x2:10,y2:0,bulge:b};
    expect(traceCommand(t)).toBe(`M0,0A5,5 0 0 ${b>0?1:0} 10,0`);
    expect(traceDistance(5,-5*b,t)).toBeCloseTo(0);
    expect(traceDistance(5,0,t)).toBeCloseTo(5);
    expect(traceDistance(5,5*b,t)).toBeCloseTo(Math.sqrt(50));
    expect(traceChords(t).every(c=>c.y1*b<=1e-9)).toBe(true);
  }
});
