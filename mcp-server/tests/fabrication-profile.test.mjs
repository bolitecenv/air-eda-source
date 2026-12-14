import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

test('HDI candidates follow the saved layer count and fail closed on stale selection', async () => {
  const writes = [];
  const server = createServer(async (req, res) => {
    let body = '';
    for await (const chunk of req) body += chunk;
    if (req.method === 'PUT') writes.push(JSON.parse(body));
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({ layer_count: 12, via_in_pad_plan: 'unspecified' }));
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const client = new Client({ name: 'profile-test', version: '1' });
  try {
    await client.connect(
      new StdioClientTransport({
        command: process.execPath,
        args: [fileURLToPath(new URL('../dist/index.js', import.meta.url))],
        env: { ...process.env, AIR_EDA_API_BASE: `http://127.0.0.1:${server.address().port}` },
        stderr: 'pipe',
      }),
    );
    const list = await client.callTool({
      name: 'list_fabrication_profiles',
      arguments: { project_id: 'p', minimum_hdi_steps: 2 },
    });
    const { candidates } = JSON.parse(list.content[0].text);
    assert.deepEqual(
      candidates.map((c) => c.build_up),
      ['2+8+2', '3+6+3'],
    );
    const apply = (fabrication_profile) =>
      client.callTool({
        name: 'update_design_rules_config',
        arguments: { project_id: 'p', config: { fabrication_profile } },
      });
    const profile = candidates[0].fabrication_profile;
    assert.ok(!(await apply(profile)).isError);
    assert.equal((await apply({ ...profile, layer_count: 8 })).isError, true);
    assert.deepEqual(writes, [{ fabrication_profile: profile }]);
  } finally {
    await client.close();
    server.close();
  }
});
