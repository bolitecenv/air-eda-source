import { expect, it } from 'vitest';
import { copperRegionPath } from '../types';

it('keeps holes and disconnected native copper islands as separate closed paths', () => {
  const path = copperRegionPath([
    { outline: [[0,0],[100,0],[100,100],[0,100]], holes: [[[20,20],[80,20],[80,80],[20,80]]] },
    { outline: [[40,40],[60,40],[60,60],[40,60]], holes: [] },
  ]);
  expect(path).toBe('M0,0L100,0L100,100L0,100ZM20,20L80,20L80,80L20,80ZM40,40L60,40L60,60L40,60Z');
  expect(copperRegionPath([])).toBe('');
});
