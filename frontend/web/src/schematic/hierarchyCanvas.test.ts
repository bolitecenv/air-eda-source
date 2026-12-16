import { describe, expect, it } from 'vitest';
import { applyLivePinLabelPlacements, portCaption } from './hierarchyCanvas';
import type { HierarchySheet } from './useSchematicSheet';

const sheet: HierarchySheet = {
  instances: [],
  terminals: [],
  boxes: [],
  pin_labels: [{
    key: 'hier-label:SENSE:r1:1',
    name: 'SENSE',
    x: 120,
    y: 84,
    anchor: 'end',
    pin: 'r1:1',
    pin_x: 140,
    pin_y: 80,
    default_x: 120,
    default_y: 84,
    connected: true,
  }],
};

describe('applyLivePinLabelPlacements', () => {
  it('only interpolates a server-provided label while its placement is pending', () => {
    const moved = applyLivePinLabelPlacements(sheet, {
      'hier-label:SENSE:r1:1': { x: 220, y: 160 },
      'hier-label:missing:r2:1': { x: 40, y: 40 },
    });

    expect(moved.pin_labels).toHaveLength(1);
    // A drag can interpolate presentation coordinates only. Electrical state
    // remains the value resolved by the server sheet.
    expect(moved.pin_labels?.[0]).toMatchObject({ x: 220, y: 160, connected: true });
  });

  it('keeps the server DTO unchanged when there is no local drag delta', () => {
    expect(applyLivePinLabelPlacements(sheet, {})).toBe(sheet);
  });
});

it('shows a bit or range only once and keeps the width of a whole bus', () => {
  expect(portCaption({ id: 'p[3]', name: 'DQ[3]', width: 1 })).toBe('DQ[3]');
  expect(portCaption({ id: 'p[2:3]', name: 'DQ[2:3]', width: 2 })).toBe('DQ[2:3]');
  expect(portCaption({ id: 'p', name: 'DQ', width: 4 })).toBe('DQ[4]');
});
