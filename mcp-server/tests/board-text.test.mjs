import assert from "node:assert/strict";
import { test } from "node:test";
import { createServer } from "node:http";
import { once } from "node:events";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/client";
import { StdioClientTransport } from "@modelcontextprotocol/client/stdio";

test("PCB text tools preserve anchors and string revisions, restrict layers and separate preview from writes", async () => {
  const calls = [];
  const server = createServer(async (req, res) => {
    let raw = "";
    for await (const chunk of req) raw += chunk;
    calls.push({ method: req.method, path: req.url, body: raw ? JSON.parse(raw) : null });
    res.setHeader("content-type", "application/json");
    res.end(JSON.stringify({ revision: "9007199254740999" }));
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const client = new Client({ name: "text-test", version: "1" });
  try {
    await client.connect(
      new StdioClientTransport({
        command: process.execPath,
        args: [fileURLToPath(new URL("../dist/index.js", import.meta.url))],
        env: { ...process.env, AIR_EDA_API_BASE: `http://127.0.0.1:${server.address().port}` },
        stderr: "pipe",
      }),
    );
    const project_id = "a/b",
      expected_revision = "9007199254740999",
      id = "pcb-text-a";
    const style = {
      text: "Rev.${REVISION}",
      layer: "back_silkscreen",
      rotation: 90,
      mirrored: false,
      height: 10,
      thickness: 1.5,
    };
    const at = { ...style, x: 10.25, y: 45 };
    for (const [name, action, args] of [
      ["list_board_texts", "list", { include_readonly: true, limit: 10, offset: 20 }],
      ["find_board_text_space", "find", style],
      ["preview_board_text", "preview", { ...at, include_strokes: true }],
      ["add_board_text", "add", { ...at, expected_revision }],
      ["update_board_text", "update", { id, x: 0, expected_revision }],
      ["remove_board_text", "remove", { id, expected_revision }],
    ]) {
      const reply = await client.callTool({ name, arguments: { project_id, ...args } });
      assert.ok(!reply.isError, JSON.stringify(reply));
      assert.deepEqual(calls.at(-1), {
        method: "POST",
        path: "/api/v1/projects/a%2Fb/board/texts",
        body: { action, ...args },
      });
    }
    for (const args of [at, { ...at, expected_revision, layer: "front_copper" }]) {
      assert.ok((await client.callTool({ name: "add_board_text", arguments: { project_id, ...args } })).isError);
    }
    assert.equal(calls.length, 6);
  } finally {
    await client.close();
    server.close();
  }
});
