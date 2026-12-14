// Run on a WebGL 2 GPU from frontend/web: node scripts/check-pcb-webgl.mjs
import assert from 'node:assert/strict';
import { chromium } from '@playwright/test';
import { build } from 'vite';

const [output] = await build({
  configFile: false,
  logLevel: 'error',
  plugins: [{
    name: 'copper-test',
    resolveId: id => id.endsWith('/test-entry') ? '\0test-entry' : null,
    load: id => id === '\0test-entry' ? `
      export { createCopperRenderer } from '/src/pcb/rendering/copperGL';
      export { pourInstances, preparePads } from '/src/pcb/rendering/surfaceInstances';
      export { traceInstances } from '/src/pcb/rendering/copperInstances';
      export { traceDistance } from '/src/pcb/traceArc';` : null,
  }],
  define: { 'process.env.NODE_ENV': '"production"' },
  build: { write: false, lib: { entry: 'test-entry', name: 'copper', formats: ['iife'] } },
});
const browser = await chromium.launch({ channel: 'chromium', args: ['--enable-gpu'] });
try {
  const page = await browser.newPage();
  await page.addScriptTag({ content: output.output[0].code });
  const results = await page.evaluate(() => {
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 256;
    const painter = copper.createCopperRenderer(canvas);
    const gl = canvas.getContext('webgl2');
    const pixels = new Uint8Array(256 * 256 * 4);
    const results = [];
    for (const bulge of [0, 0.0001, -0.02, 0.45, -1, 1, 1.8, -2.2]) {
      const trace = {x1: 90, y1: 110, x2: 166, y2: 140, layer: 'front_copper', width: 7, bulge};
      painter.draw(copper.traceInstances([trace]), {x: 0, y: 0, width: 256, height: 256}, 256);
      gl.readPixels(0, 0, 256, 256, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
      let wrong = 0;
      for (let y = 0; y < 256; y++) for (let x = 0; x < 256; x++) {
        // Compare against the editor's independent CPU hit test. Leave the
        // half-pixel antialiasing band on either side of the edge unconstrained.
        const distance = copper.traceDistance(x + 0.5, y + 0.5, trace);
        const alpha = pixels[((255 - y) * 256 + x) * 4 + 3];
        if ((distance < 3 && alpha < 245) || (distance > 4 && alpha > 10)) wrong++;
      }
      results.push({ bulge, wrong });
    }
    painter.dispose();
    return results;
  });
  for (const {bulge, wrong} of results) assert.equal(wrong, 0, `Wrong pixels for bulge ${bulge}`);
  const samples = await page.evaluate(() => {
    function sample(kind, data, points) {
      const canvas = document.createElement('canvas');
      canvas.width = canvas.height = 128;
      const painter = copper.createCopperRenderer(canvas, kind);
      const gl = canvas.getContext('webgl2');
      if (!painter.draw(data, { x: 0, y: 0, width: 128, height: 128 }, 128)) throw Error('Draw failed');
      const rgba = new Uint8Array(4);
      const colors = points.map(([x, y]) => {
        gl.readPixels(x, 127-y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, rgba);
        return Array.from(rgba);
      });
      if (gl.getError()) throw Error('WebGL error');
      painter.dispose();
      return colors;
    }
    const plane = { layer: 'front_copper', edgeClearance: 0, spokes: [], knockouts: [] };
    const pours = copper.pourInstances([
      { ...plane, outline: [[60,5],[120,5],[120,55],[60,55]] },
      { ...plane, outline: [[5,5],[60,5],[60,55],[5,55]], edgeClearance: 3,
        knockouts: [{kind:'disc',x:58,y:25,r:15}], spokes: [{x:48,y:21,w:7,h:8}] },
      { ...plane, regions: [{ outline: [[5,65],[120,65],[120,120],[65,120],[65,90],[5,90]],
        holes: [[[20,70],[40,70],[40,85],[20,85]]] }] },
    ], 'front_copper');
    const shape = { width:128, height:128, bodyW:0, bodyH:0, pads:[
      { x:10, y:10, w:40, h:40, shape:'right_triangle', pin:'1' },
      { x:70, y:70, w:40, h:40, platedThrough:true, holeWidth:20, holeHeight:8, angle:90, pin:'2' },
    ] };
    const prepare = copper.preparePads([{id:'U', componentId:'U', x:0,y:0,flipped:true}], () => shape, true,true,true);
    const pads = prepare(null);
    const focused = prepare(new Set(['U:1']));
    return {
      focused: sample('pads', focused, [[110,15],[45,90],[38,97]]),
      planes: sample('pours', pours, [[15,15],[6,10],[56,25],[51,25],[62,25],[30,75],[50,75],[40,105],[70,105]]),
      pads: sample('pads', pads, [[110,15],[85,45],[38,97],[45,90]]),
    };
  });
  const bg = [5,8,15,255], clear = [0,0,0,0], fill = samples.planes[0];
  assert.equal(fill[3], 255);
  assert.notDeepEqual(fill, bg);
  assert.deepEqual(samples.planes, [fill,bg,bg,fill,fill,clear,fill,clear,fill]);
  assert.deepEqual(samples.pads, [[77,127,196,255],clear,bg,[200,148,47,255]]);
  assert.deepEqual(samples.focused[0], samples.pads[0]);
  assert.ok(Math.abs(samples.focused[1][3] - 255*0.16) <= 1, 'Unrelated pad must dim');
  assert.deepEqual(samples.focused[2], bg, 'Drill must stay visible');
  console.log('WebGL pour clipping, holes, spokes and reflected pads passed.');
  console.log('WebGL copper coverage matches CPU picking for all', results.length, 'cases.');
} finally {
  await browser.close();
}
