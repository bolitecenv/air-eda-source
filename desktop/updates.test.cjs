const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { createHash } = require('node:crypto');
const { packageName, findUpdate, download, verifyFile } = require('./updates.cjs');
const bytes = Buffer.from('example installer');
const sha256 = createHash('sha256').update(bytes).digest('hex');
const name = packageName('darwin','arm64');
const asset = { state:'uploaded', name, size:bytes.length, digest:'sha256:' + sha256 };
function release(tag_name, extra) { return { tag_name, assets:[asset], ...extra }; }
test('compare numeric versions, channels, draft state, architecture and complete assets', async () => {
  const rows = [release('v0.1.100',{draft:true}), release('v0.1.9'), release('v0.1.19',{assets:[]}),
    release('v0.1.18',{prerelease:true}), release('v0.1.16')];
  const find = (channel, version, pkg = name) => findUpdate({ name:pkg, channel, version, request:async()=>Response.json(rows) });
  assert.equal((await find('preview','0.1.14')).version,'0.1.18');
  assert.equal((await find('stable','0.1.14')).version,'0.1.16');
  assert.equal(await find('preview','0.1.18'),undefined);
  assert.equal(await find('stable','0.1.14',packageName('win32','x64')),undefined);
  assert.equal(packageName('linux','arm64'),null);
});
test('reject damaged downloads and damaged cache before launching', async t => {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(),'air-update-'));
  t.after(()=>fs.rm(dir,{recursive:true,force:true}));
  const update = {name, sha256, size:bytes.length,url:'https://example.invalid'};
  const damaged = async()=>new Response(Buffer.alloc(bytes.length));
  await assert.rejects(download(update,dir,damaged),/SHA-256/);
  assert.deepEqual(await fs.readdir(dir),[]);
  const file = await download(update,dir,async()=>new Response(bytes));
  await fs.writeFile(file,'other');
  await assert.rejects(verifyFile(file,update));
  const progressEvents = [];
  assert.equal(await download(update,dir,async()=>new Response(bytes),p=>progressEvents.push(p)),file);
  await verifyFile(file,update);
  assert.ok(progressEvents.length >= 1);
  assert.equal(progressEvents.at(-1).percent, 100);
  assert.equal(progressEvents.at(-1).received, bytes.length);
});
