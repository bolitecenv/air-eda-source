import { describe, expect, it } from 'vitest';
import { moveZoneVertex, pickZone, zoneDraftClick, zoneDraftPreview, zoneEditOutline, type ZoneDraft } from './usePcbZoneTool';
import type { PcbLayerId, PcbZone } from './types';

describe('zone outline drawing', () => {
  it('makes a rectangle from two opposite corners, even around the whole board', () => {
    let draft: ZoneDraft = { shape: 'rectangle', points: [] };
    const first = zoneDraftClick(draft, [-20, -10]);
    expect(first.outline).toBeNull();
    draft = first.draft;
    expect(zoneDraftPreview(draft, { x: 130, y: 95 })).toEqual([[-20, -10], [130, -10], [130, 95], [-20, 95]]);
    const second = zoneDraftClick(draft, [130, 95]);
    expect(second.outline).toEqual([[-20, -10], [130, -10], [130, 95], [-20, 95]]);
    expect(second.draft.points).toEqual([]);
  });

  it('waits for a second corner that gives the rectangle an area', () => {
    const draft: ZoneDraft = { shape: 'rectangle', points: [[0, 0]] };
    expect(zoneDraftClick(draft, [0, 50]).outline).toBeNull();
    expect(zoneDraftClick(draft, [50, 0]).outline).toBeNull();
  });

  it('closes a polygon on its first corner, as KiCad does', () => {
    let draft: ZoneDraft = { shape: 'polygon', points: [] };
    for (const point of [[0, 0], [100, 0], [100, 80]] as Array<[number, number]>) {
      const step = zoneDraftClick(draft, point);
      expect(step.outline).toBeNull();
      draft = step.draft;
    }
    const closed = zoneDraftClick(draft, [2, 3]);
    expect(closed.outline).toEqual([[0, 0], [100, 0], [100, 80]]);
  });

  it('closes a polygon on a double-click without a duplicate corner', () => {
    let draft: ZoneDraft = { shape: 'polygon', points: [[0, 0], [100, 0]] };
    // The browser reports the first click of the pair, then the second.
    const single = zoneDraftClick(draft, [100, 80], 1);
    draft = single.draft;
    const double = zoneDraftClick(draft, [100, 80], 2);
    expect(double.outline).toEqual([[0, 0], [100, 0], [100, 80]]);
  });

  it('moves one corner of an edited zone', () => {
    expect(moveZoneVertex([[0, 0], [10, 0], [10, 10]], 1, [20, 5])).toEqual([[0, 0], [20, 5], [10, 10]]);
  });
});

describe('zone corner editing', () => {
  it('edits the outline as drawn, not the copper cut to the board', () => {
    const drawn: Array<[number, number]> = [[-20, -10], [130, -10], [130, 95], [-20, 95]];
    const copper: Array<[number, number]> = [[0, 0], [100, 0], [100, 80], [0, 80]];
    expect(zoneEditOutline({ outline: copper, drawnOutline: drawn })).toEqual(drawn);
    expect(zoneEditOutline({ outline: copper })).toEqual(copper);
  });
});

describe('picking a zone on the canvas', () => {
  const zones: PcbZone[] = [
    // A pour over the whole board, drawn around it.
    { id: 'gnd', layer: 'back_copper', netName: 'GND', clearance: 2.5, outline: [[0, 0], [100, 0], [100, 80], [0, 80]], drawnOutline: [[-10, -10], [110, -10], [110, 90], [-10, 90]] },
    // A small zone inside it on the active layer.
    { id: 'vcc', layer: 'front_copper', netName: 'VCC', clearance: 2.5, outline: [[20, 20], [40, 20], [40, 40], [20, 40]] },
  ];
  const visibleLayers = new Set<PcbLayerId>(['front_copper', 'back_copper']);
  const pick = (x: number, y: number, inside = false) =>
    pickZone({ zones, point: { x, y }, visibleLayers, activeLayer: 'front_copper', slack: 1, inside });

  it('picks a zone by its drawn outline or its copper edge', () => {
    expect(pick(-10.5, 30)).toBe('gnd');
    expect(pick(0.4, 30)).toBe('gnd');
    expect(pick(40.5, 30)).toBe('vcc');
  });

  it('leaves a single click inside a fill to the marquee', () => {
    expect(pick(60, 50)).toBeNull();
  });

  it('picks the smallest zone around a double-click', () => {
    expect(pick(30, 30, true)).toBe('vcc');
    expect(pick(60, 50, true)).toBe('gnd');
  });

  it('ignores zones on hidden layers', () => {
    expect(pickZone({ zones, point: { x: -10, y: 30 }, visibleLayers: new Set<PcbLayerId>(['front_copper']), activeLayer: 'front_copper', slack: 1 })).toBeNull();
  });
});
