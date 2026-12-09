import { describe, expect, it } from 'vitest';
import { buildSchematicMovePayload, pointInSelectionBounds } from './useCanvasInteraction';
import { liveSheetJunctions } from './schematicInteractionHelpers';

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

  it('includes module instances in origins and group move payloads alongside labels and components', () => {
    const moduleInstances = [{ id: 'inst-power', x: 300, y: 120, width: 180, height: 100 }];
    const payload = buildSchematicMovePayload({
      movingIds: ['r1#0', 'module-instance:inst-power'],
      includeGroupExtras: true,
      componentPositions: { 'r1#0': { x: 100, y: 200 } },
      componentRotations: { 'r1#0': 0 },
      moduleInstances,
      selectedWireKeys: [],
      selectableWires: () => [],
      selectedLabelOrigins: { 'netlabel:0:VIN': { x: 260, y: 140 } },
    });

    expect(payload.origins).toEqual({
      'r1#0': { x: 100, y: 200 },
      'module-instance:inst-power': { x: 300, y: 120 },
    });
    expect(payload.group).toEqual({
      components: { r1: { x: 100, y: 200, rotation: 0 } },
      instances: { 'inst-power': { x: 300, y: 120, width: 180, height: 100 } },
      wire_origins: {},
      loose_wire_origins: {},
      labels: { 'netlabel:0:VIN': { x: 260, y: 140 } },
    });
  });

  it('collects module instance origins without a group payload when no wires or labels are selected', () => {
    const payload = buildSchematicMovePayload({
      movingIds: ['module-instance:inst-power', 'r1#0'],
      includeGroupExtras: true,
      componentPositions: { 'r1#0': { x: 100, y: 200 } },
      componentRotations: { 'r1#0': 0 },
      moduleInstances: [{ id: 'inst-power', x: 300, y: 120, width: 180, height: 100 }],
      selectedWireKeys: [],
      selectableWires: () => [],
      selectedLabelOrigins: {},
    });

    expect(payload.origins).toEqual({
      'module-instance:inst-power': { x: 300, y: 120 },
      'r1#0': { x: 100, y: 200 },
    });
    expect(payload.group).toBeUndefined();
  });

  it('includes selected module instances in selection bounding box checks', () => {
    const moduleInstances = [{ id: 'inst-power', x: 300, y: 120, width: 180, height: 100 }];
    expect(pointInSelectionBounds({
      point: { x: 390, y: 170 },
      selectedComponentIds: ['module-instance:inst-power'],
      views: [],
      componentPositions: {},
      componentRotations: {},
      moduleInstances,
    })).toBe(true);

    expect(pointInSelectionBounds({
      point: { x: 20, y: 20 },
      selectedComponentIds: ['module-instance:inst-power'],
      views: [],
      componentPositions: {},
      componentRotations: {},
      moduleInstances,
    })).toBe(false);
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

  it('translates junctions when all touching wires move together and hides split junctions during drag', () => {
    const junctions = [
      { key: 'N1-200:100', net: 'N1', x: 200, y: 100 },
      { key: 'N2-500:300', net: 'N2', x: 500, y: 300 },
    ];
    const sheetWires = [
      { key: 'w1', net: 'N1', authored: true, from_pin: 'r1:2', to_pin: 'r2:1', points: [[100, 100], [300, 100]] as Array<[number, number]> },
      { key: 'w2', net: 'N1', authored: true, from_pin: 'c1:1', to_pin: 'r2:1', points: [[200, 100], [200, 220]] as Array<[number, number]> },
      { key: 'w3', net: 'N2', authored: true, from_pin: 'c1:2', to_pin: 'c2:2', points: [[400, 300], [600, 300]] as Array<[number, number]> },
      { key: 'w4', net: 'N2', authored: true, from_pin: 'j1:2', to_pin: 'c2:2', points: [[500, 300], [500, 420]] as Array<[number, number]> },
    ];

    // Both wires meeting at N1 move by (+40, +20); only one wire at N2 moves -> N1 translates, N2 hides
    const result = liveSheetJunctions({
      junctions,
      sheetWires,
      groupPreview: {
        components: {},
        labels: {},
        loose_wire_origins: {},
        wire_origins: {
          w1: { x: 140, y: 120 },
          w2: { x: 240, y: 120 },
          w3: { x: 440, y: 320 },
        },
      },
      sheetPinAnchors: [],
      componentPositions: {},
    });

    expect(result).toEqual([{ key: 'N1-200:100', net: 'N1', x: 240, y: 120 }]);

    // Component pin at junction moves while wires stay put -> hide stale junction
    const pinMoved = liveSheetJunctions({
      junctions: [{ key: 'N1-200:100', net: 'N1', x: 200, y: 100 }],
      sheetWires: sheetWires.slice(0, 2),
      groupPreview: null,
      sheetPinAnchors: [{
        pin: 'c1:1',
        component_id: 'c1',
        x: 200,
        y: 100,
        placement_x: 160,
        placement_y: 100,
        connected: true,
        net_name: 'N1',
      }],
      componentPositions: { c1: { x: 220, y: 140 } },
    });
    expect(pinMoved).toEqual([]);
  });
});
