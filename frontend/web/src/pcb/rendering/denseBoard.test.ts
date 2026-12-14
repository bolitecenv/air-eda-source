import { readableViaLabels } from './viaLabels';
import { describe, expect, it } from 'vitest';
import { Matrix4 } from 'three';
import { surfaceVias } from './surfaceVias';
import { packageBlocks, packagePreview } from './packagePreview';

describe('exterior surfaces', () => {
  const via = { id: 'a', x: 1, y: 1, diameter: 2.25, drill: 0.75 };
  it('keeps through drills, skips buried barrels and caps only the exposed face of a stack', () => {
    const buried = { ...via, stack: { kind: 'buried' as const, start_layer: 'in1_copper', end_layer: 'in2_copper' } };
    const top = { ...via, stack: { kind: 'micro' as const, start_layer: 'in1_copper', end_layer: 'front_copper', capping: true, layer_diameters: { front_copper: 3 } } };
    const bottom = { ...via, stack: { kind: 'blind' as const, start_layer: 'back_copper', end_layer: 'in2_copper' } };
    const result = surfaceVias([via, buried, top, bottom]);
    expect(result.holes).toEqual([via]);
    expect(result.lands).toHaveLength(4);
    expect(result.lands[2]).toMatchObject({ face: 'front_copper', drill: 0, diameter: 3 });
    expect(result.lands[3]).toMatchObject({ face: 'back_copper', drill: 0.75 });
  });

  const pad = { x: 0, y: 0, w: 3, h: 3, pin: '1', round: false };
  const chip = { bodyW: 8, bodyH: 3, width: 8, height: 3, bodyX: 0, bodyY: 0, bodyRound: 0,
    pads: [pad, { ...pad, x: 5, pin: '2' }] };
  it('leaves contact fingers and mounting holes visible', () => {
    const row = { ...chip, bodyW: 300, bodyH: 29, pads: Array.from({ length: 60 }, (_, i) => ({ ...pad, x: i * 5, h: 29 })) };
    expect(packageBlocks(row, 'Test:JP1', 'J1')).toEqual([]);
    expect(packageBlocks({ ...chip, pads: [{ ...pad, holeDiameter: 3 }] }, 'Test:Hole', 'H1')).toEqual([]);
  });
  it('distinguishes shared land patterns and hides only the replaced package', () => {
    const c = packageBlocks(chip, 'Test:RC', 'C2');
    const r = packageBlocks(chip, 'Test:RC', 'R3');
    expect(c).toHaveLength(3);
    expect(c[0].color).not.toEqual(r[0].color);
    const preview = packagePreview(2);
    preview.add(0, c, new Matrix4());
    preview.add(1, r, new Matrix4());
    preview.hide(0);
    const matrix = new Matrix4();
    for (let i = 0; i < 6; i++) {
      preview.mesh.getMatrixAt(i, matrix);
      expect(matrix.determinant() === 0).toBe(i < 3);
    }
    preview.dispose();
  });
});

it('does not overprint stacked or off-layer labels', () => {
  const a = { x: 0, y: 0, id: 'a', netName: 'CLK', diameter: 3 };
  const b = { ...a, id: 'b' };
  const c = { ...a, id: 'c', x: 40, stack: { kind: 'buried' as const, start_layer: 'in1_copper', end_layer: 'in2_copper' } };
  expect([...readableViaLabels([a, b, c], 'front_copper')]).toEqual(['a']);
  expect(readableViaLabels([a, { ...b, x: 6, y: -4 }], 'front_copper').has('a')).toBe(false);
});
