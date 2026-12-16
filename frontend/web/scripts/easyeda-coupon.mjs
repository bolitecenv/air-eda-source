// Limited to the reviewed synthetic AIR color coupon. Never package a user's real board.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdir, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { capturePlates } from './color-silk-lab.mjs';

const id = 'air-ink-2l';
const revision = '5252100702573483302';
export function coupon({ board, library }, pads, mask, reg) {
  assert.equal(reg.revision, revision, 'Unreviewed board revision');
  assert.equal(board.layer_count, 2);
  assert.deepEqual(reg.profile, [
    [0, 0],
    [400, 0],
    [400, 300],
    [0, 300],
  ]);
  assert.deepEqual(reg.origin, [-50, 350]);
  assert.equal(board.vias.length + board.zones.length + board.footprints.length, 0);
  assert.equal(board.parts.length, 2);
  assert.equal(pads.length, 4);
  assert.equal(board.traces.length, 2);
  assert.equal(mask.length, 2);
  // AIR units are 0.1 mm downwards. EasyEDA API uses mil upwards.
  const mil = (v) => Number((v / 0.254).toFixed(7));
  const xy = (x, y) => [mil(x - reg.origin[0]), mil(reg.origin[1] - y)];
  const holes = [];
  for (const [ref, x] of [
    ['J1', 58],
    ['J2', 338],
  ]) {
    const part = board.parts.find((p) => p.refdes === ref);
    for (const [pin, y] of [
      ['1', 258],
      ['2', 283.4],
    ]) {
      const pad = pads.find((p) => p.refdes === ref && p.pin === pin);
      const def = library.footprints[part.footprint_ref].pads.find((p) => p.pin === pin);
      const square = pin === '1';
      assert.deepEqual(
        [pad.x, pad.y, pad.w, pad.h, pad.plated, pad.shape, pad.net, def.hole_shape, def.hole_diameter],
        [x, y, 17, 17, true, square ? 'rect' : 'oval', 'TEST' + pin, 'circle', 10],
      );
      for (const side of ['front', 'back']) {
        const openings = mask.find((m) => m.side === side).openings;
        assert.equal(openings.length, 4);
        assert(
          openings.some((o) =>
            square
              ? o.kind === 'rect' && o.x === x - 9 && o.y === y - 9 && o.w === 18 && o.h === 18
              : o.kind === 'disc' && o.x === x && o.y === y && o.r === 9,
          ),
          'Unexpected solder mask',
        );
      }
      holes.push([
        12,
        ref + '.' + pin,
        ...xy(x, y),
        0,
        square ? ['RECT', mil(17), mil(17), 0] : ['ELLIPSE', mil(17), mil(17)],
        pad.net,
        ['ROUND', mil(10)],
        0,
        0,
        0,
        true,
        0,
        undefined,
        { topSolderMask: mil(0.5), bottomSolderMask: mil(0.5) },
      ]);
    }
  }
  const lines = ['front_copper', 'back_copper'].map((layer, i) => {
    const t = board.traces.find((t) => t.layer === layer);
    const y = i ? 283.4 : 258;
    assert.deepEqual([t.net_name, t.x1, t.y1, t.x2, t.y2, t.width], ['TEST' + (i + 1), 58, y, 338, y, 5]);
    return [t.net_name, i + 1, ...xy(t.x1, t.y1), ...xy(t.x2, t.y2), mil(t.width)];
  });
  const start = xy(0, 0);
  return {
    holes,
    lines,
    outline: [...start, 'L', ...reg.profile.slice(1).flatMap((p) => xy(...p)), ...start],
    image: [...start, mil(400), mil(300)],
  };
}

import { createCoupon } from '../src/pcb/easyeda-runtime.mjs';
export { createCoupon };

async function build(base, dir) {
  const { reg, faces, drc } = await capturePlates(base, id);
  assert.deepEqual(drc, {});
  const get = async (path) => {
    const res = await fetch(new URL('/api/v1/projects/' + id + path, base), { redirect: 'error' });
    assert(res.ok);
    return res.json();
  };
  const data = coupon(
    await get(''),
    (await get('/board/pads')).pads,
    (await get('/board/render-model')).mask,
    reg,
  );
  const name = 'air-color-coupon';
  const manifest = {
    name,
    uuid: '4cf3871959044d179baf039d9defba54',
    displayName: 'AIR Color Coupon',
    description: 'Create a new two-layer preview PCB and export a test Gerber',
    version: '1.0.1',
    publisher: 'AIR-EDA',
    engines: { eda: '^4.1.0' },
    categories: 'Other',
    activationEvents: {},
    entry: './dist/index',
    dependentExtensions: {},
    headerMenus: {
      pcb: [
        {
          id: 'airCoupon',
          title: 'AIR Test',
          menuItems: [{ id: 'coupon', title: 'Create new color coupon and export', registerFn: 'create' }],
        },
      ],
    },
  };
  const source = `var edaEsbuildExportName = (() => {
    ${createCoupon.toString()}
    return {activate(){}, async create(){
      try {await createCoupon(eda,${JSON.stringify(data)},${JSON.stringify(faces.map((f) => 'data:image/png;base64,' + f.proof.toString('base64')))});}
      catch(error){eda.sys_Dialog.showInformationMessage(String(error),'AIR Color Coupon');}
    }};
  })();`;
  await mkdir(dir);
  await mkdir(resolve(dir, 'dist'));
  const save = (file, body) => writeFile(resolve(dir, file), body);
  await save('extension.json', JSON.stringify(manifest, null, 2));
  await save('dist/index.js', source);
  await save('geometry-mil.json', JSON.stringify({ revision, production: false, ...data }, null, 2));
  for (const [i, face] of faces.entries())
    await save(i ? 'back-top-view.png' : 'front.png', Buffer.from(face.raw.split(',')[1], 'base64'));
  await save('back-print-view.png', faces[1].proof);
  execFileSync('zip', ['-q', name + '.eext', 'extension.json', 'dist/index.js'], { cwd: dir });
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  await build(...process.argv.slice(2));
