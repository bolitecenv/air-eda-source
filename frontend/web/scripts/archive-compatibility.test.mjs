import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { verifyProjectCompatibility } from './archive-compatibility.mjs';

test('a release requires matching archive readers and uses only health requests', async t => {
  async function api(state) {
    const server = createServer((req, res) => {
      assert.equal(req.method, 'GET');
      assert.equal(req.url, '/health');
      res.end(JSON.stringify(state));
    }).listen(0, '127.0.0.1');
    await once(server, 'listening');
    t.after(() => server.close());
    return 'http://127.0.0.1:' + server.address().port;
  }
  const desktop = await api({ project_archive: 'a'.repeat(64) });
  const state = {};
  const cloud = await api(state);
  await assert.rejects(verifyProjectCompatibility(desktop, cloud), /unavailable/);
  state.project_archive = 'b'.repeat(64);
  await assert.rejects(verifyProjectCompatibility(desktop, cloud), /Deploy/);
  state.project_archive = 'a'.repeat(64);
  await verifyProjectCompatibility(desktop, cloud);
});
