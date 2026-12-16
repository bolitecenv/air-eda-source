// Regenerate the mechanical appendix; the feature-level audit is reviewed separately.
import { Client } from "@modelcontextprotocol/client";
import { StdioClientTransport } from "@modelcontextprotocol/client/stdio";
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const file = (name) => fileURLToPath(new URL("../../" + name, import.meta.url));
const read = (name) => readFileSync(file(name), "utf8");
const client = new Client({ name: "air-eda-audit", version: "1" });
const tools = [];
try {
  await client.connect(
    new StdioClientTransport({ command: process.execPath, args: [file("mcp-server/dist/index.js")] }),
  );
  let cursor;
  do {
    const page = await client.listTools({ cursor });
    tools.push(...page.tools.map((t) => t.name));
    cursor = page.nextCursor;
  } while (cursor);
} finally {
  await client.close();
}
const list = (a) => a.map((x) => "`" + x + "`").join(" · ");
const ops = read("backend/core-rs/src/changeset/operations.rs")
  .split("pub enum ChangeSetOperation {")[1]
  .split("\n}")[0];
const names = [...ops.matchAll(/^    ([A-Z]\w+)\b/gm)].map((m) =>
  m[1].replace(/([a-z0-9])([A-Z])/g, "$1_$2").toLowerCase(),
);
const out = [
  "# GUI・MCP 棚卸しの機械抽出結果",
  "",
  "[操作別の判定と制約](gui-mcp-parity.md)を参照。画面のモード、公開ツール、内部操作、HTTP パスは粒度が異なるため、件数の比率は機能の対応率を示さない。",
  "",
  "再生成は mcp-server で `npm run build && node scripts/audit-gui.mjs` を実行する。",
  "",
  "## エディターの操作モード",
  "",
];
for (const [path, type] of [
  ["pcb/types", "PcbTool"],
  ["schematic/schematicInteractionHelpers", "ToolMode"],
  ["library/libraryEditorConfig", "Tool"],
]) {
  const def = read("frontend/web/src/" + path + ".ts")
    .split("export type " + type + " =")[1]
    .split(";")[0];
  const modes = [...def.matchAll(/'([^']+)'/g)].map((m) => m[1]);
  if (!modes.length) throw Error(type);
  out.push("- " + type + " (" + modes.length + ") " + list(modes));
}
out.push(
  "",
  "## MCP tools/list (" + tools.length + ")",
  "",
  "ビルド済みサーバーに stdio で接続し、全ページを列挙。",
  "",
);
const groups = new Map();
for (const tool of tools.sort()) {
  const verb = tool.split("_")[0];
  if (!groups.has(verb)) groups.set(verb, []);
  groups.get(verb).push(tool);
}
for (const [verb, items] of groups) out.push("- " + verb + " (" + items.length + ") " + list(items));
out.push(
  "",
  "## ChangeSetOperation (" + names.length + ")",
  "",
  "Rust enum 由来。復元専用操作、全件置換、追加の検証が必要な操作を含む。MCP の推奨入力一覧ではない。",
  "",
);
for (let i = 0; i < names.length; i += 6) out.push("- " + list(names.slice(i, i + 6)));
out.push(
  "",
  "## 設計・ローカル API のルート",
  "",
  "パスは /api/v1 からの相対表記。同一パスの各 HTTP メソッドを併記。内部処理、ストリームや補助 API も含む。",
  "",
);
for (const path of ["design_routes", "local/kicad_library", "local/project_folders", "local/agents"]) {
  const src = read("backend/api-rs/src/" + path + ".rs");
  const routes = new Map();
  for (const part of src.split(/\.route\s*\(/).slice(1)) {
    const name = part.match(/^\s*"\/api\/v1\/([^"]+)"/)?.[1];
    if (!name) continue;
    const methods = routes.get(name) ?? new Set();
    for (const m of part.split(";")[0].matchAll(/\b(get|post|put|patch|delete)\s*\(/g))
      methods.add(m[1].toUpperCase());
    routes.set(name, methods);
  }
  out.push("### " + path + " (" + routes.size + ")", "");
  for (const [name, methods] of routes) out.push("- `" + [...methods].join("/") + " " + name + "`");
  out.push("");
}
const target = "docs/gui-mcp-inventory.md";
const body = out.join("\n");
if (process.argv.includes("--check")) {
  if (read(target) !== body) throw Error("Refresh " + target + " and review gui-mcp-parity.md");
} else writeFileSync(file(target), body);
