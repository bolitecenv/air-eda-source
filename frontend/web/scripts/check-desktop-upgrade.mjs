// Run on a disposable runner with the baseline installed at its normal path.
// The real OS installer consumes the file selected and verified by the installed app.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { createReadStream } from 'node:fs';
import { once } from 'node:events';
import { mkdtemp, rm, stat } from 'node:fs/promises';
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import os from 'node:os';
import { _electron as electron, expect } from '@playwright/test';
import { checkCodexMcp } from './check-codex-mcp.mjs';

const [exe, asset, version] = process.argv.slice(2);
const temp = await mkdtemp(path.join(os.tmpdir(), 'air-eda-upgrade-'));
const hash = createHash('sha256');
for await (const chunk of createReadStream(asset)) hash.update(chunk);
const digest = hash.digest('hex');
const name = path.basename(asset);
const size = (await stat(asset)).size;
const feed = [{tag_name:'v'+version, prerelease:true, draft:false, body:'Desktop upgrade fixture',
  assets:[{name, state:'uploaded', size, digest:'sha256:'+digest}]}];
let received;
const server = createServer(async(req,res) => {
  if (req.url === '/feed') res.end(JSON.stringify(feed));
  else if (req.url === '/installer') createReadStream(asset).pipe(res);
  else if (req.url === '/handoff' && req.method === 'POST') {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    received = Buffer.concat(chunks).toString();
    res.end();
  } else res.writeHead(404).end();
});
server.listen(0,'127.0.0.1');
await once(server,'listening');
const fixture = 'http://127.0.0.1:'+server.address().port;
const probe = createServer().listen(0,'127.0.0.1');
await once(probe,'listening');
const port = probe.address().port;
await new Promise(resolve=>probe.close(resolve));
let app;
async function launch() {
  app = await electron.launch({ executablePath:exe, args:['--user-data-dir='+path.join(temp,'profile')],
    env:{ ...process.env, AIR_EDA_DATA_DIR:path.join(temp,'projects'), AIR_EDA_API_PORT:String(port) }, timeout:90000 });
  const page = await app.firstWindow();
  await page.waitForURL('http://127.0.0.1:'+port+'/**');
  return page;
}
try {
  let page = await launch();
  assert.equal(await app.evaluate(({app})=>app.getVersion()),'0.0.0');
  await page.getByRole('button',{name:'サンプルを開く'}).click();
  await page.waitForURL(/\?project=.+/);
  const id = new URL(page.url()).searchParams.get('project');
  const origin = new URL(page.url()).origin;
  const project = async () => (await fetch(origin+'/api/v1/projects/'+id)).json();
  const before = await project();
  const toml = await app.evaluate(({Menu,clipboard})=>{
    let text;
    const original = clipboard.writeText;
    try {
      clipboard.writeText = value => {text = value;};
      Menu.getApplicationMenu().getMenuItemById('copy-mcp-toml').click();
      return text;
    } finally { clipboard.writeText = original; }
  });
  await page.goto(origin);
  // Substitute only the network and the interactive OS confirmation on a CI desktop.
  await app.evaluate(({dialog,shell},base)=>{
    const realFetch = globalThis.fetch.bind(globalThis);
    globalThis.fetch = (url,options) => {
      if (String(url).startsWith('https://api.github.com/repos/bolitecenv/air-eda-source/releases?'))
        return realFetch(base+'/feed',options);
      if (String(url).startsWith('https://github.com/bolitecenv/air-eda-source/releases/download/'))
        return realFetch(base+'/installer',options);
      return realFetch(url,options);
    };
    dialog.showMessageBox = async()=>({response:1});
    shell.openPath = async file => { await realFetch(base+'/handoff',{method:'POST',body:file}); return ''; };
  },fixture);
  await page.getByRole('button',{name:/^v0\.0\.0/}).click();
  const panel = page.getByRole('dialog',{name:'AIR-eda アップデート'});
  await panel.getByRole('button',{name:'プレビュー版を含む'}).click();
  await panel.getByRole('button',{name:'再確認'}).click();
  const card = panel.getByRole('region',{name:'利用可能なアップデート'});
  await expect(card).toContainText('v0.0.0');
  await expect(card).toContainText('v'+version);
  await panel.getByRole('button',{name:'閉じる'}).click();
  const updateButton = page.getByRole('button',{name:/^v0\.0\.0.*更新あり/});
  await expect(updateButton).toBeVisible();
  await updateButton.click();
  await panel.getByRole('button',{name:'v'+version+' をダウンロード'}).click();
  const installButton = panel.getByRole('button',{name:'終了して v'+version+' に更新する'});
  await installButton.waitFor({timeout:120000});
  const closed = app.waitForEvent('close');
  await installButton.click();
  await closed;
  app = null;
  assert.equal(path.basename(received), digest+'-'+name);
  if (process.platform === 'darwin') execFileSync('sudo',['installer','-pkg',received,'-target','/'],{stdio:'inherit'});
  else if (process.platform === 'linux') execFileSync('sudo',['apt-get','install','-y',received],{stdio:'inherit'});
  else execFileSync(received,['/S'],{stdio:'inherit'});

  page = await launch();
  assert.equal(await app.evaluate(({app})=>app.getVersion()),version);
  await page.getByRole('button',{name:'RC ローパスフィルタ',exact:true}).click();
  await page.getByRole('button',{name:'PCB',exact:true}).click();
  await expect(page.locator('.pcb-part-body')).toHaveCount(6);
  await page.getByTitle('Save to Project').click();
  await page.getByRole('button',{name:/^(回路図|Schematic)$/}).click();
  await expect(page.locator('.comp-ref')).toHaveCount(6);
  const after = await project();
  assert.deepEqual(after.schematic,before.schematic);
  assert.deepEqual(after.library,before.library);
  assert.deepEqual(after.board.traces,before.board.traces);
  await checkCodexMcp(process.env.AIR_EDA_CODEX_EXECUTABLE,toml,temp,id);
  console.log('In-place desktop update, saved design and original Codex MCP configuration passed.');
} finally {
  if (app) await app.close();
  server.closeAllConnections();
  server.close();
  await rm(temp,{recursive:true,force:true});
}
