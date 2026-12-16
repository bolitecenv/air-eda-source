// Runs only on a disposable loopback API. Pass the API binary and optionally two project ZIPs.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { once } from "node:events";
import net from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as wait } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/client";
import { StdioClientTransport } from "@modelcontextprotocol/client/stdio";

const [binary, archive] = process.argv.slice(2);
assert(
  binary && archive,
  "Usage: node scripts/check-smart-schematic.mjs API_BINARY HIERARCHICAL_ZIP",
);
const tmp = await mkdtemp(join(tmpdir(), "air-smart-"));
const probe = net.createServer().listen(0, "127.0.0.1");
await once(probe, "listening");
const port = probe.address().port;
await new Promise((done) => probe.close(done));
const base = "http://127.0.0.1:" + port;
const api = spawn(resolve(binary), [], {
  cwd: tmp,
  env: {
    PATH: process.env.PATH,
    AIR_EDA_DATA_DIR: tmp,
    AIR_EDA_API_PORT: String(port),
    AIR_EDA_API_HOST: "127.0.0.1",
    AIR_EDA_COMPUTE_SLOTS: "2",
  },
  stdio: "ignore",
});
const clients = [];
async function agent(label, config = {}) {
  const client = new Client({ name: label, version: "1" });
  const transport = new StdioClientTransport({
    command: process.execPath,
    args: [fileURLToPath(new URL("../dist/index.js", import.meta.url))],
    env: {
      PATH: process.env.PATH,
      AIR_EDA_API_BASE: base,
      AIR_EDA_AGENT_ID: label,
      ...config,
    },
    stderr: "pipe",
  });
  await client.connect(transport);
  clients.push(client);
  return async (name, args = {}, error = false) => {
    const r = await client.callTool({ name, arguments: args }, undefined, {
      timeout: 240000,
    });
    const text = r.content[0].text;
    assert.equal(!!r.isError, error, name + " " + text.slice(0, 300));
    return error ? text : JSON.parse(text);
  };
}
async function request(path, body) {
  const raw = Buffer.isBuffer(body);
  const r = await fetch(
    base + "/api/v1/projects" + path,
    body
      ? {
          method: "POST",
          headers: {
            "content-type": raw ? "application/zip" : "application/json",
          },
          body: raw ? body : JSON.stringify(body),
        }
      : {},
  );
  if (!r.ok) throw Error((await r.text()).slice(0, 300));
  return r.json();
}
try {
  for (let n = 0; n < 100; n++) {
    assert.equal(api.exitCode, null);
    if (
      await fetch(base + "/health").then(
        (r) => r.ok,
        () => false,
      )
    )
      break;
    await wait(100);
  }
  assert.equal(api.exitCode, null);

  const project_id = "smart-test";
  await request("/import?project_id=" + project_id, await readFile(archive));
  const load = () => request("/" + project_id);
  const before = await load();
  const run = await agent("layout", { AIR_EDA_PROJECT_ID: project_id });
  const target = { project_id };
  const quality = await run("check_schematic_quality", target);
  assert(quality.safe);
  const preview = await run("preview_schematic_layout", target);
  assert.equal(quality.preview_id, preview.preview_id);
  const groups = await run("group_interface_ports", target);
  assert(groups.length > 0);
  const detail = await run("group_interface_ports", {
    ...target,
    instance_id: groups[0].id,
  });
  assert.equal(detail.length, 1);
  const single = { ...target, module_id: preview.top };
  const compact = await run("preview_schematic_layout", single);
  assert(compact.safe);
  await run("compact_module", { ...single, expected_preview: "stale" }, true);
  assert.deepEqual(await load(), before);
  await run("compact_module", {
    ...single,
    expected_preview: compact.preview_id,
  });
  const afterSingle = await load();
  for (const [id, m] of Object.entries(before.schematic.modules)) {
    if (id !== preview.top)
      assert.deepEqual(afterSingle.schematic.modules[id], m);
  }
  assert.notDeepEqual(afterSingle.schematic.layout, before.schematic.layout);
  await run(
    "arrange_schematic_smart",
    { ...target, expected_preview: preview.preview_id },
    true,
  );
  const updated = await run("preview_schematic_layout", target);
  assert(updated.safe);
  const applied = await run("arrange_schematic_smart", {
    ...target,
    expected_preview: updated.preview_id,
  });
  assert(applied.applied);
  const nav = await run("get_sheet_navigation", target);
  const plan = await run("suggest_sheet_folders", target);
  assert.deepEqual(plan.suggestion, nav.suggestion);
  assert.equal(nav.top_module_id, preview.top);
  const update = {...target, expected_revision: nav.revision, navigation: plan.suggestion};
  for (const ids of [[], [preview.top]]) {
    await run("set_sheet_navigation", {...update, navigation:{folders:[],unfiled:ids}}, true);
  }
  await run("set_sheet_navigation", update);
  await run("set_sheet_navigation", update, true);
  assert.deepEqual((await run("get_sheet_navigation",target)).navigation, plan.suggestion);
  const saved = await load();
  assert.deepEqual(saved.board, before.board);
  assert.deepEqual(saved.schematic.nets, before.schematic.nets);
  for (const [id, m] of Object.entries(before.schematic.modules)) {
    const { layout, ...electrical } = m;
    const { layout: newLayout, ...actual } = saved.schematic.modules[id];
    assert.deepEqual(actual, electrical);
    assert.deepEqual(newLayout.wires, layout.wires);
  }
  console.log(
    "Checked",
    applied.count,
    "sheets,",
    groups.length,
    "blocks, stale refusal, identical endpoints and board",
  );
} finally {
  await Promise.allSettled(clients.map((c) => c.close()));
  if (api.exitCode === null) {
    const exit = once(api, "exit");
    api.kill();
    await exit;
  }
  await rm(tmp, { recursive: true, force: true });
}
