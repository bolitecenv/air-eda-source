import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

// The netlist exactly as sim-netlist-rs emits it for an NPN LED switch.
const ledSwitch = {
  ok: true,
  netlist: `* AIR-eda circuit simulation
* ground net GND = node 0
.model AIR_GENERIC_LED D(Is=1e-19 N=1.8 Rs=2)
.model AIR_GENERIC_NPN NPN(Is=1e-14 Bf=100 Vaf=100 Cje=5e-12 Cjc=3e-12 Tf=0.3e-9)
D_D1 N_LED_A N_LED_K AIR_GENERIC_LED
Q_Q1 N_LED_K N_BASE 0 AIR_GENERIC_NPN
R_R1 N_CTRL N_BASE 1e3
R_R2 N__5V N_LED_A 3.3e2
V_V5 N__5V 0 DC 5e0
V_CTRL N_CTRL 0 DC 3.3e0
.op
.end
`,
  nodes: [
    { node: '0', net: 'GND' }, { node: 'N__5V', net: '+5V' }, { node: 'N_BASE', net: 'BASE' },
    { node: 'N_CTRL', net: 'CTRL' }, { node: 'N_LED_A', net: 'LED_A' }, { node: 'N_LED_K', net: 'LED_K' },
  ],
  elements: [
    { name: 'D_D1', kind: 'diode', refdes: 'D1', nets: ['LED_A', 'LED_K'] },
    { name: 'Q_Q1', kind: 'bjt', refdes: 'Q1', nets: ['LED_K', 'BASE', 'GND'] },
    { name: 'R_R1', kind: 'resistor', refdes: 'R1', nets: ['CTRL', 'BASE'], value: 1000 },
    { name: 'R_R2', kind: 'resistor', refdes: 'R2', nets: ['+5V', 'LED_A'], value: 330 },
    { name: 'V_V5', kind: 'voltage_source', source_id: 'v5', nets: ['+5V', 'GND'] },
    { name: 'V_CTRL', kind: 'voltage_source', source_id: 'ctrl', nets: ['CTRL', 'GND'] },
  ],
  models_used: ['AIR_GENERIC_LED', 'AIR_GENERIC_NPN'],
  diagnostics: [{ severity: 'warning', code: 'SIM_GENERIC_MODEL', message: 'uses generic model', refdes: 'Q1' }],
};
const opSettings = { ground_net: 'GND', sources: [], analysis: { kind: 'operating_point' } };

function view(netlist, settings = opSettings) {
  return { revision: '42', saved: true, settings, nets: ['+5V', 'BASE', 'CTRL', 'GND', 'LED_A', 'LED_K'], models: [], netlist };
}

test('circuit simulation tools run the circuit simulator over MCP stdio and summarise in schematic terms', async () => {
  const calls = [];
  const server = createServer(async (req, res) => {
    const chunks = []; for await (const chunk of req) chunks.push(chunk);
    const raw = Buffer.concat(chunks).toString();
    const body = raw ? JSON.parse(raw) : null;
    calls.push({ method: req.method, url: req.url, body });
    res.setHeader('content-type', 'application/json');
    if (req.url.startsWith('/api/v1/projects/broken/')) {
      res.end(JSON.stringify(view({ ...ledSwitch, ok: false, diagnostics: [{ severity: 'error', code: 'SIM_MODEL_REQUIRED', message: 'no model', refdes: 'Q1' }] })));
      return;
    }
    if (req.method === 'POST') {
      const analysis = body.settings.analysis;
      const card = analysis.kind === 'transient' ? `.tran ${analysis.step_s} ${analysis.stop_s}` : '.op';
      const netlist = ledSwitch.netlist
        .replace('V_CTRL N_CTRL 0 DC 3.3e0', 'V_CTRL N_CTRL 0 PULSE(0 3.3 1e-6 1e-8 1e-8 5e-6 1e-5)')
        .replace('.op', card);
      res.end(JSON.stringify(view({ ...ledSwitch, netlist }, body.settings)));
      return;
    }
    res.end(JSON.stringify(req.method === 'PUT' ? { ...view(ledSwitch), revision: '43' } : view(ledSwitch)));
  });
  server.listen(0, '127.0.0.1'); await once(server, 'listening');
  const client = new Client({ name: 'circuit-simulation-test', version: '1' });
  const transport = new StdioClientTransport({
    command: process.execPath,
    args: [fileURLToPath(new URL('../dist/index.js', import.meta.url))],
    env: { ...process.env, AIR_EDA_API_BASE: `http://127.0.0.1:${server.address().port}` },
    stderr: 'pipe',
  });
  const call = async (name, args) => client.callTool({ name, arguments: args });
  try {
    await client.connect(transport);

    const setup = JSON.parse((await call('get_circuit_simulation', { project_id: 'demo' })).content[0].text);
    assert.equal(setup.revision, '42');
    assert.equal(calls.at(-1).url, '/api/v1/projects/demo/simulation');

    const settings = { ground_net: 'GND', sources: [{ id: 'v5', name: 'V5', kind: 'voltage', positive_net: '+5V', waveform: { shape: 'dc', value: 5 } }], analysis: { kind: 'operating_point' } };
    await call('set_circuit_simulation', { project_id: 'demo', expected_revision: '42', settings });
    assert.equal(calls.at(-1).method, 'PUT');
    assert.deepEqual(calls.at(-1).body.expected_revision, '42');
    assert.equal(calls.at(-1).body.settings.sources[0].positive_net, '+5V');

    // Operating point from the saved setup: the stdio channel must survive
    // whatever the engine prints, and numbers come back per net and refdes.
    const op = await call('run_circuit_simulation', { project_id: 'demo' });
    assert.notEqual(op.isError, true, op.content[0].text);
    const summary = JSON.parse(op.content[0].text);
    assert.equal(summary.status, 'completed');
    assert.equal(summary.saved_settings_used, true);
    assert.deepEqual(summary.warnings.map((w) => w.code), ['SIM_GENERIC_MODEL']);
    const v = summary.result.node_voltages;
    assert.equal(v.GND, 0);
    assert.equal(v['+5V'], 5);
    assert.ok(v.BASE > 0.6 && v.BASE < 0.85, `Vbe ${v.BASE}`);
    assert.ok(v.LED_K < 0.3, `Vce ${v.LED_K}`);
    const r2 = summary.result.resistor_currents.find((r) => r.refdes === 'R2');
    assert.ok(r2.current_a > 7e-3 && r2.current_a < 11e-3, `LED current ${r2.current_a}`);
    const supply = summary.result.device_currents.find((c) => c.refdes === 'V_V5');
    assert.ok(Math.abs(supply.value_a - r2.current_a) < 1e-6, 'the 5 V source supplies the LED branch');
    assert.ok(summary.result.device_currents.some((c) => c.quantity === 'IC(Q1)'));
    assert.ok(!summary.result.device_currents.some((c) => c.quantity.startsWith('IS(')));

    // Transient from an unsaved draft, limited to two nets.
    const draft = { ...settings, analysis: { kind: 'transient', step_s: 1e-8, stop_s: 2e-5 } };
    const tran = JSON.parse((await call('run_circuit_simulation', { project_id: 'demo', settings: draft, nets: ['LED_K', 'CTRL'], max_samples: 20 })).content[0].text);
    assert.equal(calls.at(-1).url, '/api/v1/projects/demo/simulation/netlist');
    assert.equal(tran.saved_settings_used, false);
    assert.equal(tran.result.x.name, 'time');
    assert.deepEqual(tran.result.traces.map((t) => t.label).sort(), ['V(CTRL)', 'V(LED_K)']);
    const ledK = tran.result.traces.find((t) => t.label === 'V(LED_K)');
    assert.ok(ledK.max > 2.5 && ledK.min < 0.3, JSON.stringify(ledK));
    assert.ok(tran.result.samples.x.length <= 21);
    assert.equal(tran.result.samples['V(LED_K)'].length, tran.result.samples.x.length);

    const tooBig = await call('run_circuit_simulation', { project_id: 'demo', settings: { ...settings, analysis: { kind: 'transient', step_s: 1e-9, stop_s: 1 } } });
    assert.equal(tooBig.isError, true);
    assert.match(tooBig.content[0].text, /limited to 200000/);

    const blocked = await call('run_circuit_simulation', { project_id: 'broken' });
    assert.equal(blocked.isError, true);
    const reason = JSON.parse(blocked.content[0].text);
    assert.equal(reason.status, 'blocked');
    assert.equal(reason.errors[0].code, 'SIM_MODEL_REQUIRED');
  } finally {
    await client.close(); server.closeAllConnections(); await new Promise((resolve) => server.close(resolve));
  }
});
