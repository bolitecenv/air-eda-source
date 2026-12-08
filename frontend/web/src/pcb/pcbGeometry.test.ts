import { describe, expect, it } from 'vitest';
import {
  distancePointToSegment,
  resolveEffectiveRouteMode,
  segmentIntersectsBox,
} from './pcbGeometry';

describe('PCB geometry helpers', () => {
  it('keeps full-length angle routes and makes short routes direct', () => {
    expect(resolveEffectiveRouteMode({ x: 0, y: 0 }, { x: 40, y: 40 }, 'angle45')).toBe('angle45');
    expect(resolveEffectiveRouteMode({ x: 0, y: 0 }, { x: 8, y: 8 }, 'angle45')).toBe('free');
    expect(resolveEffectiveRouteMode({ x: 0, y: 0 }, { x: 40, y: 8 }, 'angle45')).toBe('free');
  });

  it('measures hit distance against a segment and its endpoints', () => {
    expect(distancePointToSegment(5, 3, 0, 0, 10, 0)).toBe(3);
    expect(distancePointToSegment(-3, 4, 0, 0, 10, 0)).toBe(5);
  });

  it('selects segments that cross a marquee even if both endpoints are outside', () => {
    expect(segmentIntersectsBox(-10, 5, 20, 5, 0, 0, 10, 10)).toBe(true);
    expect(segmentIntersectsBox(-10, -10, -5, -5, 0, 0, 10, 10)).toBe(false);
    // Diagonal passing right through a box corner and horizontal collinear with top edge
    expect(segmentIntersectsBox(-5, -5, 5, 5, 0, 0, 10, 10)).toBe(true);
    expect(segmentIntersectsBox(-5, 0, 15, 0, 0, 0, 10, 10)).toBe(true);
  });
});
