import assert from "node:assert/strict";
import { test } from "node:test";
import { cpSync, mkdtempSync, rmSync, appendFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { openBundle, stampBundle, stageSkills } from "../dist/skillBundle.js";

test("packaging checks every reference and pins one immutable release per connection", () => {
  const root = mkdtempSync(join(tmpdir(), "air-skills-"));
  const src = fileURLToPath(new URL("..", import.meta.url));
  const original = process.env.AIR_EDA_DESKTOP_STATE;
  try {
    process.env.AIR_EDA_DESKTOP_STATE = join(root, "active-server.json");
    cpSync(join(src, "skills"), join(root, "skills"), { recursive: true });
    stampBundle(src, root, "1.2.3");
    const old = openBundle(root);
    assert.equal(old.list().app_version, "1.2.3");
    assert.equal(old.status().reconnect_required, false);
    writeFileSync(process.env.AIR_EDA_DESKTOP_STATE, JSON.stringify({ version: "1.2.4" }));
    assert.equal(old.status().reconnect_required, true);
    rmSync(process.env.AIR_EDA_DESKTOP_STATE);
    stampBundle(src, root, "1.2.4");
    assert.equal(old.list().reconnect_required, true);
    assert.throws(() => old.read("air-eda-qrb2210"), /Reconnect/);
    const next = openBundle(root);
    assert.equal(next.version, "1.2.4");
    assert.equal(next.revision, old.revision);
    const ref = join(root, "skills/air-eda-board-workflow/references/bga-fanout.md");
    appendFileSync(ref, "\nUpdated guidance\n");
    assert.throws(() => openBundle(root), /inconsistent/);
    assert.throws(() => stampBundle(src, root, "1.2.5"), /differ/);
    stampBundle(root, root, "1.2.5");
    assert.notEqual(openBundle(root).revision, next.revision);
    rmSync(ref);
    assert.throws(() => stampBundle(src, root, "1.2.6"), /Missing skill reference/);
  } finally {
    if (original === undefined) delete process.env.AIR_EDA_DESKTOP_STATE;
    else process.env.AIR_EDA_DESKTOP_STATE = original;
    rmSync(root, { recursive: true, force: true });
  }
});

test("stage recommendations are served by this server", () => {
  const bundle = openBundle(fileURLToPath(new URL("..", import.meta.url)));
  for (const stage of ["schematic", "rules", "placement", "fanout", "routing", "release"]) {
    for (const name of stageSkills(stage)) assert.ok(bundle.read(name).text);
  }
  assert.deepEqual(stageSkills("rules"), ["air-eda-manufacturing-profile"]);
  assert.ok(stageSkills("routing").includes("air-eda-routing-recovery"));
});

test("a live packaged MCP client detects replacement and reads the new guide after reconnect", async () => {
  const { Client } = await import("@modelcontextprotocol/client");
  const { StdioClientTransport } = await import("@modelcontextprotocol/client/stdio");
  const source = fileURLToPath(new URL("..", import.meta.url));
  // Resolve installed dependencies from the parent without copying native modules.
  const root = mkdtempSync(join(source, ".bundle-test-"));
  let client;
  async function connect() {
    client = new Client({ name: "upgrade-test", version: "1" });
    await client.connect(
      new StdioClientTransport({
        command: process.execPath,
        args: [join(root, "dist", "index.js")],
        env: { ...process.env, AIR_EDA_DESKTOP_STATE: join(root, "state.json") },
        stderr: "pipe",
      }),
    );
  }
  const invoke = (name, args = {}) => client.callTool({ name, arguments: args });
  const catalog = async () => JSON.parse((await invoke("list_skills")).content[0].text);
  const name = "air-eda-qrb2210";
  const uri = "skill://" + name + "/SKILL.md";
  try {
    for (const f of ["dist", "skills", "package.json", "generated"])
      cpSync(join(source, f), join(root, f), { recursive: true });
    stampBundle(source, root, "2.0.0");
    await connect();
    const old = await catalog();
    assert.equal(client.getServerVersion().version, "2.0.0");
    assert.equal(old.reconnect_required, false);
    appendFileSync(join(root, "skills", name, "SKILL.md"), "\nNew regression note.\n");
    stampBundle(root, root, "2.0.1");
    assert.equal((await catalog()).reconnect_required, true);
    assert.equal((await invoke("read_skill", { name })).isError, true);
    await assert.rejects(client.readResource({ uri }), /Reconnect/);
    await client.close();
    await connect();
    const current = await catalog();
    assert.equal(current.app_version, "2.0.1");
    assert.notEqual(current.revision, old.revision);
    assert.equal(current.reconnect_required, false);
    const resource = (await client.readResource({ uri })).contents[0];
    assert.match(resource.text, /New regression note/);
    assert.equal(JSON.parse((await invoke("read_skill", { name })).content[0].text).text, resource.text);
  } finally {
    if (client) await client.close();
    rmSync(root, { recursive: true, force: true });
  }
});

test("get_design_stage routes tools-only agents to the applicable guide with revision", async () => {
  const { Client } = await import("@modelcontextprotocol/client");
  const { StdioClientTransport } = await import("@modelcontextprotocol/client/stdio");
  const { createServer } = await import("node:http");
  const { once } = await import("node:events");
  const http = createServer((req, res) => {
    res.setHeader("content-type", "application/json");
    res.end(JSON.stringify({ current_stage: null, attention: ["rules"], revision: "board-42" }));
  });
  http.listen(0, "127.0.0.1");
  await once(http, "listening");
  const client = new Client({ name: "guidance-test", version: "1" });
  try {
    await client.connect(
      new StdioClientTransport({
        command: process.execPath,
        args: [fileURLToPath(new URL("../dist/index.js", import.meta.url))],
        env: { ...process.env, AIR_EDA_API_BASE: "http://127.0.0.1:" + http.address().port },
        stderr: "pipe",
      }),
    );
    const call = async (name, args) =>
      JSON.parse((await client.callTool({ name, arguments: args })).content[0].text);
    const report = await call("get_design_stage", { project_id: "p" });
    assert.equal(report.revision, "board-42");
    assert.deepEqual(report.guidance.skills, ["air-eda-manufacturing-profile"]);
    assert.equal(report.guidance.revision, (await call("list_skills", {})).revision);
    const fanout = await call("get_design_stage", { project_id: "p", stage: "fanout" });
    assert.deepEqual(fanout.guidance.skills, ["air-eda-hdi-design"]);
  } finally {
    await client.close();
    http.close();
  }
});
