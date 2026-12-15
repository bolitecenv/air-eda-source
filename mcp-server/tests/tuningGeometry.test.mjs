import test from 'node:test';
import assert from 'node:assert/strict';
import { inspectTuning } from '../dist/tuningGeometry.js';

const t = (id, x1, y1, x2, y2, bulge = 0) =>
  ({ id, layer: 'front_copper', net_name: 'D0', x1, y1, x2, y2, bulge });
test('detect residual corners beside reversed tangent arcs', () => {
  const board = {traces: [
    t('lm-1', 0, 0, 1, 0),
    t('lm-2', 2, 1, 1, 0, 1 - Math.SQRT2),
    t('lm-3', 2, 1, 2, 3),
    t('lm-4', 2, 3, 3, 3),
  ]};
  const audit = inspectTuning({board});
  assert.equal(audit.native_arcs, 1);
  assert.equal(audit.sharp_joins, 1);
  assert.deepEqual(audit.examples[0].trace_ids, ['lm-3','lm-4']);
  assert.equal(inspectTuning({board}, ['D1']).results.length, 0);
  board.traces.push(t('branch', 2, 3, 2, 5));
  assert.equal(inspectTuning({board}).sharp_joins, 0);
});
