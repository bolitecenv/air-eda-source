import { describe, expect, it } from 'vitest';
import { buildSchematicMovePayload, pointInSelectionBounds } from './useCanvasInteraction';

const sym = { width: 40, height: 80, cx: 20, cy: 40, pins: [], unresolved: false, primitives: [] };

describe('schematic multi-select move helpers', () => {
  it('collects origins for all selected components including multi-unit symbol keys', () => {
    const payload = buildSchematicMovePayload({
      movingIds: ['r1#0', 'c1#1', 'symbol-unit:u1:unit-1'],
      includeGroupExtras: true,
      componentPositions: {
        'r1#0': { x: 100, y: 200 },
        'c1#1': { x: 240, y: 200 },
        u1: { x: 400, y: 220 },
      },
      componentRotations: { 'r1#0': 90, u1: 180 },
      selectedWireKeys: [],
      selectableWires: () => [],
      selectedLabelOrigins: {},
    });

    expect(payload.origins).toEqual({
      'r1#0': { x: 100, y: 200 },
      'c1#1': { x: 240, y: 200 },
      'symbol-unit:u1:unit-1': { x: 400, y: 220 },
    });
    expect(payload.group).toBeUndefined();
  });

  it('builds a group move payload when labels are selected alongside components even without wires', () => {
    const payload = buildSchematicMovePayload({
      movingIds: ['r1#0', 'c1#1'],
      includeGroupExtras: true,
      componentPositions: { 'r1#0': { x: 100, y: 200 }, 'c1#1': { x: 240, y: 200 } },
      componentRotations: { 'r1#0': 90, 'c1#1': 0 },
      selectedWireKeys: [],
      selectableWires: () => [],
      selectedLabelOrigins: { 'netlabel:0:VIN': { x: 80, y: 180 } },
    });

    expect(payload.group).toEqual({
      components: {
        r1: { x: 100, y: 200, rotation: 90 },
        c1: { x: 240, y: 200, rotation: 0 },
      },
      wire_origins: {},
      loose_wire_origins: {},
      labels: { 'netlabel:0:VIN': { x: 80, y: 180 } },
    });
  });

  it('recognizes points inside the combined bounding box of selected components', () => {
    const views = [
      { component: { id: 'r1' }, instanceKey: 'r1#0', layout: sym },
      { component: { id: 'r2' }, instanceKey: 'r2#1', layout: sym },
    ];
    const componentPositions = { 'r1#0': { x: 100, y: 100 }, 'r2#1': { x: 300, y: 100 } };
    const componentRotations = { 'r1#0': 0, 'r2#1': 0 };

    // Empty gap right between the two selected components
    expect(pointInSelectionBounds({
      point: { x: 200, y: 140 },
      selectedComponentIds: ['r1#0', 'r2#1'],
      views,
      componentPositions,
      componentRotations,
    })).toBe(true);

    // Far outside the selection
    expect(pointInSelectionBounds({
      point: { x: 20, y: 20 },
      selectedComponentIds: ['r1#0', 'r2#1'],
      views,
      componentPositions,
      componentRotations,
    })).toBe(false);
  });
});
