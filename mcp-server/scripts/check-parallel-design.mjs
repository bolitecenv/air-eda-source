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

const sample = fileURLToPath(
  new URL("../../docs/samples/rc-low-pass.air-eda.zip", import.meta.url),
);
const [binary, a = sample, b = sample] = process.argv.slice(2);
assert(
  binary,
  "Usage: node scripts/check-parallel-design.mjs API_BINARY [ZIP_A ZIP_B]",
);
const tmp = await mkdtemp(join(tmpdir(), "air-parallel-"));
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
const remove = async (id, traces) =>
  request("/" + id + "/changesets", {
    id: "fixture",
    created_at: "now",
    author: "test",
    operations: traces.map((t) => ({ op: "remove_trace", trace_id: t.id })),
  });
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
  const ids = ["alpha", "beta"];
  const inputs = [a, b];
  const runners = await Promise.all(
    ids.map(async (project_id, i) => {
      await request(
        "/import?project_id=" + project_id,
        await readFile(inputs[i]),
      );
      const { board } = await request("/" + project_id);
      const trace = board.traces.find(
        (t) => t.net_name && t.layer === "front_copper" && !t.bulge,
      );
      const baseline = await request("/" + project_id + "/board/connectivity");
      await remove(project_id, [trace]);
      const run = await agent(project_id, { AIR_EDA_PROJECT_ID: project_id });
      await run("get_edit_history", { project_id: ids[1 - i] }, true);
      const cut = await run("get_board_connectivity", { project_id });
      assert(cut.open_connections.length > baseline.open_connections.length);
      console.log(
        project_id,
        "open before / after removal",
        baseline.open_connections.length,
        cut.open_connections.length,
      );
      return {
        run,
        project_id,
        net: trace.net_name,
        open: baseline.open_connections.length,
      };
    }),
  );
  const status = () => runners[0].run("list_agent_sessions");
  assert.equal((await status()).sessions.length, 2);
  await Promise.all(
    runners.map(async ({ run, project_id }) => {
      const style = {
        project_id,
        text: "TEST-" + project_id,
        layer: "back_silkscreen",
        height: 8,
        thickness: 1.5,
      };
      const { revision, item } = await run("find_board_text_space", style);
      await run("add_board_text", {
        ...style,
        x: item.x,
        y: item.y,
        expected_revision: revision,
      });
    }),
  );
  const start = performance.now();
  await Promise.all(
    runners.map(({ run, project_id, net }) =>
      run("auto_route", {
        project_id,
        nets: [net],
        mode: "astar",
        multi_layer: true,
        run_async: true,
      }),
    ),
  );
  const peak = await status();
  console.log("search slots", peak.compute);
  await Promise.all(
    runners.map(async ({ run, project_id, net, open }, i) => {
      let r;
      for (let n = 0; n < 1200; n++) {
        r = await run("get_route_progress", { project_id });
        if (!r.running) break;
        await wait(150);
      }
      assert.equal(r.status, "done", r.message);
      const { board } = await request("/" + project_id);
      const restored = await run("get_board_connectivity", { project_id });
      console.log(
        project_id,
        "open after routing",
        restored.open_connections.length,
      );
      assert(restored.open_connections.length <= open);
      const texts = JSON.stringify(board.texts);
      assert(
        texts.includes("TEST-" + project_id) &&
          !texts.includes("TEST-" + ids[1 - i]),
      );
      console.log(
        project_id,
        net,
        r.elapsed_ms,
        "ms",
        board.traces.length,
        "traces",
        board.vias.length,
        "vias",
      );
      await run("release_agent_project", { project_id });
    }),
  );
  console.log(
    "Parallel wall time",
    Math.round(performance.now() - start),
    "ms",
  );
  assert.equal((await status()).sessions.length, 0);

  const region = await agent("region-test");
  const claim = await region("bind_agent_project", {
    project_id: ids[0],
    scope: { area: [0, 0, 1, 1] },
  });
  const existing = (await request("/alpha")).board.traces.find(
    (t) => t.net_name,
  );
  await region(
    "preview_agent_changes",
    {
      project_id: ids[0],
      base_revision: claim.revision,
      operations: [{ op: "add_trace", trace: { ...existing, id: "outside" } }],
    },
    true,
  );
  await region("release_agent_project", { project_id: ids[0] });
  const project_id = "shared";
  await request("/import?project_id=shared", await readFile(a));
  const { board } = await request("/shared");
  const traces = [
    ...new Map(
      board.traces
        .filter((t) => t.net_name && !t.bulge && t.layer === "front_copper")
        .map((t) => [t.net_name, t]),
    ).values(),
  ].slice(0, 2);
  assert.equal(traces.length, 2);
  await remove(project_id, traces);
  const [x, y] = await Promise.all([agent("one"), agent("two")]);
  const bind = (run, t, fail = false) =>
    run(
      "bind_agent_project",
      { project_id, scope: { nets: [t.net_name] } },
      fail,
    );
  const { revision } = await bind(x, traces[0]);
  await bind(y, traces[0], true);
  const space = await agent("region");
  await space(
    "bind_agent_project",
    { project_id, scope: { area: [0, 0, 2, 2] } },
    true,
  );
  await bind(y, traces[1]);
  const preview = (run, trace, fail = false) =>
    run(
      "preview_agent_changes",
      {
        project_id,
        base_revision: revision,
        operations: [{ op: "add_trace", trace }],
      },
      fail,
    );
  const merge = (run, p, fail = false) =>
    run(
      "merge_agent_changes",
      { project_id, candidate_id: p.preview.candidate_id },
      fail,
    );
  await preview(y, traces[0], true);
  await y(
    "apply_changeset",
    { project_id, operations: [{ op: "add_trace", trace: traces[0] }] },
    true,
  );
  const [one, two] = await Promise.all([
    preview(x, traces[0]),
    preview(y, traces[1]),
  ]);
  for (const p of [one, two])
    assert(p.preview.candidate_id, JSON.stringify(p.preview).slice(0, 500));
  await merge(y, one, true);
  await merge(x, one);
  await merge(y, two, true);
  const refreshed = await preview(y, traces[1]);
  assert.equal(refreshed.rebased, true);
  await merge(y, refreshed);
  const saved = (await request("/shared")).board;
  const sorted = (values) =>
    values.slice().sort((a, b) => a.id.localeCompare(b.id));
  assert.deepEqual(sorted(saved.traces), sorted(board.traces));
  assert.deepEqual(saved.vias, board.vias);
  console.log(
    "Verified overlap rejection, out-of-scope denial, stale merge rejection and exact copper restoration",
    saved.traces.length,
    saved.vias.length,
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
