import { describe, expect, it } from 'vitest';
import {
  hitTestBoardOutline,
  moveOutlineCircleCenter,
  moveOutlineEdge,
  moveOutlineVertex,
  outlineDraftPath,
  outlineEdgeCursor,
  rectangleOutline,
  resizeOutlineCircleRadius,
  sameBoardOutline,
  type BoardOutline,
  type OutlinePoint,
} from './boardOutline';

describe('boardOutline hit-testing and dragging', () => {
  const chamferedRect: BoardOutline = rectangleOutline(0, 0, 700, 400, [
    { kind: 'chamfer', size: 15 },
    { kind: 'chamfer', size: 15 },
    { kind: 'chamfer', size: 15 },
    { kind: 'chamfer', size: 15 },
  ]);

  it('hits polygon vertices before edges and misses far points', () => {
    expect(hitTestBoardOutline(chamferedRect, [2, 3], 8)).toEqual({ kind: 'vertex', index: 0 });
    expect(hitTestBoardOutline(chamferedRect, [350, 4], 8)).toEqual({ kind: 'edge', index: 0 });
    expect(hitTestBoardOutline(chamferedRect, [698, 200], 8)).toEqual({ kind: 'edge', index: 1 });
    expect(hitTestBoardOutline(chamferedRect, [350, 200], 8)).toBeNull();
  });

  it('hits chamfered/filleted corner bevels via renderedPolygon fallback', () => {
    const rendered: OutlinePoint[] = [
      [0, 15], [15, 0], [685, 0], [700, 15], [700, 385], [685, 400], [15, 400], [0, 385],
    ];
    // (7.5, 7.5) is directly on the chamfer bevel, ~10.6 units from [0, 0] (> vertexSlack 5*1.4 = 7)
    // and > 5 from raw rectangle edges, so only renderedPolygon finds it.
    expect(hitTestBoardOutline(chamferedRect, [7.5, 7.5], 5, rendered)).toEqual({ kind: 'vertex', index: 0 });
  });

  it('hits circle center and circumference', () => {
    const circle: BoardOutline = { kind: 'circle', center: [500, 450], radius: 200 };
    expect(hitTestBoardOutline(circle, [504, 447], 6)).toEqual({ kind: 'circle-center' });
    expect(hitTestBoardOutline(circle, [702, 450], 6)).toEqual({ kind: 'circle-radius' });
    expect(hitTestBoardOutline(circle, [580, 450], 6)).toBeNull();
  });

  it('moves rectangle edges while preserving corners and minimum span', () => {
    const rightMoved = moveOutlineEdge(chamferedRect, 1, [700, 200], [750, 220]);
    expect(rightMoved).toEqual(rectangleOutline(0, 0, 750, 400, [
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
    ]));

    const clampedLeft = moveOutlineEdge(chamferedRect, 3, [0, 200], [800, 200]);
    expect(clampedLeft).toEqual(rectangleOutline(699, 0, 1, 400, [
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
    ]));
  });

  it('moves L-shaped orthogonal edges along their normal and slanted edges by vector', () => {
    const lShape: BoardOutline = {
      kind: 'polygon',
      vertices: [
        { point: [0, 0], corner: { kind: 'sharp' } },
        { point: [200, 0], corner: { kind: 'sharp' } },
        { point: [200, 100], corner: { kind: 'sharp' } },
        { point: [100, 100], corner: { kind: 'sharp' } },
        { point: [100, 200], corner: { kind: 'sharp' } },
        { point: [0, 200], corner: { kind: 'sharp' } },
      ],
    };
    const movedHoriz = moveOutlineEdge(lShape, 2, [150, 100], [180, 140]);
    expect(movedHoriz.kind === 'polygon' && movedHoriz.vertices[2].point).toEqual([200, 140]);
    expect(movedHoriz.kind === 'polygon' && movedHoriz.vertices[3].point).toEqual([100, 140]);

    const slanted: BoardOutline = {
      kind: 'polygon',
      vertices: [
        { point: [0, 0], corner: { kind: 'sharp' } },
        { point: [100, 50], corner: { kind: 'sharp' } },
        { point: [0, 100], corner: { kind: 'sharp' } },
      ],
    };
    const movedSlanted = moveOutlineEdge(slanted, 0, [50, 25], [60, 40]);
    expect(movedSlanted.kind === 'polygon' && movedSlanted.vertices[0].point).toEqual([10, 15]);
    expect(movedSlanted.kind === 'polygon' && movedSlanted.vertices[1].point).toEqual([110, 65]);
  });

  it('moves vertices in rectangle mode and free polygon mode', () => {
    const rectMoved = moveOutlineVertex(chamferedRect, 2, [620, 320], true);
    expect(rectMoved).toEqual(rectangleOutline(0, 0, 620, 320, [
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
    ]));

    const rectClamped = moveOutlineVertex(chamferedRect, 0, [900, 500], true);
    expect(rectClamped).toEqual(rectangleOutline(699, 399, 1, 1, [
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
    ]));

    const polyMoved = moveOutlineVertex(chamferedRect, 2, [650, 350], false);
    expect(polyMoved.kind === 'polygon' && polyMoved.vertices[1].point).toEqual([700, 0]);
    expect(polyMoved.kind === 'polygon' && polyMoved.vertices[2].point).toEqual([650, 350]);
  });

  it('moves circle center, resizes radius, and formats paths/cursors/equality', () => {
    const circle: BoardOutline = { kind: 'circle', center: [100, 100], radius: 50 };
    expect(moveOutlineCircleCenter(circle, [100, 100], [130, 80])).toEqual({
      kind: 'circle',
      center: [130, 80],
      radius: 50,
    });
    expect(resizeOutlineCircleRadius(circle, [100, 100])).toEqual({
      kind: 'circle',
      center: [100, 100],
      radius: 1,
    });
    expect(resizeOutlineCircleRadius(circle, [190, 100])).toEqual({
      kind: 'circle',
      center: [100, 100],
      radius: 90,
    });

    expect(outlineDraftPath(rectangleOutline(0, 0, 10, 20))).toBe('M 0 0 L 10 0 L 10 20 L 0 20 Z');
    expect(outlineDraftPath(circle)).toContain('A 50 50');
    expect(outlineEdgeCursor([0, 0], [100, 0])).toBe('ns-resize');
    expect(outlineEdgeCursor([100, 0], [100, 100])).toBe('ew-resize');
    expect(outlineEdgeCursor([0, 0], [100, 100])).toBe('move');
    expect(sameBoardOutline(chamferedRect, rectangleOutline(0, 0, 700, 400, [
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
      { kind: 'chamfer', size: 15 },
    ]))).toBe(true);
    expect(sameBoardOutline(chamferedRect, rectangleOutline(0, 0, 700, 400))).toBe(false);
  });
});
