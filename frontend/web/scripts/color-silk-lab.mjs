// Offline format experiment. Does not create a production ZIP or send board data to a vendor.
import {
  createCipheriv,
  createDecipheriv,
  createHash,
  generateKeyPairSync,
  publicEncrypt,
  privateDecrypt,
  randomBytes,
  createPublicKey,
} from 'node:crypto';
import { mkdir, writeFile, readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import assert from 'node:assert/strict';
import { chromium } from '@playwright/test';

const digest = (b) => createHash('sha256').update(b).digest('hex');
const f = (n) => Number(n.toFixed(7));
const units = (n) => f(n / 0.254);
const names = [
  'TopSilkscreen.FCTS',
  'BottomSilkscreen.FCBS',
  'BoardOutlineLayer.FCBO',
  'BoardOutlineMark.FCBM',
];

export function frame({ origin: [ox, oy], profile }) {
  assert(profile.length >= 3 && profile.every((p) => p.length === 2 && p.every(Number.isFinite)));
  const [l, t, r, b] = profile.reduce(
    ([l, t, r, b], [x, y]) => [Math.min(l, x), Math.min(t, y), Math.max(r, x), Math.max(b, y)],
    [Infinity, Infinity, -Infinity, -Infinity],
  );
  const left = (l - ox) / 10,
    right = (r - ox) / 10,
    top = (oy - t) / 10,
    bottom = (oy - b) / 10;
  assert(
    left >= 0 && bottom >= 0 && right < 99.99999 && top < 99.99999,
    'Outside the tested Gerber 2.5 range',
  );
  const polygon = profile.map(([x, y]) => [(x - ox) / 10, (oy - y) / 10]);
  // Keep all three circular marks fully inside an irregular contour.
  function inside(x, y) {
    let inBoard = false;
    for (let i = 0; i < polygon.length; i++) {
      const [a, b] = polygon[i],
        [c, d] = polygon[(i + 1) % polygon.length];
      const dx = c - a,
        dy = d - b;
      if (b > y !== d > y && x < a + (dx * (y - b)) / dy) inBoard = !inBoard;
      const u = Math.max(0, Math.min(1, ((x - a) * dx + (y - b) * dy) / (dx * dx + dy * dy || 1)));
      if (Math.hypot(x - a - u * dx, y - b - u * dy) < 0.51) return false;
    }
    return inBoard;
  }
  const marks = [
    [left, bottom],
    [left, top],
    [right, top],
  ].map(([x, y]) => {
    for (let i = 0; i <= 32; i++)
      for (let j = 0; j <= i; j++) {
        const a = x + (x === left ? 1 : -1) * (0.762 + (j * (right - left)) / 64);
        const b = y + (y === bottom ? 1 : -1) * (0.762 + ((i - j) * (top - bottom)) / 64);
        if (inside(a, b)) return [a, b].map((v) => Math.round(v * 1e5) / 1e5);
      }
    throw Error('No interior registration mark');
  });
  const [[ax, ay], [bx, by], [cx, cy]] = marks;
  assert(
    Math.abs((bx - ax) * (cy - ay) - (cx - ax) * (by - ay)) > (right - left) * (top - bottom) * 0.1,
    'Unstable registration',
  );
  const box = [units(left), units(-top), units(right - left), units(top - bottom)];
  const path = 'M' + polygon.map(([x, y]) => units(x) + ',' + units(-y)).join('L') + 'Z';
  return {
    marks,
    box,
    path,
    width: f(right - left),
    height: f(top - bottom),
    bounds: [left, bottom, right, top],
    view: [l, t, r - l, b - t],
  };
}
function marker({ marks, bounds: [l, b, r, t] }) {
  const xy = ([x, y]) =>
    'X+' + String(Math.round(x * 1e5)).padStart(7, '0') + 'Y+' + String(Math.round(y * 1e5)).padStart(7, '0');
  return [
    'G04 AIR-EDA experimental registration*',
    '%FSLAX25Y25*%',
    '%MOMM*%',
    '%LPD*%',
    '%ADD10C,0.150*%',
    '%ADD11C,1.000*%',
    'D10*',
    ...[
      [l, b],
      [r, b],
      [r, t],
      [l, t],
      [l, b],
    ].map((p, i) => xy(p) + (i ? 'D01*' : 'D02*')),
    'D11*',
    ...marks.map((p) => xy(p) + 'D03*'),
    'M02*',
    '',
  ].join('\n');
}
export function wrap({ width, height, box, path, marks }, data, back = false) {
  const [x, y, w, h] = box;
  const head = `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="${width}mm" height="${height}mm" viewBox="${box.join(' ')}" version="1.1"`;
  if (!data) return head + `><path d="${path}" stroke="#00aa00" fill="none" stroke-width="0.1"/></svg>`;
  assert(data.startsWith('data:image/png;base64,'));
  const transform = back ? `scale(-1 1) translate(${f(-2 * x - w)} 0)` : 'scale(1 1) translate(0 0)';
  return (
    head +
    ` boardBox="${box.join(' ')}" mark-points="${marks.flat().map(units).join(' ')}"><g transform="${transform}"><image x="${x}" y="${y}" width="${w}" height="${h}" preserveAspectRatio="none" xlink:href="${data}"/></g></svg>`
  );
}
export function seal(svg, key) {
  const secret = randomBytes(16),
    nonce = randomBytes(16);
  const cipher = createCipheriv('aes-128-gcm', secret, nonce);
  const rsa = (b) => publicEncrypt({ key, oaepHash: 'sha256' }, b);
  return Buffer.concat([rsa(secret), rsa(nonce), cipher.update(svg), cipher.final(), cipher.getAuthTag()]);
}
export function openSample(buf, key) {
  const unwrap = (start) => privateDecrypt({ key, oaepHash: 'sha256' }, buf.subarray(start, start + 256));
  const dec = createDecipheriv('aes-128-gcm', unwrap(0), unwrap(256));
  dec.setAuthTag(buf.subarray(-16));
  return Buffer.concat([dec.update(buf.subarray(512, -16)), dec.final()]).toString();
}

export async function capturePlates(base, project) {
  const origin = new URL(base);
  assert(origin.protocol === 'http:' && ['localhost', '127.0.0.1'].includes(origin.hostname));
  assert(project, 'Expected a project ID');
  const api = origin.origin + '/api/v1/projects/' + encodeURIComponent(project) + '/board/artwork';
  async function registration() {
    const r = await fetch(api, {
      method: 'POST',
      redirect: 'error',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action: 'registration' }),
    });
    assert(r.ok, 'Registration unavailable: ' + r.status);
    const reg = await r.json();
    assert.deepEqual(reg.problems, []);
    assert.deepEqual(reg.issues, []);
    return reg;
  }
  const reg = await registration(),
    geom = frame(reg);
  const checks = await fetch(api.replace(/artwork$/, 'design-check'), { redirect: 'error' });
  assert(checks.ok, 'Board DRC unavailable');
  const {
    report: { issues },
  } = await checks.json();
  const drc = {};
  for (const i of issues) if (i.severity === 'error') drc[i.code] = (drc[i.code] ?? 0) + 1;
  const browser = await chromium.launch();
  const faces = [];
  try {
    const page = await browser.newPage();
    await page.route('**/*', (route) => {
      const u = new URL(route.request().url());
      return u.origin === origin.origin || ['blob:', 'data:'].includes(u.protocol)
        ? route.continue()
        : route.abort();
    });
    await page.addInitScript(() => localStorage.setItem('air-eda.language', 'en'));
    await page.goto(origin.origin + '/?project=' + encodeURIComponent(project) + '&view=pcb');
    await page.locator('button[title*="Board setup"]').first().click();
    await page.locator('.pcb-setup-body .silk-open').click();
    const panel = page.locator('.silk-panel');
    await panel.locator('svg').waitFor();
    for (const back of [false, true]) {
      await panel.getByRole('button', { name: back ? 'Back' : 'Front', exact: true }).click();
      const face = await panel.locator('svg').evaluate(
        async (node, { view, back }) => {
          const svg = node.cloneNode(true);
          if (view.some((n, i) => Math.abs(n - Number(svg.getAttribute('viewBox').split(' ')[i])) > 0.001))
            throw Error('Outline mismatch');
          const group = svg.querySelector(':scope > g[mask]');
          if (!group || group.hasAttribute('transform') !== back) throw Error('Unexpected print orientation');
          const canvas = document.createElement('canvas');
          canvas.width = Math.ceil((view[2] * 600) / 254);
          canvas.height = Math.ceil((view[3] * 600) / 254);
          if (canvas.width * canvas.height > 32000000) throw Error('Proof exceeds raster limit');
          const ctx = canvas.getContext('2d');
          const render = async () => {
            const image = new Image();
            image.src =
              'data:image/svg+xml;charset=utf-8,' +
              encodeURIComponent(new XMLSerializer().serializeToString(svg));
            await image.decode();
            ctx.clearRect(0, 0, canvas.width, canvas.height);
            ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
            return canvas.toDataURL();
          };
          const proof = await render();
          group.removeAttribute('transform');
          return { raw: await render(), proof, width: canvas.width, height: canvas.height };
        },
        { view: geom.view, back },
      );
      const svg = wrap(geom, face.raw, back);
      const diff = await page.evaluate(
        async ({ svg, face }) => {
          const pixels = async (src) => {
            const img = new Image();
            img.src = src;
            await img.decode();
            const c = document.createElement('canvas');
            c.width = face.width;
            c.height = face.height;
            const ctx = c.getContext('2d');
            ctx.drawImage(img, 0, 0, c.width, c.height);
            return ctx.getImageData(0, 0, c.width, c.height).data;
          };
          const a = await pixels(face.proof),
            b = await pixels('data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg));
          let sum = 0;
          for (let i = 0; i < a.length; i++) sum += Math.abs(a[i] - b[i]);
          return sum / a.length;
        },
        { svg, face },
      );
      assert(diff < 2, 'Image round trip failed: ' + diff);
      faces.push({ svg, diff, raw: face.raw, proof: Buffer.from(face.proof.split(',')[1], 'base64') });
    }
    assert.equal((await registration()).revision, reg.revision, 'Board changed during rendering');
  } finally {
    await browser.close();
  }
  return { reg, geom, drc, faces };
}

async function run(base, project, out, pem) {
  assert(out, 'Expected localhost URL, project ID and new output folder');
  const { reg, geom, drc, faces } = await capturePlates(base, project);
  const local = generateKeyPairSync('rsa', { modulusLength: 2048 });
  const key = pem ? createPublicKey(await readFile(pem)) : local.publicKey;
  assert(key.asymmetricKeyType === 'rsa' && key.asymmetricKeyDetails.modulusLength === 2048);
  const payload = [...faces.map((a) => a.svg), wrap(geom)].map((svg) => {
    const test = seal(svg, local.publicKey);
    assert.equal(openSample(test, local.privateKey), svg);
    return pem ? seal(svg, key) : test;
  });
  payload.push(Buffer.from(marker(geom)));
  const report = {
    project,
    revision: reg.revision,
    production: false,
    drcErrors: drc,
    localTestKey: !pem,
    publicKeyFingerprint: digest(key.export({ type: 'spki', format: 'der' })),
    origin: reg.origin,
    marks: geom.marks,
    box: geom.box,
    width: geom.width,
    height: geom.height,
    meanChannelError: faces.map((a) => a.diff),
    files: names.map((name, i) => ({
      name: 'Fabrication_Colorful' + name,
      bytes: payload[i].length,
      sha256: digest(payload[i]),
    })),
  };
  await mkdir(out);
  for (const [i, file] of report.files.entries()) await writeFile(join(out, file.name), payload[i]);
  for (const [i, side] of ['front', 'back'].entries())
    await writeFile(join(out, side + '.png'), faces[i].proof);
  await writeFile(join(out, 'NOT-FOR-PRODUCTION.json'), JSON.stringify(report, null, 2));
  console.log(JSON.stringify(report));
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  await run(...process.argv.slice(2));
