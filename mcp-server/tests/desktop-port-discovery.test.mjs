import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

function startStubServer(label) {
  return new Promise((resolve) => {
    const server = http.createServer((req, res) => {
      if (req.url === '/api/v1/projects') {
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end(JSON.stringify([{ id: label, name: label, component_count: 1, net_count: 1, board_part_count: 0, updated_at: 1 }]));
        return;
      }
      res.writeHead(404, { 'content-type': 'application/json' });
      res.end(JSON.stringify({ error: 'not found' }));
    });
    server.listen(0, '127.0.0.1', () => resolve(server));
  });
}

test('MCP follows live AIR-eda Desktop port via AIR_EDA_DESKTOP_STATE across server restarts', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'air-eda-mcp-port-'));
  const statePath = path.join(dir, 'active-server.json');
  const serverA = await startStubServer('proj-from-port-A');
  const serverB = await startStubServer('proj-from-port-B');
  const portA = serverA.address().port;
  const portB = serverB.address().port;

  fs.writeFileSync(statePath, JSON.stringify({ origin: `http://127.0.0.1:${portA}`, pid: process.pid }));

  const transport = new StdioClientTransport({
    command: process.execPath,
    args: [fileURLToPath(new URL('../dist/index.js', import.meta.url))],
    env: {
      ...process.env,
      AIR_EDA_API_BASE: `http://127.0.0.1:${portA}`,
      AIR_EDA_DESKTOP_STATE: statePath,
    },
    stderr: 'pipe',
  });
  const client = new Client({ name: 'port-discovery-test', version: '1.0.0' });
  try {
    await client.connect(transport);
    const first = await client.callTool({ name: 'list_projects', arguments: {} });
    assert.match(first.content[0].text, /proj-from-port-A/);

    // Simulate AIR-eda Desktop restarting on a new ephemeral port without restarting MCP!
    fs.writeFileSync(statePath, JSON.stringify({ origin: `http://127.0.0.1:${portB}`, pid: process.pid }));
    const second = await client.callTool({ name: 'list_projects', arguments: {} });
    assert.match(second.content[0].text, /proj-from-port-B/);
  } finally {
    await client.close();
    serverA.close();
    serverB.close();
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
