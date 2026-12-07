// Regenerate offline after changing the desktop mark or bundled RC board illustration.
// Requires frontend/web’s Playwright Chromium and Python 3 with Pillow.
import { createRequire } from 'node:module';
import { execFileSync } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

const resolve = file => fileURLToPath(new URL(file, import.meta.url));
const { chromium } = createRequire(resolve('../../frontend/web/package.json'))('@playwright/test');
const svg = async name => 'data:image/svg+xml;base64,' +
  (await readFile(resolve('../../frontend/web/src/local/' + name))).toString('base64');
const mark = await svg('desktop-mark.svg');
const board = await svg('rc-preview.svg');
const browser = await chromium.launch();
try {
  const page = await browser.newPage({ deviceScaleFactor: 1 });
  async function render(width, height, html, output) {
    await page.setViewportSize({ width, height });
    await page.setContent('<style>*{box-sizing:border-box}html,body{margin:0}html{color-scheme:light}body{font-family:Inter,Arial,sans-serif}img{display:block}</style>' + html);
    await page.evaluate(async () => Promise.all([...document.images].map(img => img.decode())));
    return page.screenshot({ omitBackground: true, path: output && resolve(output) });
  }
  await render(1024, 1024, `<img width="1024" height="1024" src="${mark}">`, '../icon.png');
  // NSIS also reads the classic DIB entries when selecting a small banner icon.
  execFileSync('python3', ['-c',
    'from PIL import Image; import sys; Image.open(sys.argv[1]).save(sys.argv[2],sizes=[(n,n) for n in (16,24,32,48,64,128,256)],bitmap_format="bmp")',
    resolve('../icon.png'), resolve('installer.ico')]);

  await render(640, 392, `
    <style>
      body {background:#fafbfa}
      header {position:relative;height:166px;overflow:hidden;background:#eef1ec;color:#202b27}
      .brand {display:flex;align-items:center;gap:12px;margin:39px 0 0 38px;font-size:44px;letter-spacing:-3px}
      .brand img {width:50px}.brand b {font-weight:700}.brand span {font-weight:400}
      p {margin:10px 0 0 40px;font-size:15px;color:#53635b}
      .board {position:absolute;right:-12px;top:-12px;width:325px}
      .drop {position:absolute;top:191px;width:122px;height:148px;border:1px solid #d0d8d2;border-radius:16px}
      .arrow {position:absolute;left:291px;top:245px;width:53px;height:20px}
    </style>
    <header><div class="brand"><img src="${mark}"><span><b>AIR</b>eda</span></div>
      <p>Schematic &amp; PCB editor</p><img class="board" src="${board}"></header>
    <div class="drop" style="left:106px"></div><div class="drop" style="left:412px"></div>
    <svg class="arrow" viewBox="0 0 53 20"><path d="M2 10h46m-9-8 9 8-9 8" fill="none" stroke="#235c49" stroke-width="2.5" stroke-linejoin="round"/></svg>`,
    'disk-image.png');
  // Leave the native Installer's step list and body clear in light and dark mode.
  await render(160, 100, `<img src="${board}" style="width:154px;opacity:.32">`, 'package-background.png');
} finally {
  await browser.close();
}
