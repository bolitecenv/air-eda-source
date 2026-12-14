import assert from 'node:assert/strict';
import { test } from 'node:test';
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { parse as parseYaml } from 'yaml';

// Raw JSON-RPC over stdio, deliberately SDK-independent: this pins the SEP-2640
// wire shapes a host sees, not whatever our SDK version happens to wrap them in.
function connect() {
  const child = spawn(process.execPath, [fileURLToPath(new URL('../dist/index.js', import.meta.url))], {
    stdio: ['pipe', 'pipe', 'ignore'],
  });
  let buffer = '';
  let nextId = 0;
  const waiters = new Map();
  child.stdout.on('data', (chunk) => {
    buffer += chunk;
    let newline;
    while ((newline = buffer.indexOf('\n')) >= 0) {
      const message = JSON.parse(buffer.slice(0, newline));
      buffer = buffer.slice(newline + 1);
      waiters.get(message.id)?.(message);
    }
  });
  const rpc = (method, params = {}) => new Promise((resolve) => {
    const id = ++nextId;
    waiters.set(id, resolve);
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });
  return { rpc, notify: (method) => child.stdin.write(JSON.stringify({ jsonrpc: '2.0', method }) + '\n'), close: () => child.kill() };
}

test('workflow skills are served per SEP-2640 with verifiable digests', async () => {
  const { rpc, notify, close } = connect();
  try {
    const init = await rpc('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'skills-test', version: '1' } });
    notify('notifications/initialized');
    assert.deepEqual(init.result.capabilities.extensions, { 'io.modelcontextprotocol/skills': {} });
    assert.ok(init.result.capabilities.resources, 'skills extension requires the resources capability');

    const { skills } = (await rpc('skills/list')).result;
    assert.ok(skills.length >= 4);
    for (const skill of skills) {
      assert.match(skill.uri, /^skill:\/\/([a-z0-9-]+\/)*[a-z0-9-]+\/SKILL\.md$/);
      assert.equal(skill.uri.split('/').at(-2), skill.frontmatter.name, 'final skill-path segment is the name');
      assert.ok(skill.resources.some((r) => r.uri === skill.uri), 'resources lists SKILL.md itself');
      assert.ok(init.result.instructions.includes(skill.uri), 'instructions point at every skill');

      for (const resource of skill.resources) {
        const [content] = (await rpc('resources/read', { uri: resource.uri })).result.contents;
        const bytes = content.text !== undefined ? Buffer.from(content.text, 'utf8') : Buffer.from(content.blob, 'base64');
        assert.equal(bytes.length, resource.size, `${resource.uri} size`);
        assert.equal(`sha256:${createHash('sha256').update(bytes).digest('hex')}`, resource.digest, `${resource.uri} digest`);
        if (resource.uri === skill.uri) {
          const frontmatter = parseYaml(/^---\n([\s\S]*?)\n---\n/.exec(bytes.toString('utf8'))[1]);
          assert.deepEqual(frontmatter, skill.frontmatter, 'listed frontmatter is verbatim');
        }
      }

      const got = (await rpc('skills/get', { uri: skill.uri })).result.skill;
      assert.deepEqual(got, skill);
    }

    const unknown = await rpc('skills/get', { uri: 'skill://no-such-skill/SKILL.md' });
    assert.equal(unknown.error.code, -32602);
  } finally {
    close();
  }
});

test('tool-only clients discover the QRB2210 workflow and can read only bundled text',async()=>{
  const {rpc,notify,close}=connect();
  try {
    await rpc('initialize',{protocolVersion:'2025-06-18',capabilities:{},clientInfo:{name:'tools-only',version:'1'}});
    notify('notifications/initialized');
    const call=async(name,args={})=>(await rpc('tools/call',{name,arguments:args})).result;
    const parse=r=>JSON.parse(r.content[0].text);
    const list=parse(await call('list_skills'));
    assert.match(list.revision,/^sha256:[a-f0-9]{64}$/);
    const names=new Set(list.skills.map(s=>s.name));
    const qrb=parse(await call('read_skill',{name:'air-eda-qrb2210'}));
    assert.equal(qrb.revision,list.revision);
    assert.match(qrb.text,/1,420/);
    for(const topic of ['manufacturing-profile','hdi-design','length-matching','power-integrity','routing-recovery']){
      const name='air-eda-'+topic;
      assert.ok(names.has(name));
      const uri='skill://'+name+'/SKILL.md';
      assert.ok(qrb.text.includes(uri));
      const file=parse(await call('read_skill',{name:uri}));
      assert.equal(file.text,(await rpc('resources/read',{uri})).result.contents[0].text);
    }
    const name='air-eda-board-workflow';
    const reference='references/bga-fanout.md';
    const ref=parse(await call('read_skill',{name,reference}));
    assert.equal(ref.uri,'skill://'+name+'/'+reference);
    for(const reference of ['../../package.json','/etc/hosts','skill://air-eda-qrb2210/SKILL.md']){
      assert.equal((await call('read_skill',{name,reference})).isError,true);
    }
    assert.equal((await call('read_skill',{name:'missing'})).isError,true);
  }finally{close()}
});
