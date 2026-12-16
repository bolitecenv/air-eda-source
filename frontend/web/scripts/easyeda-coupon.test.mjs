import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createCoupon, coupon } from './easyeda-coupon.mjs';

test('refuse an unreviewed coupon before generating an extension', () => {
  assert.throws(() => coupon({}, [], [], { revision: 'other' }), /revision/);
});

test('color export uses right-anchored bottom print and stops if focus changes', async () => {
  const images = [], files = [];
  let focus = 'new';
  const eda = {
    dmt_Pcb: { createPcb: () => 'new' },
    dmt_EditorControl: { openDocument: () => {} },
    dmt_SelectControl: { getCurrentDocumentInfo: () => ({ uuid: focus }) },
    pcb_MathPolygon: { createPolygon: () => ({}) },
    pcb_PrimitivePolyline: { create: () => ({}) },
    pcb_PrimitiveObject: { create: (...args) => images.push(args) },
    pcb_ManufactureData: { getGerberFile: (_, color) => color && { size: 1 } },
    sys_FileSystem: { saveFile: (_, name) => files.push(name) },
  };
  const data = { image: [1, 2, 3, 4], holes: [], lines: [] };
  await createCoupon(eda, data, ['front', 'back']);
  assert.deepEqual(images.map(args => args.slice(0, 8)), [
    [3, 1, 2, 'front', 3, 4, 0, false],
    [4, 4, 2, 'back', 3, 4, 0, false],
  ]);
  assert.deepEqual(files, ['AIR-Color-Aligned.zip']);
  eda.pcb_PrimitivePolyline.create = () => (focus = 'other');
  await assert.rejects(createCoupon(eda, data, ['front', 'back']), /focused/);
  assert.equal(images.length, 2);
  assert.equal(files.length, 1);
});
