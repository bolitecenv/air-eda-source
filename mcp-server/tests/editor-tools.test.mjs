import assert from "node:assert/strict";
import { test } from "node:test";
import { createServer } from "node:http";
import { once } from "node:events";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/client";
import { StdioClientTransport } from "@modelcontextprotocol/client/stdio";

test("editor operations keep previews separate, exact IDs and revision-bound commits", async () => {
  const calls = [];
  let revision = "18446744073709551613";
  const wire = {
    kind: "wire",
    points: [
      [0, 0],
      [0, 10],
    ],
  };
  const api = createServer(async (req, res) => {
    let raw = "";
    for await (const chunk of req) raw += chunk;
    const body = raw ? JSON.parse(raw) : null;
    const path = req.url;
    calls.push({ path, body });
    res.setHeader("content-type", "application/json");
    let result = {};
    if (path.endsWith("/edit-history")) result = { revision };
    else if (path.endsWith("/modules/top")) result = { layout: { annotations: { wire } } };
    else if (path.endsWith("/board/pour/neck-repair-preview"))
      result = {
        changeset: { operations: [{ op: "add_via" }] },
        preview: { candidate_id: "plan", safe_to_apply: false, regression_issues: [{ code: "review" }] },
      };
    else if (path.includes("/interactive-route")) result = { segments: [{}], start: { x: 10, y: 10 }, end: { x: 10, y: 110 } };
    else if (path.endsWith("/projects/p")) result = { board: { traces: [{ id: "t", bulge: 0.25 }] } };
    else if (path.includes("/pour/")) result = { board: { zones: [], unfilled_zones: [] }, zone: { id: "z" } };
    res.end(JSON.stringify(result));
  });
  api.listen(0, "127.0.0.1");
  await once(api, "listening");
  const client = new Client({ name: "editor-tests", version: "1" });
  try {
    await client.connect(
      new StdioClientTransport({
        command: process.execPath,
        args: [fileURLToPath(new URL("../dist/index.js", import.meta.url))],
        env: { ...process.env, AIR_EDA_API_BASE: "http://127.0.0.1:" + api.address().port },
        stderr: "pipe",
      }),
    );
    async function run(name, params = {}, error = false) {
      const r = await client.callTool({ name, arguments: { project_id: "p", ...params } });
      assert.equal(!!r.isError, error, JSON.stringify(r));
      if (!error) return JSON.parse(r.content[0].text);
    }
    const writes = () => calls.filter((c) => c.body !== null);
    for (const name of ["fill_pours", "unfill_pours", "update_pour"]) {
      await run(name, {}, true);
      const args = name === "update_pour" ? { zone_id: "z", thermal_relief: false } : { zone_ids: ["z"] };
      const preview = await run(name, args);
      assert.equal(preview.committed, false);
      assert.equal(preview.board, undefined);
      assert.match(writes().at(-1).path, /preview_pour=true/);
      const before = writes().length;
      revision = "99";
      await run(name, { ...args, commit_token: preview.review_token }, true);
      assert.equal(writes().length, before);
      revision = preview.base_revision;
      await run(name, { ...args, commit_token: preview.review_token });
      assert.ok(
        writes()
          .at(-1)
          .path.endsWith("expected_revision=" + revision),
      );
    }
    const neck = await run("preview_neck_repair");
    assert.equal(neck.preview.regressions_by_code.review, 1);
    assert.equal(neck.preview.safe_to_apply, false);
    assert.equal(neck.operations.add_via, 1);
    const req = { trace_id: "t", start: [1, 2], end: [20, 30], target_mm: 12.4, tolerance_mm: 0.05 };
    const plan = await run("tune_trace_span", req);
    assert.equal(writes().at(-1).body.target, 124);
    assert.equal(writes().at(-1).body.tolerance, 0.5);
    assert.deepEqual(writes().at(-1).body.meander.start, [1, 2]);
    await run("tune_trace_span", { ...req, end: [21, 30], commit_token: plan.review_token }, true);
    await run("tune_trace_span", { ...req, commit_token: plan.review_token });
    assert.match(calls.at(-1).path, /length-tune\/commit/);
    const curve = {
      start: [10, 10],
      end: [10, 110],
      control_points: [
        [0, 40],
        [20, 80],
      ],
    };
    await run("route_bezier", { ...curve, start: [10, 10.1] }, true);
    await run("route_bezier", curve);
    assert.deepEqual(writes().at(-1).body.curve.handles, [
      [0.3, 0.1],
      [0.7, -0.1],
    ]);
    await run("preview_connected_drag", { picked_id: "t", grab: [1, 2], cursor: [3, 4] });
    assert.equal(writes().at(-1).body.traces[0].bulge, 0.25);
    const src = ["a", "b"].map((n, i) => ({ net_name: n, tip_trace_id: n, x: 1, y: i, width: 2 }));
    await run("preview_bus_route", { sources: src, layer: "front_copper", end_x: 20, end_y: 20 });
    assert.equal(calls.at(-1).body.sources[1].tip_trace_id, "b");
    await run("preview_bus_vias", { sources: src, layer: "front_copper", next_layer: "back_copper" });
    assert.match(calls.at(-1).path, /bus-via-preview$/);
    const sheet = {
      module_id: "top",
      changes: [{ action: "add", id: "note", item: { kind: "text", x: 1, y: 2, text: "A" } }],
    };
    const review = await run("edit_sheet_annotations", sheet);
    await run("edit_sheet_annotations", { ...sheet, commit_token: review.review_token });
    assert.deepEqual(calls.at(-1).body.annotations.wire, wire);
    await run("edit_sheet_annotations", { module_id: "top", changes: [{ action: "delete", id: "wire" }] }, true);
    const lib = {
      kind: "symbols",
      document_id: "part",
      base_revision: 4,
      changes: [{ action: "rotate", id: "pin1" }],
    };
    const token = (await run("edit_library_items", lib)).review_token;
    assert.equal(calls.at(-1).body.commit, false);
    await run("edit_library_items", { ...lib, commit_token: token }, true);
    await run("edit_library_items", { ...lib, commit_token: token, confirm_library_write: true });
    assert.equal(calls.at(-1).body.commit, true);
    for (const direction of ["undo", "redo"]) {
      await run(direction + "_project_edit", { expected_revision: revision, expected_changeset_id: "cs1" });
      assert.deepEqual(calls.at(-1).body, { direction, expected_revision: revision, expected_changeset_id: "cs1" });
    }
  } finally {
    await client.close();
    api.close();
  }
});
