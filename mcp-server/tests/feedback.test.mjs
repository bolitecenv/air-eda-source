import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

test('feedback tools submit and list via the backend', async () => {
  const calls = [];
  const server = createServer(async (req, res) => {
    let body = '';
    for await (const part of req) body += part;
    calls.push({ method: req.method, url: req.url, body: body && JSON.parse(body) });
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify(req.method === 'POST' ? { id: 1, message: '改善してほしい' } : { feedback: [{ id: 1 }] }));
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const client = new Client({ name: 'feedback-test', version: '1' });
  const transport = new StdioClientTransport({ command: process.execPath,
    args: [fileURLToPath(new URL('../dist/index.js', import.meta.url))],
    env: { ...process.env, AIR_EDA_API_BASE: `http://127.0.0.1:${server.address().port}` }, stderr: 'pipe' });
  try {
    await client.connect(transport);
    const submitted = await client.callTool({ name: 'submit_feedback', arguments: { category: 'feature', message: '改善してほしい', project_id: 'p 1' } });
    assert.equal(JSON.parse(submitted.content[0].text).id, 1);
    assert.deepEqual(calls[0], { method: 'POST', url: '/api/v1/feedback', body: { category: 'feature', message: '改善してほしい', project_id: 'p 1' } });
    const listed = await client.callTool({ name: 'list_feedback', arguments: { project_id: 'p 1', limit: 5, before_id: 12 } });
    assert.equal(JSON.parse(listed.content[0].text).feedback[0].id, 1);
    assert.equal(calls[1].url, '/api/v1/feedback?limit=5&before_id=12&project_id=p+1');
    const invalid = await client.callTool({ name: 'submit_feedback', arguments: { category: 'bug', message: '  ' } });
    assert.equal(invalid.isError, true);
    assert.equal(calls.length, 2);
  } finally {
    await client.close();
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  }
});
