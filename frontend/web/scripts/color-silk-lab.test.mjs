import assert from 'node:assert/strict';
import { test } from 'node:test';
import { generateKeyPairSync } from 'node:crypto';
import { frame, seal, openSample, wrap } from './color-silk-lab.mjs';
const shape = {
  origin: [50, 590],
  profile: [
    [100, 100],
    [540, 100],
    [540, 540],
    [100, 540],
  ],
};
test('ten-mil coordinates and bottom reflection share the Gerber origin', () => {
  const geom = frame(shape);
  assert.deepEqual(geom.box, [19.6850394, -192.9133858, 173.2283465, 173.2283465]);
  assert.deepEqual(geom.marks, [
    [5.762, 5.762],
    [5.762, 48.238],
    [48.238, 48.238],
  ]);
  assert.match(wrap(geom, 'data:image/png;base64,AA==', true), /scale\(-1 1\) translate\(-212.5984253 0\)/);
  assert.doesNotMatch(wrap(geom, 'data:image/png;base64,AA=='), /scale\(-1/);
  assert.throws(() => frame({ ...shape, origin: [110, 590] }));
});
test('marks move inside clipped corners and reject tiny boards', () => {
  const profile = [
    [100, 180],
    [180, 100],
    [460, 100],
    [540, 180],
    [540, 460],
    [460, 540],
    [180, 540],
    [100, 460],
  ];
  const { marks } = frame({ ...shape, profile });
  for (const [x, y] of marks) assert(Math.abs(x - 27) + Math.abs(y - 27) < 36);
  assert.throws(() =>
    frame({
      ...shape,
      profile: [
        [100, 100],
        [108, 100],
        [108, 108],
        [100, 108],
      ],
    }),
  );
});
test('each encrypted layer gets fresh material and authenticated SVG', () => {
  const pair = generateKeyPairSync('rsa', { modulusLength: 2048 });
  const source = wrap(frame(shape));
  const a = seal(source, pair.publicKey),
    b = seal(source, pair.publicKey);
  assert.equal(a.length, Buffer.byteLength(source) + 528);
  assert.notDeepEqual(a.subarray(512), b.subarray(512));
  assert.equal(openSample(a, pair.privateKey), source);
  a[512] ^= 1;
  assert.throws(() => openSample(a, pair.privateKey));
});
