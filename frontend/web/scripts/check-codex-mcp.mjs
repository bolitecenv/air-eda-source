// Optional installed-app test with the real Codex client. No account or model call is needed.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { createInterface } from 'node:readline';

export async function checkCodexMcp(executable, toml, directory, projectId) {
  const home = path.join(directory, 'codex-home');
  await mkdir(home);
  await writeFile(path.join(home, 'config.toml'), toml);
  const env = Object.fromEntries(Object.entries(process.env)
    .filter(([key]) => !['PATH', 'NODE_OPTIONS', 'NODE_PATH'].includes(key.toUpperCase())));
  const child = spawn(executable, ['app-server'], {
    cwd: directory,
    env: { ...env, CODEX_HOME: home, PATH: directory },
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  const closed = once(child, 'close');
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const timeout = setTimeout(() => child.kill(), 60000);
  const send = message => child.stdin.write(JSON.stringify(message) + '\n');
  let id = 0;
  async function rpc(method, params) {
    send({ id: ++id, method, params });
    for (;;) {
      const line = await lines.next();
      assert.ok(!line.done, 'Codex exited before replying to ' + method);
      const message = JSON.parse(line.value);
      if (message.id !== id) continue;
      assert.ok(!message.error, JSON.stringify(message.error));
      return message.result;
    }
  }
  try {
    const hello = await rpc('initialize', { clientInfo: { name: 'air-eda-test', version: '1' },
      capabilities: { experimentalApi: true } });
    send({ method: 'initialized' });
    const { thread } = await rpc('thread/start', {
      cwd: directory, ephemeral: true, approvalPolicy: 'never', sandbox: 'read-only',
    });
    const status = await rpc('mcpServerStatus/list', { threadId: thread.id });
    const { tools } = status.data.find(row => row.name === 'air-eda-local') ?? {};
    assert.ok(tools?.list_projects && tools?.get_library_part, 'Codex did not discover the desktop tools');
    async function call(tool, args) {
      const result = await rpc('mcpServer/tool/call', {
        threadId: thread.id, server: 'air-eda-local', tool, arguments: args,
      });
      assert.ok(!result.isError, result.content[0]?.text);
      return JSON.parse(result.content[0].text);
    }
    const part = await call('get_library_part', { component_id: 'device_r' });
    assert.equal(part.symbol.pins.length, 2);
    const created = await call('ensure_project', { project_id: 'codex-desktop-test' });
    assert.equal(created.id, 'codex-desktop-test');
    const projects = await call('list_projects', {});
    for (const id of [projectId, created.id]) {
      assert.ok(projects.some(project => project.id === id), 'Missing project ' + id);
    }
    console.log(hello.userAgent, 'discovered', Object.keys(tools).length,
      'tools, read the two-pin resistor, and created and listed', created.id);
  } finally {
    child.stdin.end();
    child.kill();
    try { await closed; } finally { clearTimeout(timeout); }
  }
}
