import test from "node:test";
import assert from "node:assert/strict";

test("a refused reservation cannot downgrade a worker to unrestricted access", async () => {
  delete process.env.AIR_EDA_PROJECT_ID;
  const { guardRequest, startSession, registerAgentTools } = await import("../dist/agentSessions.js");
  const base = "http://127.0.0.1:5187";
  const path = base + "/api/v1/projects/a";
  const commands = new Map();
  registerAgentTools({ registerTool: (key, _, fn) => commands.set(key, fn) });
  let refused = true;
  let session;
  await startSession(async (_, init) => {
    session = new Headers(init.headers).get("x-air-session");
    return new Response("{}", { status: refused ? 409 : 200 });
  });
  const bind = commands.get("bind_agent_project");
  assert.ok((await bind({ project_id: "a" })).isError);
  assert.throws(() => guardRequest(base, path));
  assert.throws(() => guardRequest(base, base + "/api/v1/projects"));
  refused = false;
  assert.ok(!(await bind({ project_id: "a" })).isError);
  assert.ok(session);
  assert.equal(guardRequest(base, path + "/board").headers.get("x-air-session"), session);
  for (const url of [path + "b", path + "/%2e%2e/b", path.replace("5187", "5188"), base + "/api/v1/library"]) {
    assert.throws(() => guardRequest(base, url));
  }
  assert.ok(!(await commands.get("release_agent_project")({ project_id: "a" })).isError);
  assert.throws(() => guardRequest(base, path));
});
