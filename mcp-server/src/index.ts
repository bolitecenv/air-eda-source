#!/usr/bin/env node
import {registerEditorTools} from "./editorTools.js";
// AIR-eda MCP server — exposes schematic design, parts/library search, and
// ERC/DRC validation as MCP tools over the api-rs HTTP API (Layer 5).
//
// Transport: stdio, launched by the MCP client with the desktop app’s runtime.
// Backend base URL: AIR_EDA_API_BASE (default http://127.0.0.1:8080).

import { McpServer } from "@modelcontextprotocol/server";
import { StdioServerTransport } from "@modelcontextprotocol/server/stdio";
import { z } from "zod";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import { dirname, join, resolve, sep } from "node:path";
import {
  API_BASE,
  apiFetch,
  activeProjectActivity,
  setProjectActivity,
  ApiError,
  del,
  get,
  post,
  put,
  applyChangeSet,
  previewBoardChangeSet,
  previewProjectChangeSet,
  previewDiffPairRoute,
  makeChangeSet,
  type ChangeSetOperation,
  type Component,
  type ModulePort,
  type NetEndpoint,
  type ModuleExtractionRequest,
} from "./apiClient.js";
import { assertNoImplicitBoardIdReplacement, hasBoardObjectAdditions } from "./boardIdGuard.js";
import { readSchematicSheet, schematicSvg, schematicPng } from "./schematicRender.js";
import * as runtime from "./runtime.js";
import { localFiles } from "./runtime.js";
import { inspectTuning } from "./tuningGeometry.js";
import { openBundle, stageSkills } from "./skillBundle.js";
import { describeSkills, registerSkills } from "./skills.js";
import { WORKFLOW_SUMMARY, registerWorkflowPrompts } from "./prompts.js";
import { MCP_MAX_POINTS, pointCount, runNetlist, runnableNetlist, summarize, type Analysis, type NetlistResult } from "./circuitSimulation.js";

interface ProjectDto {
  id: string;
  name: string;
  schematic: {
    components: Array<{
      id: string;
      refdes: string;
      footprint_ref: string | null;
      symbol_ref?: string | null;
    }>;
    nets: Array<{ name: string; pins: string[] }>;
  };
  board: {
    parts?: Array<{ id: string; component_id: string; component_path?: string | null }>;
    traces?: Array<{ id: string; layer: string }>;
    vias?: Array<{ id: string }>;
    net_settings?: unknown[];
  };
}

interface BoardConnectivityDto {
  nets: Array<{
    net_name: string;
    required_segments: number;
    connected_segments: number;
    completion: number;
  }>;
  open_connections: Array<{
    net_name: string;
    from: string;
    to: string;
    from_x: number;
    from_y: number;
    to_x: number;
    to_y: number;
  }>;
}

// House style for schematics, given to the client at connect time. This is the
// one place a rule can be stated before the first tool call rather than after
// the sheet is already a rat's nest — a tool description is only read once the
// model has decided to reach for that tool.
//
// Keep this consistent with get_design_rules and the schematic-capture skill:
// local topology should remain visible even on a global or high-fanout net.
const instructions = `AIR-eda: schematic capture, PCB layout, ERC/DRC.
Edit the open project directly and reflect accepted changes incrementally; do not ask for
confirmation before each reversible design edit within the user's requested task. Use working copies only when the user requests
an isolated alternative. After ensure_project, begin_project_activity with a meaningful task title
before editing. update_project_activity describes analysis/validation progress in the web UI;
finish_project_activity closes the work. Each accepted edit is snapshotted automatically. Respect
stopped/stale activity errors: re-read the project and begin fresh work, never bypass the activity
header to force a write. Keep required preview/validation gates; safe previews may be applied
automatically. Restoration rewinds all later edits, including manual changes: preview the range.
Start with ensure_project and get_design_rules; the latter is the canonical house-style reference.
Before PCB routing, set the layer count, compare list_fabrication_profiles and apply the selected fabrication_profile via update_design_rules_config. Record
via_in_pad_plan and enable assembly checks. Set hdi_enig_requirements for a design-defined HDI build-up,
or use physical_stackup with actual layer data. Review get_via_in_pad_processes after DRC.
Inspect library pin maps and footprints before editing. Before adding parts, inspect get_hierarchy
and plan functional pages: keep a simple circuit on one sheet; use child modules for independent
power, control and interface blocks in larger designs, with a top-level overview and explicit typed
port connections. Prefer planning hierarchy before wiring. Existing drawings can use guarded module extraction with a fresh source_fingerprint.
Arrange each page with named blocks containing its related component_ids, then connect_nets
for atomic batches or connect_net for one net. Prefer wires within functional blocks, including
local power/ground and decoupling. Use labels between blocks or for genuinely long connections;
do not label every endpoint merely because a net is a rail or has many pins. Repeat the same
net_name in connect_nets to wire separate local pin groups joined by name within one module. Refine initial
placements with patch_module_layout so related parts are close. Read get_schematic_sheet for exact world
anchors and render_schematic for a visual review before/after edits; inspect close-ups with viewport.
For existing cluttered drawings, read the schematic skill readability reference. Run run_design_check for each module_id
and run_validation for the whole project. Review SCH_SHEET_COMPLEXITY (>40 components or >200 pins)
and SCH_DRAWING_OUTSIDE_PAGE; split by function rather than by count alone or enlarging paper.
Preview manual board changes before applying. Prove endpoint connectivity as well as DRC and
saved differential constraints; a successful write or auto-route is not fabrication approval.`;

// Workflow skills served over MCP (SEP-2640) from mcp-server/skills/.
const bundle = openBundle(fileURLToPath(new URL("../", import.meta.url)));
const { skills } = bundle;

type EditorSimulation = (
  projectId: string,
  request: { netlist: string; netlist_info: unknown; analysis: Analysis; nets?: string[]; max_samples: number; timeout_s: number },
) => Promise<{ summary: unknown; engine_messages?: string[] }>;

export function createServer(options: { simulateInEditor?: EditorSimulation } = {}) {
const server = new McpServer(
  {
    name: "air-eda",
    version: bundle.version ?? "0.1.0",
  },
  { instructions: `${instructions}\n${WORKFLOW_SUMMARY}${describeSkills(skills)}
For QRB2210 or SMARC processor-module work read air-eda-qrb2210 and follow its specialist skill links. Use the project's own limits.
Skill revision ${bundle.revision}. Use list_skills and read_skill when resources are unavailable. Read the skills suggested by get_design_stage. Discard cached guidance on revision change. Reconnect MCP on reconnect_required before continuing.` },
);
registerSkills(server, skills, bundle.assertCurrent);
registerWorkflowPrompts(server);
registerEditorTools(server);
(runtime as {registerAgentTools?:(s:McpServer)=>void}).registerAgentTools?.(server);

// ── result helpers ─────────────────────────────────────────────────

type ToolResult = {
  content: Array<{ type: "text"; text: string } | { type: "image"; data: string; mimeType: "image/png" }>;
  isError?: boolean;
};

function ok(data: unknown): ToolResult {
  const text =
    typeof data === "string" ? data : JSON.stringify(data);
  return { content: [{ type: "text", text }] };
}

server.registerTool("list_skills", {
  description: "List AIR-EDA design skills, supporting resources, bundled desktop version and content revision. Refresh cached guidance when revision changes. Reconnect if reconnect_required.",
  annotations: { readOnlyHint: true, openWorldHint: false },
  inputSchema: z.object({}),
}, tool(async () => ok(bundle.list())));

server.registerTool("read_skill", {
  description: "Read bundled design guidance by exact name or SKILL.md URI from list_skills. Pass reference for an associated text resource URI or relative path.",
  annotations: { readOnlyHint: true, openWorldHint: false },
  inputSchema: z.object({name:z.string().min(1), reference:z.string().min(1).optional()}),
}, tool(async ({name, reference}) => ok(bundle.read(name, reference))));

server.registerTool("submit_feedback", {
  description: "Record product feedback in AIR-eda's local database. Nothing is sent outside AIR-eda. Include only information the user wants recorded; project_id is optional context.",
  inputSchema: z.object({
    category: z.enum(["bug", "feature", "other"]),
    message: z.string().trim().min(1).refine(value => Buffer.byteLength(value, "utf8") <= 20000, "Maximum 20000 UTF-8 bytes"),
    project_id: z.string().trim().min(1).refine(value => Buffer.byteLength(value, "utf8") <= 200, "Maximum 200 UTF-8 bytes").optional(),
  }),
}, tool(async (input) => ok(await post("/api/v1/feedback", input))));

server.registerTool("list_feedback", {
  description: "Read feedback recorded in AIR-eda, newest first. Use before_id from the last item to page through older entries; optionally filter by project_id.",
  inputSchema: z.object({
    limit: z.number().int().min(1).max(100).optional(),
    before_id: z.number().int().positive().optional(),
    project_id: z.string().trim().min(1).max(200).optional(),
  }),
}, tool(async ({ limit, before_id, project_id }) => {
  const query = new URLSearchParams();
  if (limit !== undefined) query.set("limit", String(limit));
  if (before_id !== undefined) query.set("before_id", String(before_id));
  if (project_id !== undefined) query.set("project_id", project_id);
  return ok(await get(`/api/v1/feedback${query.size ? `?${query}` : ""}`));
}));

/** Wrap a handler so thrown errors become MCP tool errors instead of crashes. */
function tool<A>(handler: (args: A) => Promise<ToolResult>) {
  return async (args: A): Promise<ToolResult> => {
    try {
      return await handler(args);
    } catch (error) {
      return {
        content: [{ type: "text", text: `Error: ${(error as Error).message}` }],
        isError: true,
      };
    }
  };
}

/** Summarize a ValidationReport into counts + first issues, to keep replies compact. */
function summarizeValidation(report: {
  issues?: Array<{ code: string; severity: string; message: string }>;
}) {
  const issues = report.issues ?? [];
  const counts = { error: 0, warning: 0, info: 0 } as Record<string, number>;
  for (const i of issues) counts[i.severity] = (counts[i.severity] ?? 0) + 1;
  return {
    total: issues.length,
    errors: counts.error ?? 0,
    warnings: counts.warning ?? 0,
    info: counts.info ?? 0,
    issues,
  };
}

/** Apply operations then immediately re-run ERC/DRC, returning compact summary. */
async function applyAndValidate(
  projectId: string,
  operations: ChangeSetOperation[],
  rationale?: string,
): Promise<ToolResult> {
  // Read only when necessary. Do not include this preflight response in the
  // tool result: it is solely a guard before the changeset POST.
  if (hasBoardObjectAdditions(operations)) {
    const project = await get<ProjectDto>(`/api/v1/projects/${encodeURIComponent(projectId)}`);
    assertNoImplicitBoardIdReplacement(operations, {
      traceIds: (project.board.traces ?? []).map((trace) => trace.id),
      viaIds: (project.board.vias ?? []).map((via) => via.id),
    });
  }
  const applied = await applyChangeSet(projectId, makeChangeSet(operations, rationale));
  const validation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
    `/api/v1/projects/${encodeURIComponent(projectId)}/validation`,
  );
  const v = summarizeValidation(validation.report);
  // Return compact: only validation summary + operation count, NOT the full project
  return ok({
    applied: operations.length,
    changeset_id: (applied as any)?.applied_changeset_id,
    validation: v,
  });
}

/// Intent-level schematic connection. The API resolves the pins and stores the
/// actual polylines (or named label objects) before it runs the same checks as
/// an ordinary ChangeSet edit. MCP deliberately does not invent coordinates.
async function connectPinsAndValidate(
  projectId: string,
  netName: string,
  pins: string[],
  style: "wire" | "label",
): Promise<ToolResult> {
  const applied = await post<{ applied_changeset_id?: string }>(
    `/api/v1/projects/${encodeURIComponent(projectId)}/schematic/connect-pins-as-wire`,
    { net_name: netName, pins, style },
  );
  const validation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
    `/api/v1/projects/${encodeURIComponent(projectId)}/validation`,
  );
  return ok({
    applied: pins.length,
    changeset_id: applied.applied_changeset_id,
    validation: summarizeValidation(validation.report),
  });
}

const nonEmptyId = z.string().trim().min(1);
// Emit homogeneous numeric items instead of prefixItems, retaining exact [x, y]
// length and finite-number validation for model-facing polygon coordinates.
const coordinatePair = z.array(z.number().finite()).length(2)
  .transform(([x, y]): [number, number] => [x, y]);
const movePartOperationSchema = z.object({
  op: z.literal("move_part"),
  part_id: nonEmptyId,
  x: z.number().finite().optional(), y: z.number().finite().optional(),
  rotation: z.number().finite().optional(), flipped: z.boolean().optional(),
  layer: z.enum(["front", "back"]).optional(),
}).strict();
const manualCopperOperationSchema = z.discriminatedUnion("op", [
  z.object({ op: z.literal("set_part_soldermask_expansion"),
    component_path: nonEmptyId, expansion: z.number().finite().nonnegative().nullable(),
  }).strict(),
  z.object({ op: z.literal("set_board_soldermask_expansion"),
    expansion: z.number().finite().nonnegative().nullable(),
  }).strict(),
  z.object({ op: z.literal("set_board_silkscreen_policy"), policy: z.object({
    min_line_width: z.number().finite().min(1.5), mask_clearance: z.number().finite().min(1),
    edge_clearance: z.number().finite().min(2),
  }).strict().nullable() }).strict(),
  z.object({
    op: z.literal("place_part"),
    part: z.object({
      id: nonEmptyId, component_id: nonEmptyId, component_path: z.string().optional(),
      source_key: z.string().optional(), refdes: nonEmptyId, footprint_ref: nonEmptyId,
      x: z.number().finite(), y: z.number().finite(), rotation: z.number().finite(),
      layer: z.enum(["front", "back"]), flipped: z.boolean(),
    }).strict(),
  }).strict(),
  z.object({
    op: z.literal("add_trace"),
    trace: z.object({
      id: nonEmptyId, layer: nonEmptyId, width: z.number().positive(), net_name: nonEmptyId.nullable().optional(),
      bulge: z.number().finite().min(-1).max(1).optional().describe("Native circular arc, tan(signed sweep / 4), clockwise positive. Omit for a straight segment."),
      x1: z.number(), y1: z.number(), x2: z.number(), y2: z.number(),
    }).strict(),
  }).strict(),
  z.object({ op: z.literal("remove_trace"), trace_id: nonEmptyId }).strict(),
  z.object({
    op: z.literal("add_via"),
    via: z.object({ id: nonEmptyId, x: z.number(), y: z.number(), diameter: z.number().positive(), drill: z.number().positive(), net_name: nonEmptyId }).strict(),
  }).strict(),
  z.object({ op: z.literal("remove_via"), via_id: nonEmptyId }).strict(),
  z.object({
    op: z.literal("add_board_zone"),
    zone: z.object({
      id: nonEmptyId, layer: nonEmptyId, net_name: nonEmptyId,
      outline: z.array(coordinatePair).min(3),
      clearance: z.number().finite().nonnegative(), edge_clearance: z.number().finite().nonnegative(),
      thermal_relief: z.boolean(), spoke_width: z.number().finite().nonnegative(),
    }).strict(),
  }).strict(),
  z.object({ op: z.literal("remove_board_zone"), zone_id: nonEmptyId }).strict(),
  movePartOperationSchema,
  z.object({
    op: z.literal("set_part_lock"), part_id: nonEmptyId,
    lock: z.object({ reason: z.string().optional(), tolerance_mm: z.number().min(0).optional() }).strict().nullable(),
  }).strict(),
  z.object({
    op: z.literal("add_board_keepout"),
    keepout: z.object({
      id: nonEmptyId, outline: z.array(coordinatePair).min(3),
      layers: z.array(z.string().regex(/_copper$/)).min(1),
      forbid_parts: z.boolean().optional(), forbid_traces: z.boolean().optional(),
      forbid_vias: z.boolean().optional(), forbid_pours: z.boolean().optional(),
      max_component_height_mm: z.number().finite().min(0).optional(), reason: z.string().optional(),
    }).strict(),
  }).strict(),
  z.object({ op: z.literal("remove_board_keepout"), keepout_id: nonEmptyId }).strict(),
  z.object({
    op: z.literal("set_placement_group"),
    group: z.object({ id: nonEmptyId, name: z.string().min(1), part_ids: z.array(nonEmptyId).min(2), max_span_mm: z.number().positive().optional() }).strict(),
  }).strict(),
  z.object({ op: z.literal("remove_placement_group"), group_id: nonEmptyId }).strict(),
]);
const stitchCopperOperationSchema = z.discriminatedUnion("op", [
  z.object({
    op: z.literal("add_trace"),
    trace: z.object({
      id: nonEmptyId, layer: nonEmptyId, width: z.number().positive(), net_name: nonEmptyId,
      x1: z.number(), y1: z.number(), x2: z.number(), y2: z.number(),
    }).strict(),
  }).strict(),
  z.object({ op: z.literal("remove_trace"), trace_id: nonEmptyId }).strict(),
  z.object({
    op: z.literal("add_via"),
    via: z.object({ id: nonEmptyId, x: z.number(), y: z.number(), diameter: z.number().positive(), drill: z.number().positive(), net_name: nonEmptyId }).strict(),
  }).strict(),
  z.object({ op: z.literal("remove_via"), via_id: nonEmptyId }).strict(),
  z.object({
    op: z.literal("add_board_zone"),
    zone: z.object({
      id: nonEmptyId, layer: nonEmptyId, net_name: nonEmptyId,
      outline: z.array(coordinatePair).min(3),
      clearance: z.number().finite().nonnegative(), edge_clearance: z.number().finite().nonnegative(),
      thermal_relief: z.boolean(), spoke_width: z.number().finite().nonnegative(),
    }).strict(),
  }).strict(),
  z.object({ op: z.literal("remove_board_zone"), zone_id: nonEmptyId }).strict(),
]);
const portDirection = z.enum(["input", "output", "bidirectional", "power_in", "power_out", "passive"]);
const signalType = z.enum(["digital", "analog", "clock", "reset", "power", "ground", "unspecified"]);
const modulePortSchema = z.object({
  id: nonEmptyId,
  name: nonEmptyId,
  direction: portDirection,
  signal_type: signalType,
  width: z.number().int().min(1),
  required: z.boolean(),
  description: z.string().optional().nullable(),
}).strict();
const librarySymbolRef = nonEmptyId.describe(
  "Exact library part ID from search_library.items[].id, e.g. device_r. A project-owned library key is also supported."
);
const moduleComponentSchema = z.object({
  id: nonEmptyId,
  refdes: nonEmptyId,
  value: z.string(),
  footprint_ref: z.string().nullable(),
  symbol_ref: librarySymbolRef,
}).strict();
const moduleComponentReplacementSchema = z.object({
  value: z.string().optional(),
  footprint_ref: z.string().optional(),
  symbol_ref: z.string().optional(),
}).strict().refine(
  (replacement) => replacement.value !== undefined || replacement.footprint_ref !== undefined || replacement.symbol_ref !== undefined,
  "provide at least one replacement field",
);
const portSelectionSchema = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("whole") }).strict(),
  z.object({ kind: z.literal("bit"), index: z.number().int().min(0) }).strict(),
  z.object({ kind: z.literal("range"), start: z.number().int().min(0), end: z.number().int().min(0) }).strict(),
]);
const endpointSchema = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("component_pin"), component_id: nonEmptyId, pin: nonEmptyId }).strict(),
  z.object({ kind: z.literal("instance_port"), instance_id: nonEmptyId, port_id: nonEmptyId, selection: portSelectionSchema.optional() }).strict(),
  z.object({ kind: z.literal("module_port"), port_id: nonEmptyId, selection: portSelectionSchema.optional() }).strict(),
]);
const pointSchema = z.object({ x: z.number(), y: z.number() }).strict();
const symbolPlacementSchema = z.object({ x: z.number(), y: z.number(), rotation: z.number().optional() }).strict();
const instancePlacementSchema = z.object({ x: z.number(), y: z.number(), width: z.number().optional(), height: z.number().optional() }).strict();
const wireRouteSchema = z.object({
  mode: nonEmptyId,
  mid: z.number().optional(),
  start: pointSchema.optional().nullable(),
  end: pointSchema.optional().nullable(),
  waypoints: z.array(pointSchema).optional(),
}).strict();
const pageSchema = z.object({ name: nonEmptyId, width_mm: z.number().positive(), height_mm: z.number().positive() }).strict();
const extractionRequestSchema = z.object({
  expected_fingerprint: nonEmptyId.optional(),
  port_types: z.record(z.string(), z.object({
    direction: z.enum(["input", "output", "bidirectional", "power_in", "power_out", "passive"]),
    signal_type: z.enum(["digital", "analog", "clock", "reset", "power", "ground", "unspecified"]),
  }).strict()).optional(),
  parent_module_id: nonEmptyId,
  component_ids: z.array(nonEmptyId).min(1),
  module_id: nonEmptyId,
  module_name: nonEmptyId,
  instance_id: nonEmptyId,
  instance_refdes: nonEmptyId,
}).strict();
const hierarchyEditGuidance =
  " Call get_hierarchy and get_module first. Ports are typed (direction, signal type, width) and cross-module wiring is explicit: matching names alone never connect modules.";

function makeHierarchyChangeSet(
  action: string,
  operations: ChangeSetOperation[],
  rationale: string,
) {
  const digest = createHash("sha256")
    .update(JSON.stringify({ action, operations, rationale }))
    .digest("hex")
    .slice(0, 16);
  return {
    id: `mcp-h6-${action}-${digest}`,
    author: "mcp-agent",
    operations,
    rationale,
    created_at: new Date().toISOString(),
  };
}

async function applyHierarchyAndValidate(
  projectId: string,
  action: string,
  operations: ChangeSetOperation[],
  rationale: string,
  moduleId?: string,
): Promise<ToolResult> {
  const applied = await applyChangeSet(
    projectId,
    makeHierarchyChangeSet(action, operations, rationale),
  ) as { project?: unknown; applied_changeset_id?: string };
  const projectValidation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
    `/api/v1/projects/${encodeURIComponent(projectId)}/validation`,
  );
  const moduleValidation = moduleId
    ? await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/modules/${encodeURIComponent(moduleId)}/validation`,
    )
    : undefined;
  // Return compact: validation summaries only, not full project/hierarchy/module
  return ok({
    applied_changeset_id: applied.applied_changeset_id,
    validation: {
      project: summarizeValidation(projectValidation.report),
      module: moduleValidation ? summarizeValidation(moduleValidation.report) : undefined,
    },
  });
}

// ════════════════════════════════════════════════════════════════════
//  Design rules — read these before drawing
// ════════════════════════════════════════════════════════════════════

server.registerTool(
  "get_design_rules",
  {
    description:
      "The house rules for how a schematic and board are drawn in AIR-eda: how to split a circuit " +
      "into territories, when to draw a wire and when a net label is the better choice, power and " +
      "decoupling conventions, and the routing constraints DRC enforces. Read this before adding " +
      "components or nets. Pass project_id to also get the rules that project has recorded through " +
      "UpdateConstraint.",
    inputSchema: z.object({
      project_id: z
        .string()
        .optional()
        .describe("Include this project's own recorded rules alongside the house rules"),
    }),
  },
  tool(async ({ project_id }) => {
    const path = project_id
      ? `/api/v1/projects/${encodeURIComponent(project_id)}/design-rules`
      : "/api/v1/design-rules";
    return ok(await get(path));
  }),
);

server.registerTool(
  "add_design_rule",
  {
    description:
      "Record a project-specific design rule (a decision an agent or reviewer should honour later, " +
      "e.g. 'keep the RF section on the top layer'). Additive: it never replaces a house rule.",
    inputSchema: z.object({
      project_id: z.string(),
      rule: z.string().describe("One sentence, imperative"),
    }),
  },
  tool(async ({ project_id, rule }) =>
    applyAndValidate(project_id, [{ op: "update_constraint", rule }], "record design rule"),
  ),
);

// ── Design Rules Configuration (JLCPCB preset) ─────────────────────

server.registerTool(
  "compare_jlcdfm",
  {
    annotations: { readOnlyHint: true },
    description: "Read-only approximate JLCDFM Built-in profile: observed Danger/Warning/Good bands, per-layer worst-50 samples and uncapped measured counts. Unverified compound/authored mask-region distances are separate ungraded reference_checks, never manufacturing failures or automatic reroute requests. Summary by default; request category_id (including mask_region_clearance) with include_samples for details. Unsupported recognition is explicit. Does not change manufacturing limits, geometry, process approvals or the Gerber release gate.",
    inputSchema: z.object({ project_id: z.string(), category_id: z.string().optional(), include_samples: z.boolean().optional() }),
  },
  tool(async ({ project_id, category_id, include_samples }) => {
    if (include_samples && !category_id) throw new Error("category_id is required when requesting samples");
    type ComparisonItem = { id: string; layers: Array<{ samples: unknown[]; [key: string]: unknown }>; [key: string]: unknown };
    const report = await get<{ categories: ComparisonItem[]; reference_checks?: ComparisonItem[]; [key: string]: unknown }>(`/api/v1/projects/${encodeURIComponent(project_id)}/board/dfm-comparison`);
    const categories = category_id ? report.categories.filter((c) => c.id === category_id) : report.categories;
    const references = category_id ? (report.reference_checks ?? []).filter((c) => c.id === category_id) : report.reference_checks ?? [];
    if (category_id && categories.length === 0 && references.length === 0) throw new Error(`Unknown comparison category: ${category_id}`);
    const bound = (items: ComparisonItem[]) => items.map((c) => include_samples ? c : ({ ...c, layers: c.layers.map(({ samples: _samples, ...l }) => ({ ...l, samples_omitted: true })) }));
    return ok({ ...report, categories: bound(categories), reference_checks: bound(references) });
  }),
);

server.registerTool(
  "get_design_rules_config",
  {
    description:
      "Get the PCB design-rule configuration for a project (clearances, via sizes, track widths). " +
      "Defaults to the JLCPCB 2-layer preset. Returns a DesignRulesConfig object.",
    inputSchema: z.object({
      project_id: z.string(),
    }),
  },
  tool(async ({ project_id }) =>
    ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/design-rules-config`)),
  ),
);

server.registerTool(
  "get_via_in_pad_processes",
  {
    description: "Review via-in-pad operations by board process. Each scope key is specific to this project, stackup and via specification. Partial overlaps and ineligible sites require individual review. This tool grants no approval.",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => {
    type Requirement = { field: string; actual_value?: string; required_value: string };
    type Finding = { code: string; severity: string; location?: {via_id?: string}; detail?: { requirements?: Requirement[] } };
    const { report } = await get<{report:{issues:Finding[]}}>(`/api/v1/projects/${encodeURIComponent(project_id)}/board/design-check`);
    const groups = new Map<string, { specification: unknown; scope_key?: string; status:string; sites:number; example_via?:string }>();
    const individual = [];
    for (const issue of report.issues) {
      if (issue.code !== "DFM_VIA_IN_PAD_PROCESS") continue;
      const find = (field: string) => issue.detail?.requirements?.find(r => r.field === field);
      const spec = find("via_in_pad_process");
      if (spec?.actual_value !== "contained") {
        individual.push({via_id:issue.location?.via_id, reason:spec?.actual_value ?? "site_review", severity:issue.severity});
        continue;
      }
      const scope_key = find("dfm_process_scope")?.required_value;
      const status = scope_key && issue.severity === "info" ? "specified" : "design_review";
      const key = JSON.stringify([spec.required_value, scope_key, status]);
      const group = groups.get(key) ?? { specification:JSON.parse(spec.required_value), scope_key, status, sites:0, example_via:issue.location?.via_id };
      group.sites++;
      groups.set(key,group);
    }
    return ok({processes:[...groups.values()], individual});
  }),
);

server.registerTool("list_fabrication_profiles", {
  annotations: { readOnlyHint: true },
  description: "List JLCPCB FR-4 standard and HDI build-ups for the saved board. Filter by required laser build-up depth per side. Verify actual pad pitch, escape geometry and stack before selecting. Pass a candidate profile to update_design_rules_config.",
  inputSchema: z.object({ project_id: z.string(), minimum_hdi_steps: z.number().int().min(0).max(3).default(0) }),
}, tool(async ({ project_id, minimum_hdi_steps }) => {
  const rules = await get<{layer_count:number; fabrication_profile?:unknown}>(`/api/v1/projects/${encodeURIComponent(project_id)}/design-rules-config`);
  const n = rules.layer_count;
  if (!Number.isInteger(n) || n < 2 || n > 20 || n % 2) throw new Error("Set an even copper layer count (2–20) using a current AIR-EDA API.");
  const candidates = [0,1,2,3].filter(k => k >= minimum_hdi_steps && 2*k+2 <= n).map(k => ({
    build_up: k ? [k,n-2*k,k].join("+") : "standard",
    finishes: k ? ["ENIG"] : ["ENIG","Lead-free HASL","OSP"],
    fabrication_profile: {layer_count:n, hdi_steps:k, finish:"ENIG"},
  }));
  return ok({current:rules.fabrication_profile??null,candidates});
}));

server.registerTool(
  "update_design_rules_config",
  {
    description:
      "Update the PCB design-rule configuration for a project. Pass a partial or full " +
      "DesignRulesConfig — only the fields you include will change. Use this to tighten " +
      "clearances, change via sizes, or switch to a custom preset.",
    inputSchema: z.object({
      project_id: z.string(),
      config: z
        .object({
          fabrication_profile: z.object({
            layer_count: z.number().int().min(2).max(20).multipleOf(2),
            hdi_steps: z.number().int().min(0).max(3),
            finish: z.enum(["ENIG","Lead-free HASL","OSP"]),
            thickness_mm: z.number().positive().optional(),
          }).strict().optional().describe("Apply JLCPCB FR-4 defaults matching the saved layer count. Replaces copper and via defaults. Include required overrides in the same update. HDI requires ENIG."),
          preset: z.string().optional(),
          jlcdfm_assembly_checks: z.boolean().optional().describe("Enable manufacturing DFM using saved copper clearances. Assembly recommendations are information; actual manufacturing violations and missing or incompatible via-in-pad processes block fabrication. Preview export remains available."),
          hdi_enig_requirements: z.boolean().optional().describe("Specify ENIG and build-up constraints using the current HDI profile for submission. Physical stackup data, if present, still has to pass."),
          via_in_pad_tolerance_mm: z.number().finite().nonnegative().optional().describe("Radial placement plus drill radius error budget in millimetres."),
          via_in_pad_plan: z.enum(["unspecified","copper_filled_planarized","epoxy_filled_capped","both"]).optional()
            .describe("Choose the process matching each via type. Check same-net containment, filling, capping and tolerance before submission."),
          physical_stackup: z.object({
            layers: z.array(z.object({
              name: z.string(), kind: z.enum(["copper","core","prepreg","solder_mask","solder_paste","silkscreen"]),
              copper_layer: z.string().optional(), thickness_mm: z.number().positive().optional(),
              material: z.string().optional(), epsilon_r: z.number().positive().optional(),
              loss_tangent: z.number().nonnegative().optional(), color: z.string().optional(),
            }).strict()).min(3),
            copper_finish: z.string().optional(), board_thickness_mm: z.number().positive().optional(),
            impedance_controlled: z.boolean().optional(), edge_connector: z.boolean().optional(),
            edge_connector_bevelled: z.boolean().optional(), castellated_pads: z.boolean().optional(),
            edge_plating: z.boolean().optional(),
          }).strict().optional().describe("Replace the physical board stackup using documented supplier data only. Include all layers in order, thicknesses in mm, and actual surface finish. Never guess missing data."),
          dfm_process_approvals: z.array(z.object({
            geometry_key: z.string().regex(/^via-in-pad-(?:v1:.+|process-v1:[a-f0-9]{64})$/),
            process: z.enum(["epoxy_filled_capped", "copper_filled_planarized"]),
            evidence: z.string().trim().min(1),
            reviewed_by: z.string().trim().min(1),
          }).strict()).optional().describe("Legacy archive field. Omit for submission. Cannot waive missing process requirements or geometry violations."),
          dfm_owner_process_acceptances: z.array(z.object({
            geometry_key: z.string().regex(/^via-in-pad-(?:v1:.+|process-v1:[a-f0-9]{64})$/),
            process: z.enum(["epoxy_filled_capped", "copper_filled_planarized"]),
            reason: z.string().trim().min(1),
            accepted_by: z.string().trim().min(1),
          }).strict()).optional().describe("Legacy archive field. Omit for submission. Cannot waive missing process requirements or geometry violations."),
          min_clearance: z.number().optional(),
          min_edge_clearance: z.number().optional(),
          min_via_clearance: z.number().optional(),
          min_via_hole_clearance: z.number().optional(),
          min_via_track_clearance: z.number().optional(),
          min_via_pad_clearance: z.number().optional(),
          min_pad_track_clearance: z.number().optional().describe("Track to SMD pad; unset = min_clearance (JLCPCB multilayer: 1.0 = 0.1 mm)"),
          min_pth_track_clearance: z.number().optional().describe("Track to plated through-hole pad; unset = SMD pad rule (JLCPCB: 2.8 = 0.28 mm)"),
          default_via_diameter: z.number().optional(),
          default_via_drill: z.number().optional(),
          min_via_diameter: z.number().optional(),
          min_via_drill: z.number().optional(),
          min_track_width: z.number().optional(),
          default_track_width: z.number().optional(),
          default_pour_clearance: z.number().optional(),
        })
        .describe("DesignRulesConfig fields to update (omitted fields stay unchanged)."),
    }),
  },
  tool(async ({ project_id, config }) => {
    // The server merges partial updates atomically. Never overwrite another
    // reviewer's evidence with a stale read of unrelated fields.
    if (config.fabrication_profile || config.via_in_pad_plan !== undefined || config.physical_stackup !== undefined || config.hdi_enig_requirements !== undefined || config.via_in_pad_tolerance_mm !== undefined) {
      const current = await get<Record<string,unknown>>(`/api/v1/projects/${encodeURIComponent(project_id)}/design-rules-config`);
      if (config.fabrication_profile && config.fabrication_profile.layer_count !== current.layer_count) throw new Error("Update AIR-EDA and set the matching board layer count first.");
      if ((config.hdi_enig_requirements !== undefined || config.via_in_pad_tolerance_mm !== undefined) && !("hdi_enig_requirements" in current)) throw new Error("Update the AIR-EDA API for HDI submission requirements.");
      if (!("via_in_pad_plan" in current)) throw new Error("Update the AIR-EDA API before setting the manufacturing plan.");
    }
    const result = await put(
      `/api/v1/projects/${encodeURIComponent(project_id)}/design-rules-config`,
      config,
    );
    return ok(result);
  }),
);

server.registerTool(
  "apply_design_rules_preset",
  {
    description:
      "Apply a named manufacturing preset to a project's design rules (e.g. 'JLCPCB 2-layer', " +
      "'JLCPCB HDI 2-step'). Set an even copper layer count first. HDI requires at least two core layers. Net classes and source rules are preserved.",
    inputSchema: z.object({
      project_id: z.string(),
      preset: z.enum(["JLCPCB 2-layer", "JLCPCB 4-layer", "JLCPCB Standard Multilayer", "JLCPCB HDI 1-step", "JLCPCB HDI 2-step", "JLCPCB HDI 3-step", "Custom"]).describe("Manufacturing preset name"),
    }),
  },
  tool(async ({ project_id, preset }) => {
    const result = await post(
      `/api/v1/projects/${encodeURIComponent(project_id)}/design-rules-config/preset`,
      { preset },
    );
    const validation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/validation`,
    );
    return ok({ config: result, validation: summarizeValidation(validation.report) });
  }),
);

server.registerTool(
  "list_design_rules_presets",
  {
    description:
      "List the available manufacturing presets (JLCPCB 2-layer, JLCPCB 4-layer, Standard Multilayer, HDI 1–3 step, Custom).",
    inputSchema: z.object({}),
  },
  tool(async () => ok(await get("/api/v1/design-rules-presets"))),
);

// ════════════════════════════════════════════════════════════════════
//  Project & schematic tools
// ════════════════════════════════════════════════════════════════════

server.registerTool("list_projects", {
  description: "List projects visible to the authenticated user, including ownership and edit permissions. Use this to find a project ID before reading or editing.",
  annotations: { readOnlyHint: true },
  inputSchema: z.object({}),
}, tool(async () => ok((await get<Record<string, unknown>[]>("/api/v1/projects")).map(compactInfo))));

server.registerTool(
  "ensure_project",
  {
    description:
      "Get an existing project by id, creating an empty one if it does not exist. " +
      "Call this first before editing. Returns compact board counts without geometry; this is not validation. Use include_project=true or get_project only when the full schematic/board is needed.",
    inputSchema: z.object({
      project_id: z.string().describe("Stable project id, e.g. 'my-board'"),
      include_project: z.boolean().default(false),
    }),
  },
  tool(async ({ project_id, include_project }) => {
    const project = await post<ProjectDto>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/ensure`,
    );
    return ok(include_project ? project : {
      id: project.id, name: project.name, ensured: true,
      board: { parts: project.board.parts?.length ?? 0,
        traces: project.board.traces?.length ?? 0, vias: project.board.vias?.length ?? 0 },
    });
  }),
);

server.registerTool(
  "get_project",
  {
    description:
      "Fetch the current in-memory state of a project (components, nets, board, constraints).",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => {
    const project = await get(`/api/v1/projects/${encodeURIComponent(project_id)}`);
    return ok(project);
  }),
);

// Live work uses the project itself; named work groups are recovery boundaries.
server.registerTool("begin_project_activity", {
  description: "Start named AI work directly on this project. Accepted edits appear live in the web editor and are durably snapshotted. Call after ensure_project. Working copies are only for explicitly requested alternatives.",
  inputSchema: z.object({ project_id: nonEmptyId, title: z.string().min(1).max(600) }),
}, tool(async ({ project_id, title }) => {
  const id = `work-${crypto.randomUUID()}`;
  const result = await post<{ activity_id: string }>(`/api/v1/projects/${encodeURIComponent(project_id)}/activity`, { id, title });
  setProjectActivity(project_id, result.activity_id);
  return ok(result);
}));
server.registerTool("update_project_activity", {
  description: "Show current analysis, routing or validation progress in the web activity panel. A stopped activity is refused; re-read and begin a new activity to continue.",
  inputSchema: z.object({ project_id: nonEmptyId, detail: z.string().max(1000) }),
}, tool(async ({ project_id, detail }) => {
  const id = activeProjectActivity(project_id);
  if (!id) throw new Error("begin_project_activity first");
  return ok(await put(`/api/v1/projects/${encodeURIComponent(project_id)}/activity/${encodeURIComponent(id)}`, { status: "running", detail }));
}));
server.registerTool("finish_project_activity", {
  description: "Close this connection's named work as completed or failed. Already accepted edits remain saved and visible; this is not a manufacturing release.",
  inputSchema: z.object({ project_id: nonEmptyId, status: z.enum(["completed", "failed"]).default("completed"), detail: z.string().max(1000).default("") }),
}, tool(async ({ project_id, status, detail }) => {
  const id = activeProjectActivity(project_id);
  if (!id) throw new Error("no active project activity in this connection");
  const result = await put(`/api/v1/projects/${encodeURIComponent(project_id)}/activity/${encodeURIComponent(id)}`, { status, detail });
  setProjectActivity(project_id);
  return ok(result);
}));
server.registerTool("list_project_activity", {
  description: "Read durable named work and individual edits, current_hash/current_sequence, and pagination next_before. History survives a server restart.",
  inputSchema: z.object({ project_id: nonEmptyId, before: z.number().int().positive().optional() }),
}, tool(async ({ project_id, before }) => ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/activity` + (before === undefined ? '' : `?before=${before}`)))));
server.registerTool("stop_project_activity", {
  description: "Stop a named activity. Already accepted edits stay saved; subsequent writes from that activity are refused, including long-running routing commits.",
  inputSchema: z.object({ project_id: nonEmptyId, activity_id: nonEmptyId }),
}, tool(async ({ project_id, activity_id }) => {
  const result = await put(`/api/v1/projects/${encodeURIComponent(project_id)}/activity/${encodeURIComponent(activity_id)}`, { status: "stopped", detail: "停止しました。反映済みの変更は保存されています。" });
  if (activeProjectActivity(project_id) === activity_id) setProjectActivity(project_id);
  return ok(result);
}));
const activityRestoreSchema = z.object({ project_id: nonEmptyId, entry_id: z.number().int().positive().optional(), activity_id: nonEmptyId.optional(), position: z.enum(["before", "after"]) });
server.registerTool("preview_project_activity_restore", {
  description: "Review rewinding to before/after an edit or named work. Select exactly one entry_id or activity_id. Returns the affected range including manual edits, and current_hash/current_sequence for exact restore guards. Read-only.",
  inputSchema: activityRestoreSchema,
}, tool(async ({ project_id, ...target }) => ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/activity/restore-preview`, target))));
server.registerTool("restore_project_activity", {
  description: "Restore the reviewed recovery point using BOTH current_hash and current_sequence from preview. Rewinds all later edits; preserves the prior state in history so restoration can be undone. Stops running activities. A concurrent edit returns 409.",
  inputSchema: activityRestoreSchema.extend({ expected_hash: nonEmptyId, expected_sequence: z.number().int().nonnegative() }),
}, tool(async ({ project_id, ...target }) => {
  const result = await post(`/api/v1/projects/${encodeURIComponent(project_id)}/activity/restore`, target);
  setProjectActivity(project_id);
  return ok(result);
}));

// Durable design versions are distinct from the live revision/Undo history.
server.registerTool("list_project_versions", {
  description: "List durable project checkpoints and get current_hash for optimistic writes. Snapshots include the project-owned library; snapshot_error names any missing definitions.",
  inputSchema: z.object({ project_id: nonEmptyId }),
}, tool(async ({ project_id }) => ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/versions`))));

server.registerTool("save_project_version", {
  description: "Save a named durable checkpoint of design and used library definitions. Read list_project_versions first and pass its exact current_hash; a concurrent edit returns 409.",
  inputSchema: z.object({ project_id: nonEmptyId, message: z.string().trim().min(1), expected_hash: nonEmptyId }),
}, tool(async ({ project_id, message, expected_hash }) => ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/versions`, { message, expected_hash }))));

server.registerTool("compare_project_version", {
  description: "Compare a saved version with current work (default) or another saved version. Returns changed canonical JSON files and the target hash; review before restoring.",
  inputSchema: z.object({ project_id: nonEmptyId, version: z.number().int().positive(), to_version: z.number().int().positive().optional() }),
}, tool(async ({ project_id, version, to_version }) => {
  const path = `/api/v1/projects/${encodeURIComponent(project_id)}/versions/${version}/diff`;
  return ok(await get(path + (to_version === undefined ? '' : `?to=${to_version}`)));
}));

server.registerTool("restore_project_version", {
  description: "Restore a reviewed checkpoint as a NEW version, preserving unsaved work in an automatic checkpoint first. Pass current_hash from compare_project_version against working state. Existing history is retained.",
  inputSchema: z.object({ project_id: nonEmptyId, version: z.number().int().positive(), expected_hash: nonEmptyId }),
}, tool(async ({ project_id, version, expected_hash }) => ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/versions/${version}/restore`, { expected_hash }))));

server.registerTool("list_project_working_copies", {
  description: "List isolated agent working copies of a project and this project's own source/base metadata. Applied copies remain available but cannot be applied twice.",
  inputSchema: z.object({ project_id: nonEmptyId }),
}, tool(async ({ project_id }) => ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/working-copies`))));

server.registerTool("create_project_working_copy", {
  description: "Create an isolated editable project from a specified saved version, including pinned libraries. Leaves the source untouched. Use a new working_copy_id, then target all agent edits at that ID. Git synchronization is not involved.",
  inputSchema: z.object({ project_id: nonEmptyId, version: z.number().int().positive(), working_copy_id: nonEmptyId }),
}, tool(async ({ project_id, version, working_copy_id }) => ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/versions/${version}/working-copies`, { project_id: working_copy_id }))));

server.registerTool("review_project_working_copy", {
  description: "Review base-to-copy canonical JSON differences plus actual AIR-eda validation, board checks, differential signal integrity and endpoint connectivity for source and candidate. Returns a persisted review_token tied to both current design hashes and identities. A changed source yields can_apply=false. Review validation details; this is not manufacturing release.",
  inputSchema: z.object({ working_copy_id: nonEmptyId }),
}, tool(async ({ working_copy_id }) => ok(await post(`/api/v1/projects/${encodeURIComponent(working_copy_id)}/working-copy/review`))));

server.registerTool("apply_project_working_copy", {
  description: "Apply a reviewed working copy as a whole design only while source still matches its saved base and neither design nor validation changed since review. Preserves source/copy checkpoints atomically, retains the copy, consumes the token, and refuses repeated apply. Requires explicit acknowledge_issues for remaining candidate issues. This is not manufacturing release; review the result and apply only within the user's authorization.",
  inputSchema: z.object({ working_copy_id: nonEmptyId, review_token: nonEmptyId, acknowledge_issues: z.boolean().default(false) }),
}, tool(async ({ working_copy_id, review_token, acknowledge_issues }) => ok(await post(`/api/v1/projects/${encodeURIComponent(working_copy_id)}/working-copy/apply`, { review_token, acknowledge_issues }))));

server.registerTool("download_project_archive", {
  description: "Download a portable AIR-eda ZIP with used symbols/footprints/provenance to a local directory. Unpack it for Git. Optionally include all checkpoint history. External 3D models/documents are references only. This is design backup, not manufacturing release.",
  inputSchema: z.object({ project_id: nonEmptyId, output_dir: nonEmptyId, version: z.number().int().positive().optional(), include_history: z.boolean().default(false) }),
}, tool(async ({ project_id, output_dir, version, include_history }) => {
  const files = localFiles();
  const query = new URLSearchParams({ include_history: String(include_history) });
  if (version !== undefined) query.set("version", String(version));
  const response = await apiFetch(`${API_BASE}/api/v1/projects/${encodeURIComponent(project_id)}/download?${query}`);
  if (!response.ok) throw new Error(`project download failed: ${response.status} ${await response.text()}`);
  const bytes = Buffer.from(await response.arrayBuffer());
  const filename = `${project_id.replace(/[^a-zA-Z0-9_-]/g, '_').slice(0, 80)}-${version === undefined ? 'working' : `v${version}`}.air-eda.zip`;
  const root = resolve(output_dir); await files.mkdir(root, { recursive: true });
  const path = join(root, filename); await files.writeFile(path, bytes, { flag: 'wx' });
  return ok({ path, bytes: bytes.length, sha256: createHash('sha256').update(bytes).digest('hex') });
}));

server.registerTool("export_board_3d", {
  description:
    "Write the board as an exact STEP AP214 assembly (<id>.step) plus its mechanical description (<id>.mech.json) " +
    "to a local directory, for mechanical CAD (SolidCraft, FreeCAD, Fusion, SolidWorks). Frame: mm, X right, Y up, " +
    "Z=0 on the board's bottom face, origin at the outline's lower-left corner; mech.json states the frame and how to map back " +
    "to canvas units. The board solid has the true outline (arcs kept), cut-outs and drilled holes (vias only with include_vias). " +
    "Each part is resolved through a 4-layer pipeline without requiring KiCad: (0) mechanical-only footprints (mounting holes, fiducials, test points) emit no body (geometry:\"none\"), " +
    "(1) explicit STEP models (bundled pack, locally installed/cached official STEP, or shared contribution marked model_source:\"contributed\", geometry:\"model\"), " +
    "(2) AIR-eda's pure-Rust parametric 3D generator for standard SMD/THT packages (chips, LEDs, QFN/DFN, SOIC/VSSOP/SOT/QFP, crystals, pin headers/sockets, USB receptacles, switches, electrolytics, DIP, shrouded connectors; geometry:\"parametric\"), " +
    "(3) placeholder box (1 mm, or a contributed datasheet height) only for unrecognised custom footprints (geometry:\"box\"; preview_footprint_model attaches a model or datasheet height). " +
    "Pass fetch_official_models=true in desktop mode to optionally download and SHA-256-cache official KiCad STEP models before exporting. " +
    "Per part, mech.json gives side, origin, axes, body_bounds, height_mm with height_source (\"model\": never less than the real part; \"declared\": contributed datasheet height; \"parametric\": standard package estimate; \"none\": non-populated mechanical feature; \"unknown\": do not use for clearance) and protrusion_other_side_mm for leads through the board; zones lists the board's keep-outs and " +
    "height limits (mech-… ones come from preview_mechanical_constraints). Holes that cannot be cut " +
    "are listed in skipped_holes with the reason. Use mech.json numbers to drive CAD sketches and the STEP for fit checks; quote " +
    "mechanical_fingerprint back when returning constraints. In SolidCraft open it with names:\"instance\"; a shared model's later " +
    "occurrences then carry their part's name inside the body name's path. Read-only; refuses a board without an outline.",
  inputSchema: z.object({
    project_id: nonEmptyId,
    output_dir: nonEmptyId,
    include_vias: z.boolean().default(false),
    fetch_official_models: z.boolean().default(false).describe("In desktop mode without a bundled pack, optionally download & cache official KiCad STEP models on demand before exporting."),
    overwrite: z.boolean().default(false).describe("Replace existing <id>.step / <id>.mech.json in output_dir."),
  }),
  annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true, openWorldHint: false },
}, tool(async ({ project_id, output_dir, include_vias, fetch_official_models, overwrite }) => {
  const files = localFiles();
  const base = `${API_BASE}/api/v1/projects/${encodeURIComponent(project_id)}/export/board-3d?include_vias=${include_vias}`;
  const described = await apiFetch(`${base}&format=json&fetch_official_models=${fetch_official_models}`);
  if (!described.ok) throw new Error(`board 3D export failed: ${described.status} ${await described.text()}`);
  const mech = await described.json() as { mechanical_fingerprint: string; step_sha256: string; summary: unknown; board: unknown; frame: unknown; skipped_holes: unknown[] };
  const stepResponse = await apiFetch(`${base}&format=step`);
  if (!stepResponse.ok) throw new Error(`board 3D export failed: ${stepResponse.status} ${await stepResponse.text()}`);
  const step = Buffer.from(await stepResponse.arrayBuffer());
  const stepSha = createHash('sha256').update(step).digest('hex');
  // Both requests must describe the same board: an edit in between would
  // pair a STEP with numbers that no longer match it.
  if (stepSha !== mech.step_sha256 || stepResponse.headers.get('x-mechanical-fingerprint') !== mech.mechanical_fingerprint) {
    throw new Error('the board changed between the STEP and JSON requests; run export_board_3d again');
  }
  const stem = project_id.replace(/[^a-zA-Z0-9_-]/g, '_').slice(0, 80);
  const root = resolve(output_dir); await files.mkdir(root, { recursive: true });
  const stepPath = join(root, `${stem}.step`);
  const mechPath = join(root, `${stem}.mech.json`);
  const flag = overwrite ? 'w' : 'wx';
  const mechText = JSON.stringify(mech, null, 2) + '\n';
  await files.writeFile(stepPath, step, { flag });
  await files.writeFile(mechPath, mechText, { flag });
  return ok({
    step_path: stepPath,
    mech_path: mechPath,
    step_sha256: stepSha,
    mech_sha256: createHash('sha256').update(mechText).digest('hex'),
    mechanical_fingerprint: mech.mechanical_fingerprint,
    frame: mech.frame,
    board: mech.board,
    summary: mech.summary,
    skipped_holes: mech.skipped_holes,
  });
}));

server.registerTool("preview_mechanical_constraints", {
  description:
    "Bring enclosure decisions from mechanical CAD back to the board, as one previewed candidate. Write the constraints " +
    "in the frame of an export_board_3d export (mm, X right, Y up, origin and axes as its mech.json states) and quote its " +
    "mechanical_fingerprint as based_on; a board that changed since is refused unless allow_drift. Schema " +
    "\"air-eda.mechanical-constraints/1\": outline {kind:\"polygon\", vertices:[{point:[x,y], corner?:{kind:\"fillet\",radius_mm}|" +
    "{kind:\"chamfer\",size_mm}}]} or {kind:\"circle\", center, radius_mm} (replaces any drawn outline); parts[] {part_id|refdes, " +
    "origin:[x,y] (footprint origin, as mech.json parts[].origin) or hole_center:[x,y] (a part with one drilled hole, e.g. a " +
    "mounting hole), rotation_deg?, lock? (default true, reason \"enclosure: …\"), tolerance_mm?, reason?}; height_limits[] " +
    "{polygon:[[x,y],…], side: top|bottom|both, max_height_mm, reason?}; keepouts[] {polygon, side, reason?} (no parts). " +
    "Zones are keep-outs owned by this import (id mech-…): the file is the whole truth about them, so ones it no longer lists " +
    "are removed. Locked parts move or unlock only with unlock_locked. Returns the operations, the board preview, " +
    "revealed_intent_issues (new height/keep-out violations the constraints expose; they do not block) and candidate_id: " +
    "show the user, then apply with apply_board_candidate. An empty operation list means the board already matches.",
  inputSchema: z.object({
    project_id: nonEmptyId,
    constraints_path: z.string().min(1).optional().describe("Local mechanical-constraints.json (stdio server only)."),
    constraints: z.record(z.string(), z.unknown()).optional().describe("The constraints object inline, instead of a path."),
    allow_drift: z.boolean().default(false),
    unlock_locked: z.boolean().default(false),
  }),
  annotations: { readOnlyHint: true, openWorldHint: false },
}, tool(async ({ project_id, constraints_path, constraints, allow_drift, unlock_locked }) => {
  if ((constraints_path === undefined) === (constraints === undefined)) throw new Error("give exactly one of constraints_path or constraints");
  let body = constraints;
  if (constraints_path !== undefined) {
    const files = localFiles();
    body = JSON.parse(await files.readFile(resolve(constraints_path), "utf8"));
  }
  return ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/mechanical-constraints/preview`, {
    constraints: body, allow_drift, unlock_locked,
  }));
}));

// ── Shared 3D models and datasheet heights for footprints ─────────────
const FOOTPRINT_MODEL_LICENSES = ["self-made", "CC0-1.0", "CC-BY-4.0", "CC-BY-SA-4.0", "KiCad-libraries", "manufacturer-redistributable"] as const;
const footprintModelInput = {
  project_id: nonEmptyId,
  part: nonEmptyId.describe("The board part to attach to: its reference designator (e.g. U3) or part id."),
  step_path: z.string().min(1).optional().describe("Local STEP file of the part's 3D model (stdio server only; at most 16 MiB)."),
  model_id: z.string().regex(/^[0-9a-f]{64}$/).optional().describe("Reuse a model the server already has (a bundled KiCad model or a contributed one) instead of step_path."),
  offset: z.tuple([z.number(), z.number(), z.number()]).optional().describe("KiCad model offset, mm, about the footprint origin (Y up, Z up from the board face). Preview suggests one."),
  rotate: z.tuple([z.number(), z.number(), z.number()]).optional().describe("KiCad model rotation, degrees, about X, Y, Z."),
  footprint_name: z.string().min(1).max(200).optional().describe("For a KiCad import whose library footprint name was not recorded: the name to preview under (record it with set_footprint_library_name before contributing)."),
  declared_height: z.object({
    mm: z.number().positive().max(100).describe("Maximum body height above the board face, from the datasheet."),
    document: z.string().min(1).describe("The datasheet it comes from (part number, title, revision)."),
    url: z.string().optional(),
    page: z.string().optional(),
  }).optional(),
  license: z.enum(FOOTPRINT_MODEL_LICENSES).optional().describe("Required with a new model: it is shared with every user, so only redistributable models are accepted."),
  source: z.object({
    url: z.string().optional().describe("Where the model came from; required for manufacturer-redistributable (the page whose terms allow redistribution)."),
    attribution: z.string().optional().describe("Who made the model; required for CC-BY licences."),
    note: z.string().optional(),
  }).optional(),
  expected_revision: z.number().int().positive().optional().describe("Replacing your own contribution: the revision preview reported as existing.revision."),
};

async function footprintModelBody(args: { part: string; step_path?: string; model_id?: string; offset?: number[]; rotate?: number[]; footprint_name?: string; declared_height?: unknown; license?: string; source?: unknown; expected_revision?: number }) {
  const { step_path, ...rest } = args;
  let step_base64: string | undefined;
  if (step_path !== undefined) {
    const files = localFiles();
    const bytes = await files.readFile(resolve(step_path));
    if (bytes.length > 16 * 1024 * 1024) throw new Error("the STEP file exceeds 16 MiB");
    step_base64 = bytes.toString("base64");
  }
  return { ...rest, ...(step_base64 ? { step_base64 } : {}) };
}

server.registerTool("preview_footprint_model", {
  description:
    "Check a 3D model and/or datasheet height for a part's footprint before sharing it (read-only). Use when export_board_3d or the " +
    "board check reports a part with height_source \"unknown\" / BOARD_COMPONENT_HEIGHT_UNVERIFIED. Contributions are shared: once stored, " +
    "every project whose footprint has the same library name and land pattern (pads) gets the model, including KiCad imports at any " +
    "rotation or on the back. Reports: key (footprint_name, land_pattern, contribution_id), existing (a contribution already there), " +
    "candidates (contributions with the same pads under other names: for an unnamed import, check the part's datasheet before adopting one " +
    "with set_footprint_library_name), library_candidates (library footprints with the same pads; bundled_model:true ones bring their KiCad " +
    "model once the name is recorded), parts_with_same_land_pattern in this board, model (units, placed_bounds_mm vs pads_bounds_mm, " +
    "pad_overlap, height_mm, underside_mm, suggested_offset), instance (how it lands on this part, via the same code as the STEP export), " +
    "problems (must be fixed; nothing can be stored while any remain) and warnings. Bundled KiCad models always win; a footprint that has one " +
    "cannot be given another. Adjust offset/rotate from suggested_offset and preview again until problems is empty and the fit looks right " +
    "(export_board_3d + a CAD view is the visual check), then contribute_footprint_model with the identical arguments.",
  inputSchema: z.object(footprintModelInput),
  annotations: { readOnlyHint: true, openWorldHint: false },
}, tool(async ({ project_id, ...args }) => ok(await post(
  `/api/v1/projects/${encodeURIComponent(project_id)}/footprint-models/preview`, await footprintModelBody(args)))));

server.registerTool("contribute_footprint_model", {
  description:
    "Share a 3D model and/or datasheet height for a footprint with every AIR-eda user, after preview_footprint_model reported no problems " +
    "(send the identical arguments). The server records you as the author; the contribution is \"unreviewed\" until reviewed, only you or an " +
    "administrator can replace it (pass expected_revision) or remove it, and earlier revisions are archived. Ask the user before contributing: " +
    "it publishes the model file and its source to everyone. Afterwards export_board_3d, the board check and the 3D view use it (height_source " +
    "\"model\" or \"declared\", model_source \"contributed\"). Refused (stored:false with the preview) while any problem remains.",
  inputSchema: z.object(footprintModelInput),
  annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: false, openWorldHint: true },
}, tool(async ({ project_id, ...args }) => {
  try {
    const result = await post<Record<string, unknown>>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/footprint-models`, await footprintModelBody(args));
    return ok({ stored: true, ...result });
  } catch (error) {
    if (error instanceof ApiError && error.status === 422 && error.body && typeof error.body === "object") {
      return ok({ stored: false, ...(error.body as Record<string, unknown>) });
    }
    throw error;
  }
}));

server.registerTool("set_footprint_library_name", {
  description:
    "Record which library footprint (\"Library:Name\", e.g. Package_TO_SOT_SMD:SOT-23) KiCad-imported parts were placed from. Imports made " +
    "before AIR-eda kept these names have none, so shared 3D models cannot reach them; preview_footprint_model's candidates list " +
    "contributions with the same pads. When the named library footprint has a bundled KiCad model and the same pads, the parts use that model " +
    "right away (nothing to contribute). Confirm the name from the part's datasheet or the original KiCad project before recording it. " +
    "A project edit (one undo step); returns which model each part now gets.",
  inputSchema: z.object({
    project_id: nonEmptyId,
    parts: z.array(nonEmptyId).min(1).describe("Reference designators or part ids placed from this footprint."),
    footprint_name: z.string().min(1).max(200),
  }),
  annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true, openWorldHint: false },
}, tool(async ({ project_id, parts, footprint_name }) => ok(await post(
  `/api/v1/projects/${encodeURIComponent(project_id)}/footprint-names`, { parts, footprint_name }))));

server.registerTool("list_footprint_models", {
  description: "List shared footprint 3D model / datasheet-height contributions (footprint_name, land_pattern, model, declared height, license, author, revision, review status). Filter by name text or by an exact land_pattern from preview_footprint_model.",
  inputSchema: z.object({
    query: z.string().optional(),
    land_pattern: z.string().optional(),
    limit: z.number().int().positive().max(2000).default(200),
  }),
  annotations: { readOnlyHint: true, openWorldHint: false },
}, tool(async ({ query, land_pattern, limit }) => {
  const params = new URLSearchParams({ limit: String(limit) });
  if (query) params.set("q", query);
  if (land_pattern) params.set("land_pattern", land_pattern);
  return ok(await get(`/api/v1/footprint-models?${params}`));
}));

server.registerTool("remove_footprint_model", {
  description: "Withdraw a shared footprint model contribution (author or administrator only). The record is archived, not lost; every board that used it falls back to no model. Ask the user first: it affects other users' boards.",
  inputSchema: z.object({ contribution_id: z.string().regex(/^[0-9a-f]{32}$/) }),
  annotations: { readOnlyHint: false, destructiveHint: true, idempotentHint: true, openWorldHint: true },
}, tool(async ({ contribution_id }) => ok(await del(`/api/v1/footprint-models/${contribution_id}`))));

server.registerTool("import_project_archive", {
  description: "Import a local AIR-eda project ZIP under a NEW project_id, including any checkpoint history. Verifies hashes and dependencies; refuses existing IDs and does not overwrite the shared library.",
  inputSchema: z.object({ archive_path: nonEmptyId, project_id: nonEmptyId }),
}, tool(async ({ archive_path, project_id }) => {
  const files = localFiles();
  const bytes = await files.readFile(resolve(archive_path));
  if (bytes.length > 64 * 1024 * 1024) throw new Error('project ZIP exceeds 64 MiB');
  const response = await apiFetch(`${API_BASE}/api/v1/projects/import?project_id=${encodeURIComponent(project_id)}`, { method: 'POST', headers: { 'content-type': 'application/zip' }, body: bytes });
  const result = await response.json();
  if (!response.ok) throw new Error(`project import failed: ${response.status} ${JSON.stringify(result)}`);
  return ok(result);
}));

server.registerTool(
  "get_selection",
  {
    description:
      "Read what the person has selected in the web editor right now, so 'these parts' or 'this trace' " +
      "resolves without asking for refdes. Returns view ('pcb' | 'schematic'), age_seconds, and items " +
      "resolved against the live project: PCB parts carry refdes/value/component_path/x/y/rotation/side " +
      "and pin→net; traces/vias carry net, layer and geometry; schematic components carry pin→net and " +
      "their placed board_parts (module_id says which sheet). `missing` lists ids that no longer exist. " +
      "selection=null means no editor has reported one. The selection is a pointer, not approval: still " +
      "inspect and preview before changing anything, and re-read it if age_seconds is large. " +
      "A selected trace or via also carries `connection`: the pins its net has in the schematic, the pads " +
      "its copper island physically reaches, schematic pins it does not reach (and which are unplaced), " +
      "and foreign-net pads it lands on — the evidence for 'this trace is still connected to X'. " +
      "`active_side` is the board side being viewed. `seq` changes with every new selection: pass the seq " +
      "the person's instruction was about as expect_seq before acting, and a 409 means they have selected " +
      "something else since — re-read and confirm instead of editing the old target.",
    inputSchema: z.object({ project_id: nonEmptyId, expect_seq: z.number().int().positive().optional() }),
  },
  tool(async ({ project_id, expect_seq }) => {
    const query = new URLSearchParams();
    if (expect_seq) query.set("expect_seq", String(expect_seq));
    return ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/selection?${query}`));
  }),
);

server.registerTool(
  "add_component",
  {
    description:
      "Add a component to the schematic (as a ChangeSet), then re-run ERC/DRC. " +
      "Search with search_library, inspect the chosen id with get_library_part, then pass that id as symbol_ref. " +
      "footprint_ref should be a 'Library:Name' footprint or a curated ref (e.g. 'R_0603'). " +
      "This does not place the symbol on the sheet: call arrange_schematic once the parts are in, " +
      "rather than picking coordinates yourself. For a rail, prefer a power port symbol " +
      "(search_library 'power GND', 'power +3V3') over wiring every pin together.",
    inputSchema: z.object({
      project_id: z.string(),
      id: z.string().describe("Unique component id within the project, e.g. 'cmp-r1'"),
      refdes: z.string().describe("Reference designator, e.g. 'R1'"),
      value: z.string().default("").describe("Value/label, e.g. '10k'"),
      symbol_ref: librarySymbolRef,
      footprint_ref: z.string().optional(),
      rationale: z.string().optional().describe("Why this component is added"),
    }),
  },
  tool(async ({ project_id, id, refdes, value, symbol_ref, footprint_ref, rationale }) => {
    return applyAndValidate(
      project_id,
      [
        {
          op: "add_component",
          component: {
            id,
            refdes,
            value: value ?? "",
            footprint_ref: footprint_ref ?? null,
            symbol_ref,
          },
        },
      ],
      rationale ?? `Add ${refdes}`,
    );
  }),
);

server.registerTool(
  "connect_net",
  {
    description:
      "Connect one or more pins to a named net (creates the net if missing), then re-run ERC/DRC. " +
      "Each pin is 'componentId:pinNumber', e.g. 'cmp-r1:1'. Power nets use names like GND/VCC/+3V3. " +
      "style decides how it is DRAWN, not what it connects — the netlist is identical either way. " +
      "Prefer the default style=\"wire\" within a functional block, including local power/ground, " +
      "decoupling, dividers and RC filters. Use style=\"label\" for connections between blocks or " +
      "genuinely long connections, not merely because the net is a rail or has more than four pins. " +
      "For a global net, wire each local pin group in separate calls with the same net_name; " +
      "each group gets one naming label and groups in the same module connect by name. " +
      "Each label reads away from its part: a pin pointing left gets a " +
      "left-reading label, so labels on a connector's left-side pins sit outside the body without any extra call. " +
      "Keep local circuit topology visible instead of putting an isolated label on every pin.",
    inputSchema: z.object({
      project_id: z.string(),
      net_name: z.string().describe("Net name, e.g. 'GND', 'VCC', 'NET_LED'"),
      pins: z
        .array(z.string())
        .min(1)
        .describe("Pins to attach, each 'componentId:pinNumber' (e.g. ['cmp-r1:2','cmp-c1:1'])"),
      style: z
        .enum(["wire", "label"])
        .optional()
        .describe("How to draw it: 'wire' (default) or 'label' (ordinary named label at each pin, no wire)"),
      rationale: z.string().optional(),
    }),
  },
  tool(async ({ project_id, net_name, pins, style, rationale }) => {
    // `rationale` remains accepted for the tool contract, but this is now an
    // intent endpoint rather than a client-assembled netlist ChangeSet: the
    // server is the only place allowed to choose the route's geometry.
    void rationale;
    return connectPinsAndValidate(project_id, net_name, pins, style ?? "wire");
  }),
);

server.registerTool(
  "connect_nets",
  {
    description:
      "Connect multiple named nets atomically after arrange_schematic. Prefer style=wire within functional blocks, including local power/ground and decoupling; reserve style=label for connections between blocks or genuinely long connections. Repeat a net_name in separate entries to wire local pin groups joined by name within one module (e.g. two +3V3 entries, one per IC and its nearby decoupling capacitors). Do not label every endpoint just because a net is a rail or has many pins. Authors wires/labels and verifies every requested pin survives geometric connectivity. One undo step and validation per batch. A bad pin or conflicting connection leaves the project unchanged.",
    inputSchema: z.object({
      project_id: z.string(),
      nets: z.array(z.object({
        net_name: z.string().trim().min(1),
        pins: z.array(z.string().min(1)).min(1),
        style: z.enum(["wire", "label"]).default("wire"),
        module_id: z.string().optional(),
      })).min(1).max(256),
    }),
  },
  tool(async ({ project_id, nets }) => {
    const applied = await post<{ applied_changeset_id?: string }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/schematic/connect-nets`, { nets },
    );
    const validation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/validation`,
    );
    return ok({ connected_nets: nets.length, changeset_id: applied.applied_changeset_id,
      validation: summarizeValidation(validation.report) });
  }),
);

server.registerTool(
  "set_net_style",
  {
    description:
      "Change how an existing net is drawn, without touching connectivity. " +
      "This is a whole-net style operation: 'label' replaces its wires with a named stub at every pin; " +
      "'wire' puts the wires back. Preserve local wired groups on global nets. " +
      "For SCH_NET_SHOULD_BE_LABELED, first move related parts closer or label only inter-block connections, " +
      "rather than converting the whole net to labels.",
    inputSchema: z.object({
      project_id: z.string(),
      net_name: z.string(),
      style: z.enum(["wire", "label"]),
      module_id: z.string().optional().describe("Defaults to the top module"),
      rationale: z.string().optional(),
    }),
  },
  tool(async ({ project_id, net_name, style, module_id, rationale }) =>
    applyAndValidate(
      project_id,
      [{ op: "set_net_style", net_name, style, module_id }],
      rationale ?? `Draw ${net_name} as ${style}`,
    ),
  ),
);

server.registerTool(
  "set_no_connect",
  {
    description:
      "Mark pins as deliberately unused with a no-connect cross (KiCad's NC flag), or clear the mark. " +
      "run_design_check warns ERC_UNCONNECTED_PIN for every symbol pin on no net; flag the pins the " +
      "datasheet says to leave open (NC pins, unused GPIO, unused op-amp sections) so the remaining " +
      "warnings are real omissions. A flagged pin that is connected reports ERC_NO_CONNECT_CONNECTED. " +
      "Netlist is unchanged. One ChangeSet / undo step for the whole batch.",
    inputSchema: z.object({
      project_id: z.string(),
      pins: z.array(z.string().min(1)).min(1).describe("Pins as 'componentId:pinNumber', e.g. ['u1:4','u1:5']"),
      no_connect: z.boolean().default(true).describe("true marks the pins; false clears the mark"),
      module_id: z.string().optional().describe("Defaults to the top module"),
      rationale: z.string().optional(),
    }),
  },
  tool(async ({ project_id, pins, no_connect, module_id, rationale }) =>
    applyAndValidate(
      project_id,
      pins.map((pin) => ({ op: "set_no_connect" as const, pin, no_connect, module_id })),
      rationale ?? `${no_connect ? "Mark" : "Clear"} no-connect on ${pins.join(", ")}`,
    ),
  ),
);

const functionalBlocksSchema = z.array(z.object({
  name: z.string().trim().min(1),
  component_ids: z.array(z.string().min(1)).min(1),
}).strict()).max(256).optional().describe(
  "Functional blocks in reading order. Include every physical component on this sheet exactly once; all symbol units follow. Prefer IC plus its local support parts over groups by part type. Empty/omitted uses legacy role zones. This places parts within one page; create modules separately for multiple pages.",
);

server.registerTool(
  "arrange_schematic",
  {
    description:
      "Arrange the top schematic page. Supply blocks to keep each function's IC, passives and connector together " +
      "in compact groups that wrap at the paper width. Without blocks, uses legacy part-role zones. " +
      "Plan multiple pages as child modules before adding/wiring a large circuit; this tool does not split pages. " +
      "Existing placements are preserved unless replace=true. Returns block/zone bounds and readability checks.",
    inputSchema: z.object({
      project_id: z.string(),
      blocks: functionalBlocksSchema,
      origin_x: z.number().optional().describe("Top-left of the layout (canvas units, default 100)"),
      origin_y: z.number().optional(),
      gap: z.number().optional().describe("Space between symbols inside a zone (default 40)"),
      zone_gap: z.number().optional().describe("Space between zones (default 160)"),
      max_height: z
        .number()
        .optional()
        .describe("A zone taller than this wraps into another column (default 1400)"),
      replace: z
        .boolean()
        .optional()
        .describe("Re-place everything, discarding existing placements"),
    }),
  },
  tool(async ({ project_id, ...options }) => {
    const result = (await post(
      `/api/v1/projects/${encodeURIComponent(project_id)}/schematic/arrange`,
      options,
    )) as {
      placed: number;
      kept: number;
      blocks: unknown[];
      zones: Array<{ label: string; left: number; top: number; right: number; bottom: number; components: string[] }>;
    };
    const validation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/schematic/design-check`,
    );
    return ok({
      placed: result.placed,
      kept: result.kept,
      zones: result.zones,
      blocks: result.blocks,
      validation: summarizeValidation(validation.report),
    });
  }),
);

server.registerTool(
  "remove_component",
  {
    description:
      "Remove a component by id from the schematic, then re-run ERC/DRC. " +
      "Pins referencing it are pruned from nets automatically.",
    inputSchema: z.object({
      project_id: z.string(),
      component_id: z.string(),
      occurrence: z
        .number()
        .int()
        .optional()
        .describe("If several components share the id, which 0-based occurrence to remove"),
      rationale: z.string().optional(),
    }),
  },
  tool(async ({ project_id, component_id, occurrence, rationale }) => {
    return applyAndValidate(
      project_id,
      [{ op: "remove_component", component_id, occurrence }],
      rationale ?? `Remove ${component_id}`,
    );
  }),
);

server.registerTool(
  "replace_part",
  {
    description:
      "Update a component's value / footprint_ref / symbol_ref in place, then re-run ERC/DRC.",
    inputSchema: z.object({
      project_id: z.string(),
      target_component_id: z.string(),
      value: z.string().optional(),
      footprint_ref: z.string().optional(),
      symbol_ref: z.string().optional(),
      rationale: z.string().optional(),
    }),
  },
  tool(async ({ project_id, target_component_id, value, footprint_ref, symbol_ref, rationale }) => {
    return applyAndValidate(
      project_id,
      [
        {
          op: "replace_part",
          target_component_id,
          replacement: { value, footprint_ref, symbol_ref },
        },
      ],
      rationale ?? `Replace part on ${target_component_id}`,
    );
  }),
);

server.registerTool(
  "apply_changeset",
  {
    description:
      "Advanced: apply a raw list of ChangeSet operations in one atomic set, then re-run ERC/DRC. " +
      "Use for adding parts or board edits. Arrange parts, then use connect_nets for schematic connections. " +
      "For part additions set component.symbol_ref to the exact search_library result id. Operation shapes: add_component{component}, " +
      "set_net_style{net_name,style,module_id?}, remove_component{component_id,occurrence?}, " +
      "replace_part{target_component_id,replacement}, update_constraint{rule}, add_board_zone{zone:{id,layer,net_name,outline:[[x,y],...],clearance,edge_clearance,thermal_relief,spoke_width}}, remove_board_zone{zone_id}.",
    inputSchema: z.object({
      project_id: z.string(),
      operations: z
        .array(z.record(z.string(), z.any()))
        .min(1)
        .describe("Array of ChangeSet operation objects, each with an 'op' field"),
      rationale: z.string().optional(),
    }),
  },
  tool(async ({ project_id, operations, rationale }) => {
    return applyAndValidate(
      project_id,
      operations as unknown as ChangeSetOperation[],
      rationale ?? "Batch edit",
    );
  }),
);

server.registerTool(
  "preview_board_changeset",
  {
    description:
      "Required before applying manual copper, placement, or pours. set_part_soldermask_expansion={op,component_path,expansion} sets a per-side mask growth in canvas units for one exact component occurrence; null removes the override. It is bound to the current footprint; a changed footprint is a validation error. " +
      "Dry-run add_trace/remove_trace/add_via/remove_via/move_part/place_part/add_board_zone/remove_board_zone on a clone. add_trace also accepts front_silkscreen/back_silkscreen with no net_name; legend width/mask/edge checks apply. board_outline strokes also accept no net_name: replace the full outline atomically with placement/copper; the final outline must be one finite, closed, simple loop. New pours use the candidate outline, and copper outside a shrunken board still blocks apply. set_board_silkscreen_policy={op,policy:{min_line_width,mask_clearance,edge_clearance}} opts this board into widening and dropping unsafe optional library outline segments; dimensions are canvas units (10=1mm), null restores legacy. set_board_soldermask_expansion={op,expansion} sets per-side mask growth in canvas units: null keeps the 0.05 mm default, 0 requests manufacturer-qualified 1:1 pad openings. Authored legend is checked, never resized or dropped. place_part is limited to an existing physical identity with unchanged pad numbers, permitting a footprint replacement preview. State/history/persistence are unchanged. Returns compact before/after board-DRC counts, new issues, regression issues, safe_to_apply, affected-net routing progress, and before/after whole-net metrics plus signal-integrity deltas for every affected saved differential constraint. Foreign copper/placement changes that cut a pair reference plane also include that pair in the metrics. A new affected-pair signal issue makes safe_to_apply=false. Trace/via/zone IDs are guarded before sending; replace an existing ID only by removing it in the same changeset. Clearance/short issues carry detail.collision with both object IDs (trace/via/pad+part), layer, actual_gap_mm, required_gap_mm, the rule and nearest points, so the counterpart needs no second search. moved_parts gives each moved part's origin, body centre, courtyard_bounds, oriented courtyard_corners, has_plated_pads and resolved pad rectangles before/after. A locked part (set_part_lock) cannot be moved. The response carries candidate_id and base_revision: apply the reviewed result with apply_board_candidate instead of re-sending the operations.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      operations: z.array(manualCopperOperationSchema).min(1).describe("Clone-only copper/placement/pour operations. add_trace={op,trace:{id,layer,width,net_name,x1,y1,x2,y2}}; add_via={op,via:{id,x,y,diameter,drill,net_name}}; move_part={op,part_id,x?,y?,rotation?,flipped?,layer?:front|back}; add_board_zone={op,zone:{id,layer,net_name,outline:[[x,y],...],clearance,edge_clearance,thermal_relief,spoke_width}}; remove_board_zone={op,zone_id}."),
      rationale: z.string().optional(),
    }),
  },
  tool(async ({ project_id, operations, rationale }) => {
    const typed = operations as unknown as ChangeSetOperation[];
    if (hasBoardObjectAdditions(typed)) {
      const project = await get<ProjectDto>(`/api/v1/projects/${encodeURIComponent(project_id)}`);
      assertNoImplicitBoardIdReplacement(typed, {
        traceIds: (project.board.traces ?? []).map((trace) => trace.id),
        viaIds: (project.board.vias ?? []).map((via) => via.id),
      });
    }
    return ok(await previewBoardChangeSet(project_id, makeChangeSet(typed, rationale ?? "Manual copper/placement preview")));
  }),
);

server.registerTool(
  "preview_part_move",
  {
    description:
      "Clone-only impact report for moving placed parts, before any copper is touched. For each moved part: " +
      "attached_copper (traces/vias that reached its old pads and will stay behind), and region_occupants — " +
      "every trace, via, pour and part on ANY layer within the new courtyard plus margin_mm (default 1 mm), " +
      "tagged same_side / opposite_side / inner_layer / all_layers with its edge distance. move_only is the " +
      "exact board preview of the bare move. With repair=true it also builds one candidate: the same moves plus " +
      "an A* re-route of the moved pads' nets (pour nets excluded unless reroute_nets names them; the router " +
      "replaces all routed copper of those nets), with metrics for comparing candidates (moved parts, traces/vias " +
      "removed and added, re-routed copper length, narrowest width per net). Every preview carries a " +
      "candidate_id for apply_board_candidate; apply only one with safe_to_apply=true. Locked parts are refused.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      operations: z.array(z.object({
        op: z.literal("move_part"), part_id: nonEmptyId,
        x: z.number().finite().optional(), y: z.number().finite().optional(),
        rotation: z.number().finite().optional(), flipped: z.boolean().optional(),
        layer: z.enum(["front", "back"]).optional(),
      }).strict()).min(1),
      margin_mm: z.number().min(0).max(20).optional(),
      repair: z.boolean().optional(),
      reroute_nets: z.array(nonEmptyId).optional(),
      max_iterations: z.number().int().min(1).max(8).optional(),
    }),
  },
  tool(async ({ project_id, ...request }) =>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/move-preview`, request)),
  ),
);

server.registerTool(
  "preview_project_changeset",
  {
    description:
      "Clone-only preview of ANY ChangeSet — schematic, board and sourcing operations together — through the " +
      "same wire migration and net refresh an apply runs. Use it for changes whose halves must land together: a " +
      "pin remap or part replacement plus removal/re-route of the old net's copper plus re-selection of parts. " +
      "Returns pin_net_changes (every pin of the top-level expansion whose net changed), module_pin_net_changes " +
      "(per module definition, including modules the top does not instantiate), the ERC/DRC delta, the board DRC/regression delta " +
      "with affected-net connectivity, stranded_copper (traces/vias still reaching a pad whose net is now " +
      "different — the old route left behind), sourcing selections that went stale, blockers, safe_to_apply and " +
      "a candidate_id. Apply it whole with apply_board_candidate; if it is not safe, add the missing repair to the " +
      "same changeset and preview again instead of applying half.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      operations: z.array(z.record(z.string(), z.any())).min(1),
      rationale: z.string().optional(),
    }),
  },
  tool(async ({ project_id, operations, rationale }) =>
    ok(await previewProjectChangeSet(
      project_id,
      makeChangeSet(operations as unknown as ChangeSetOperation[], rationale ?? "Project change preview"),
    )),
  ),
);

server.registerTool(
  "apply_board_candidate",
  {
    description:
      "Apply a change exactly as preview_board_changeset, preview_part_move, preview_placement_autoroute or " +
      "preview_project_changeset prepared it, " +
      "by the candidate_id that preview returned. The server applies its stored operations, so nothing is " +
      "re-sent or rebuilt. Preview DRC/safety flags are advisory and do not block apply. Refused only when the project changed " +
      "after the preview (base_revision != current_revision) or footprint geometry changed — preview again against the current board. " +
      "A candidate applies once; it is held in memory and lost on server restart. Re-validates afterwards.",
    inputSchema: z.object({ project_id: nonEmptyId, candidate_id: nonEmptyId }),
  },
  tool(async ({ project_id, candidate_id }) => {
    const applied = await post<{ candidate_id: string; revision: string; result?: { applied_changeset_id?: string } }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/board/candidates/${encodeURIComponent(candidate_id)}/apply`,
      {},
    );
    const validation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/validation`,
    );
    return ok({
      candidate_id: applied.candidate_id,
      revision: applied.revision,
      changeset_id: applied.result?.applied_changeset_id,
      validation: summarizeValidation(validation.report),
    });
  }),
);

server.registerTool(
  "preview_placement_autoroute",
  {
    description:
      "Clone-only preview that combines explicit part moves with AIR-eda's negotiated A* autorouter. " +
      "Use when a placement change would otherwise invalidate existing copper or leave new nets unrouted. " +
      "Returns the complete ordered ChangeSet operations plus the same board DRC, affected-net connectivity, " +
      "and differential-integrity gate as preview_board_changeset. Apply only those exact returned operations " +
      "through preview_board_changeset, and only if safe_to_apply=true, regression_issue_count=0, all affected " +
      "nets are non-decreasing, and new_signal_issues is empty. Optional net_order routes one net at a " +
      "time in the supplied order while retaining prior candidate copper; it is for controlled experiments, " +
      "not evidence that the resulting routes are acceptable.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      operations: z.array(z.object({
        op: z.literal("move_part"), part_id: nonEmptyId,
        x: z.number().finite().optional(), y: z.number().finite().optional(),
        rotation: z.number().finite().optional(), flipped: z.boolean().optional(),
        layer: z.enum(["front", "back"]).optional(),
      }).strict()).min(1),
      nets: z.array(nonEmptyId).optional(),
      net_order: z.array(nonEmptyId).optional(),
      max_iterations: z.number().int().min(1).max(8).optional(),
    }),
  },
  tool(async ({ project_id, operations, nets, net_order, max_iterations }) =>
    ok(await post(
      `/api/v1/projects/${encodeURIComponent(project_id)}/board/placement-autoroute-preview`,
      { operations, nets, net_order, max_iterations },
    )),
  ),
);

server.registerTool(
  "get_design_stage",
  {
    description:
      "Where the design stands in the six-stage board workflow (skill://air-eda-board-workflow/SKILL.md): " +
      "schematic, rules, placement, fanout, routing, release. Every ERC/DRC/DFM issue is sorted into the one stage " +
      "whose gate it belongs to (BOARD_NET_UNROUTED is a routing issue, not a placement failure). Each stage is " +
      "pass | fail | unverified | not_applicable with reason, error/warning code counts, up to 20 issues, evidence " +
      "and next_action. current_stage is the earliest failing stage: resume there, never fix an earlier stage's " +
      "problem in a later one. attention lists stages whose warnings or open decisions still need the user. " +
      "Evidence includes the preset and layer counts, nets named like differential pairs without a constraint, " +
      "and per-BGA fanout (pitch, connected balls, escaped balls, via-in-pad, unescaped pins). Pass stage to get " +
      "every issue of that one stage. Read guidance.skills with read_skill. Reconnect MCP if guidance.reconnect_required. Read-only; call before starting work and at every gate.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      stage: z
        .enum(["schematic", "rules", "placement", "fanout", "routing", "release"])
        .optional()
        .describe("Return every issue of this stage (others give counts only)"),
    }),
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
  },
  tool(async ({ project_id, stage }) => {
    const report = await get<{current_stage?: string | null; attention?: string[]}>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/design-stage${stage ? `?stage=${stage}` : ""}`,
    );
    const focus = stage ?? report.current_stage ?? report.attention?.[0] ?? "release";
    return ok({ ...report, guidance: { ...bundle.status(), skills: stageSkills(focus) } });
  }),
);

server.registerTool(
  "plan_bga_fanout",
  {
    description:
      "Stage 4 helper: plan the escape of every connected, not yet escaped ball of one BGA as one board candidate. " +
      "Nothing is written. style=auto (default) makes a dogbone per ball — a short track from the ball to a through " +
      "via on the diagonal between balls, pointing away from the package centre — when the design rules' default " +
      "or minimum via fits there; if none fits it returns no plan and recommendation=via_in_pad. style=via_in_pad " +
      "(a via in each ball, an extra-cost filled-and-capped process) is used only when you ask for it, after the " +
      "user has agreed. Each escape is checked against nearby foreign pads, tracks and vias with the project's " +
      "clearances (and the 0.16 mm assembly via-to-pad rule when JLCDFM assembly checks are on); one that does not " +
      "fit is listed in skipped[] with the reason. The rest goes through the same clone-only board preview as " +
      "preview_board_changeset; escapes that preview blames are dropped and the rest re-previewed (at most three " +
      "previews, within about five minutes; a large board's preview alone can take tens of seconds). Returns pitch, via " +
      "size, dogbone_fit, planned_pins, skipped, preview (safe_to_apply, regression issues, issue-count deltas), " +
      "candidate_id and next_action. Apply with apply_board_candidate only when preview.safe_to_apply is true; " +
      "if blamed_pins is returned, plan again with exclude_pins=blamed_pins. Then check get_design_stage stage=fanout.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      refdes: nonEmptyId.describe("The BGA's reference designator, e.g. U1"),
      style: z.enum(["auto", "dogbone", "via_in_pad"]).optional(),
      pins: z.array(z.string().min(1)).optional().describe("Plan only these balls (pin names)"),
      exclude_pins: z.array(z.string().min(1)).optional().describe("Leave these balls out"),
      via_diameter_mm: z.number().positive().max(2).optional().describe("Override the via land; give with via_drill_mm"),
      via_drill_mm: z.number().positive().max(1.5).optional(),
      track_width_mm: z.number().positive().max(1).optional().describe("Dogbone track width (default: the rules' default width)"),
    }).refine((v) => (v.via_diameter_mm === undefined) === (v.via_drill_mm === undefined), {
      message: "give via_diameter_mm and via_drill_mm together",
    }).refine((v) => v.via_diameter_mm === undefined || v.via_drill_mm! < v.via_diameter_mm, {
      message: "via_drill_mm must be smaller than via_diameter_mm",
    }),
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
  },
  tool(async ({ project_id, ...request }) =>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/bga-fanout-plan`, request)),
  ),
);

server.registerTool(
  "get_manufacturing_status",
  {
    description:
      "Manufacturing readiness per stage, never one flag: design_checks, critical_part_evidence, " +
      "fabrication_files (the Gerber gate), bom_mapping, inventory_and_price, assembly_orientation, " +
      "electrical_thermal, pcba_assembly. Each is pass | fail | unverified | not_applicable with a reason, evidence and " +
      "next_action. ready_to_order is true only when every stage is pass or not_applicable. A passing Gerber " +
      "gate does not make stock, assembly rotation or thermal behaviour verified — report those stages as they are.",
    inputSchema: z.object({ project_id: nonEmptyId }),
  },
  tool(async ({ project_id }) =>
    ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/manufacturing-status`)),
  ),
);

server.registerTool(
  "run_pcba_check",
  {
    description:
      "Run PCBA (SMT assembly) manufacturability checks separately from the bare-board Gerber gate: " +
      "polarized part orientation verification, BOM/CPL/placement alignment, SMD pad-to-board-edge clearance, " +
      "solder mask bridge/dam width, mounting-hole screw-head keepout, thermal tombstone imbalance, " +
      "height-aware tall-part shadow clearance, single-sided vs double-sided SMT service recommendation, " +
      "Extended part count, per-face fiducial count/span/keepout, and IPC-7525 stencil area-ratio / bridge / thermal-pad paste checks.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      profile: z.enum(["jlcpcb_economic", "jlcpcb_standard", "general_smt"]).optional()
        .describe("Assembly rule profile (default: jlcpcb_economic)"),
    }),
  },
  tool(async ({ project_id, profile }) => {
    const qs = profile ? `?profile=${encodeURIComponent(profile)}` : "";
    return ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/pcba-check${qs}`));
  }),
);

server.registerTool(
  "run_validation",
  {
    description:
      "Run ERC + DRC on a project and return a summarized report (errors/warnings/info + issues).",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => {
    const validation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/validation`,
    );
    return ok(summarizeValidation(validation.report));
  }),
);

server.registerTool(
  "get_board_connectivity",
  {
    description:
      "Read PCB routing progress per net: required_segments, connected_segments, completion, and open_connections. " +
      "Use this when run_validation's manufacturing-DRC issue cap hides progress. Same-net manual T-junctions " +
      "and crossings on one copper layer are evaluated geometrically by the backend; a layer change connects only through a same-net via.",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) =>
    ok(await get<BoardConnectivityDto>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/board/connectivity`,
    )),
  ),
);

server.registerTool(
  "run_design_check",
  {
    description:
      "Design check for the schematic sheet: the ERC/DRC netlist rules plus the rules that need the " +
      "drawing itself — wires of different nets overlapping in a straight line (crossings are fine), " +
      "the same connection wired twice, wires cutting across a symbol, wire ends landing on nothing, " +
      "symbols overlapping or not placed, page complexity and drawing outside paper. Issues carry a location (component/net/pin and sheet " +
      "coordinates) so they can be pointed at. Pass module_id to check each child page; omitted checks the top sheet. Also run run_validation for whole-project ERC.",
    inputSchema: z.object({ project_id: z.string(), module_id: z.string().min(1).optional() }),
  },
  tool(async ({ project_id, module_id }) => {
    const check = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
      module_id
        ? `/api/v1/projects/${encodeURIComponent(project_id)}/modules/${encodeURIComponent(module_id)}/design-check`
        : `/api/v1/projects/${encodeURIComponent(project_id)}/schematic/design-check`,
    );
    return ok(summarizeValidation(check.report));
  }),
);

server.registerTool(
  "run_board_design_check",
  {
    description:
      "Design check for the PCB only: copper clearance/shorts, board-edge clearance, " +
      "placement overlap, track widths, unrouted connections, and manufacturing constraints. " +
      "Use after placement or routing; unlike run_validation, this includes manufacturing DRC.",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => {
    const check = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/board/design-check`,
    );
    return ok(summarizeValidation(check.report));
  }),
);

server.registerTool(
  "run_board_integrity_check",
  {
    description:
      "Analyze explicit differential-pair routing, physical pad connectivity, and configured DC power paths. " +
      "USB signal checks use the board's saved diff-pair constraints and emit SIGPAIR_INCOMPLETE_CONNECTIVITY once per constraint " +
      "when either member is incomplete. Reference checks detect uncovered projections and foreign-copper cutouts, not global plane continuity or verified impedance; power_configs are optional review inputs, not persisted rules.",
    inputSchema: z.object({
      project_id: z.string(),
      power_configs: z.array(z.object({
        net_name: z.string(), current_a: z.number(), max_drop_v: z.number(),
        copper_thickness_um: z.number(), min_width: z.number(),
        source: z.object({ x: z.number(), y: z.number() }),
        sink: z.object({ x: z.number(), y: z.number() }),
      })).default([]),
    }),
  },
  tool(async ({ project_id, power_configs }) =>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/integrity-check`, { power_configs })),
  ),
);

server.registerTool(
  "save_project",
  {
    description:
      "Persist the project to disk (backend/data/projects/<id>.json).",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => {
    return ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/save`));
  }),
);

server.registerTool(
  "load_project",
  {
    description:
      "Load a saved project into memory and return compact object counts. Set include_project=true only when the complete geometry is needed; loading does not validate the board.",
    inputSchema: z.object({ project_id: z.string(), include_project: z.boolean().default(false) }),
  },
  tool(async ({ project_id, include_project }) => {
    const project = await post<ProjectDto>(`/api/v1/projects/${encodeURIComponent(project_id)}/load`);
    return ok(include_project ? project : {
      id: project.id,
      name: project.name,
      loaded: true,
      board: {
        parts: project.board.parts?.length ?? 0,
        traces: project.board.traces?.length ?? 0,
        vias: project.board.vias?.length ?? 0,
      },
    });
  }),
);

// ════════════════════════════════════════════════════════════════════
//  Hierarchical schematic tools
// ════════════════════════════════════════════════════════════════════

const navigationPath = (id:string) => `/api/v1/projects/${encodeURIComponent(id)}/schematic/navigation`;
const sheetProject = z.object({ project_id: nonEmptyId });
server.registerTool("get_sheet_navigation", {
  description: "Read the System root, ordered virtual folders, unfiled sheets, revision and per-sheet hierarchy ERC counts with up to 10 issues each. Use render_schematic for a visual preview.",
  inputSchema: sheetProject,
}, tool(async ({project_id}) => ok(await get(navigationPath(project_id)))));
server.registerTool("suggest_sheet_folders", {
  description: "Preview functional folders inferred from sheet names and IDs without saving. Review against the circuit and preserve intentional manual groups before applying.",
  inputSchema: sheetProject,
}, tool(async ({project_id}) => {
  const {revision, top_module_id, navigation, suggestion} = await get<Record<string,unknown>>(navigationPath(project_id));
  return ok({revision, top_module_id, navigation, suggestion});
}));
server.registerTool("set_sheet_navigation", {
  description: "Save only visual sheet grouping and order. Include every non-root module ID exactly once across folders and unfiled. Use the latest revision and review again on conflict. Does not reparent electrical modules.",
  inputSchema: z.object({
    project_id: nonEmptyId,
    expected_revision: z.string().regex(/^\d+$/),
    navigation: z.object({
      folders: z.array(z.object({ name:z.string().trim().min(1).max(80), module_ids:z.array(nonEmptyId) }).strict()),
      unfiled: z.array(nonEmptyId),
    }).strict(),
  }),
}, tool(async ({project_id,...body}) => ok(await put(navigationPath(project_id),body))));

const smartTarget = { project_id: nonEmptyId, module_id: nonEmptyId.optional() };
type SmartTarget = { project_id: string; module_id?: string; expected_preview?: string };
type SmartSheet = {
  id:string; name:string; skipped?:string; interfaces:{id:string;name:string;groups:Record<string,unknown[]>}[];
  before:{tiles:unknown[]}; after?:{tiles:unknown[]};
};
async function smartSheet({project_id,module_id,expected_preview}:SmartTarget) {
  return post<{ sheets:SmartSheet[]; top:string; safe:boolean; preview_id:string }>(
    `/api/v1/projects/${encodeURIComponent(project_id)}/schematic/smart-layout`,
    {module_id,apply:!!expected_preview,expected_preview},
  );
}
async function layoutReport(args:SmartTarget, geometry=false) {
  const {sheets,...result}=await smartSheet(args);
  return ok({...result,sheets:sheets.map(({interfaces,before,after,...sheet})=>({
    ...sheet, before:{...before,tiles:geometry?before.tiles:undefined},
    after:after && {...after,tiles:geometry?after.tiles:undefined},
    interfaces:interfaces.length,
  }))});
}
server.registerTool("check_schematic_quality", {
  description:"Compare current vs proposed page size, occupied symbol area, box overlaps, page overflow and connectivity. Also run schematic design checks for detailed text and wire issues.",
  inputSchema:z.object(smartTarget),
},tool(async (args:SmartTarget)=>layoutReport(args)));
server.registerTool("preview_schematic_layout", {
  description:"Preview smart packing without saving. Returns a preview_id bound to this scope and revision. Supply module_id for coordinates of one sheet.",
  inputSchema:z.object(smartTarget),
},tool(async (args:SmartTarget)=>layoutReport(args,!!args.module_id)));
server.registerTool("group_interface_ports", {
  description:"Read expandable interface groups with individual port IDs, actual nets and peer IDs. These are visual groups only. Omit module_id for the root.",
  inputSchema:z.object({...smartTarget,instance_id:nonEmptyId.optional()}),
},tool(async ({instance_id,...args}:SmartTarget & {instance_id?:string})=>{
  const r=await smartSheet(args);
  const s=r.sheets.find(t=>t.id===(args.module_id??r.top));
  if(!s)throw Error("Missing sheet");
  return ok(s.interfaces.filter(i=>!instance_id||i.id===instance_id).map(i=>instance_id?i:{
    id:i.id,name:i.name,groups:Object.fromEntries(Object.entries(i.groups).map(([k,v])=>[k,v.length])),
  }));
}));
server.registerTool("compact_module", {
  description:"Apply one reviewed module layout. Preview with the identical module_id first. Changes the placement of children on that sheet.",
  inputSchema:z.object({...smartTarget,module_id:nonEmptyId,expected_preview:nonEmptyId}),
},tool(async (args:SmartTarget)=>layoutReport(args)));
server.registerTool("arrange_schematic_smart", {
  description:"Apply a reviewed preview_schematic_layout using its preview_id as expected_preview. Keep the same module_id or omit for the whole hierarchy. Skips fixed wiring and annotations.",
  inputSchema:z.object({...smartTarget,expected_preview:nonEmptyId}),
},tool(async (args:SmartTarget)=>layoutReport(args)));

server.registerTool(
  "get_hierarchy",
  {
    description:
      "Read the module definition tree and every parent-to-instance relationship. Call this before any hierarchy edit; module and port names alone do not connect modules.",
    inputSchema: z.object({ project_id: nonEmptyId }),
  },
  tool(async ({ project_id }) =>
    ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/hierarchy`)),
  ),
);

server.registerTool(
  "get_expanded_components",
  {
    description:
      "Read every concrete component occurrence expanded from the hierarchy. Use component_path to place or resolve a nested component on the PCB; legacy component_id is only unambiguous at top level.",
    inputSchema: z.object({ project_id: nonEmptyId }),
  },
  tool(async ({ project_id }) =>
    ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/expanded-components`)),
  ),
);

server.registerTool("get_schematic_sheet", {
  description: "Read the resolved schematic drawing and module definition. Includes exact world pin_anchors, hierarchy terminal/instance port coordinates, symbol primitives, authored wires, junctions, labels and placements. Optional module_id defaults to the top page. Use before planning wires; never infer pin coordinates from a refdes or screenshot. Legacy drawings may be migrated by the API on first read.",
  inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId.optional() }),
}, tool(async ({project_id,module_id}) => ok(await readSchematicSheet(project_id,module_id))));

server.registerTool("render_schematic", {
  description: "Return an inline PNG review image from the API's resolved schematic geometry (no browser required), plus bounds and unresolved/unplaced symbol warnings. Optional module_id defaults to top. Use viewport in schematic canvas units for close-up inspection; max_dimension bounds the largest image side. A review rendering, not a UI screenshot or electrical validation. Use get_schematic_sheet for exact coordinates and run_design_check for errors. Legacy drawings may be migrated on first read.",
  inputSchema: z.object({
    project_id: nonEmptyId, module_id: nonEmptyId.optional(),
    max_dimension: z.number().int().min(256).max(4096).optional(),
    viewport: z.object({x:z.number().finite(),y:z.number().finite(),width:z.number().positive().finite(),height:z.number().positive().finite()}).optional(),
    include_svg: z.boolean().optional().describe("Include SVG source in text metadata; normally keep false to save context."),
  }),
}, tool(async ({project_id,module_id,max_dimension,viewport,include_svg}) => {
  const drawing = await readSchematicSheet(project_id,module_id);
  const {svg,...metadata} = schematicSvg(drawing.sheet,drawing.module,{max_dimension,viewport});
  return {content:[
    {type:"text",text:JSON.stringify({project_id,module_id:drawing.module_id,...metadata,...(include_svg?{svg}:{})})},
    {type:"image",mimeType:"image/png",data:schematicPng(svg).toString("base64")},
  ]};
}));

server.registerTool(
  "get_module",
  {
    description:
      "Read one complete module definition: typed ports, components, child instances, explicit endpoints, and module layout. Call get_hierarchy first to select a valid module id.",
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId }),
  },
  tool(async ({ project_id, module_id }) =>
    ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/modules/${encodeURIComponent(module_id)}`)),
  ),
);

server.registerTool(
  "validate_module",
  {
    description:
      "Run hierarchy ERC for one module and return a concise error/warning summary. Call get_hierarchy and get_module first to understand typed ports and explicit connections.",
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId }),
  },
  tool(async ({ project_id, module_id }) => {
    const validation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/modules/${encodeURIComponent(module_id)}/validation`,
    );
    return ok(summarizeValidation(validation.report));
  }),
);

server.registerTool(
  "arrange_module_schematic",
  {
    description:
      "Arrange one module page. Supply named blocks to keep related parts together; omitted blocks use legacy role zones. " +
      "Read get_module first; existing placements are preserved unless replace=true. Returns placed/kept counts, blocks/zones, and the page design-check summary.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      module_id: nonEmptyId,
      blocks: functionalBlocksSchema,
      origin_x: z.number().optional(),
      origin_y: z.number().optional(),
      gap: z.number().optional(),
      zone_gap: z.number().optional(),
      max_height: z.number().optional(),
      replace: z.boolean().optional(),
    }),
  },
  tool(async ({ project_id, module_id, ...options }) => {
    const result = await post<{ placed: number; kept: number; zones: unknown[]; blocks: unknown[] }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/modules/${encodeURIComponent(module_id)}/arrange`,
      options,
    );
    const validation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/modules/${encodeURIComponent(module_id)}/design-check`,
    );
    return ok({ placed: result.placed, kept: result.kept, zones: result.zones, blocks: result.blocks, validation: summarizeValidation(validation.report) });
  }),
);

server.registerTool(
  "create_module",
  {
    description:
      "Create an empty reusable module definition through a ChangeSet. Use get_hierarchy first; add typed ports and explicit parent connections afterward because names alone do not connect modules." + hierarchyEditGuidance,
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, name: nonEmptyId, description: z.string().optional().nullable(), rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, name, description, rationale }) =>
    applyHierarchyAndValidate(project_id, "create-module", [{
      op: "create_module",
      module: { id: module_id, name, interface_version: 1, description, ports: [], components: [], instances: [], nets: [], layout: { components: {}, instances: {}, routes: {} } },
    }], rationale ?? `MCP H6: create module ${module_id}`, module_id),
  ),
);

server.registerTool(
  "update_module",
  {
    description:
      "Rename or update a module description through a ChangeSet. Read get_hierarchy and get_module first; this does not create any connection from matching names." + hierarchyEditGuidance,
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, name: nonEmptyId.optional(), description: z.string().optional().nullable(), rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, name, description, rationale }) =>
    applyHierarchyAndValidate(project_id, "update-module", [{ op: "update_module", module_id, name, description }], rationale ?? `MCP H6: update module ${module_id}`, module_id),
  ),
);

server.registerTool(
  "remove_module",
  {
    description:
      "Remove an unreferenced non-top module through a ChangeSet. Read get_hierarchy first; remove every instance and explicit endpoint before deleting the definition." + hierarchyEditGuidance,
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, rationale }) =>
    applyHierarchyAndValidate(project_id, "remove-module", [{ op: "remove_module", module_id }], rationale ?? `MCP H6: remove module ${module_id}`),
  ),
);

server.registerTool(
  "add_module_port",
  {
    description:
      "Add a typed module port through a ChangeSet. Read get_module first; direction, signal type, and width are validated, and port names do not connect modules by themselves." + hierarchyEditGuidance,
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, port: modulePortSchema, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, port, rationale }) =>
    applyHierarchyAndValidate(project_id, "add-module-port", [{ op: "add_module_port", module_id, port: port as ModulePort }], rationale ?? `MCP H6: add port ${port.id} to ${module_id}`, module_id),
  ),
);

server.registerTool(
  "update_module_port",
  {
    description:
      "Replace one unconnected typed module port through a ChangeSet. Read get_module first; connected ports must be rewired explicitly before changing them." + hierarchyEditGuidance,
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, port_id: nonEmptyId, port: modulePortSchema, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, port_id, port, rationale }) =>
    applyHierarchyAndValidate(project_id, "update-module-port", [{ op: "update_module_port", module_id, port_id, port: port as ModulePort }], rationale ?? `MCP H6: update port ${port_id} in ${module_id}`, module_id),
  ),
);

server.registerTool(
  "remove_module_port",
  {
    description:
      "Remove one unconnected module port through a ChangeSet. Read get_module first; explicit module and instance endpoint connections must be removed before the port can be deleted." + hierarchyEditGuidance,
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, port_id: nonEmptyId, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, port_id, rationale }) =>
    applyHierarchyAndValidate(project_id, "remove-module-port", [{ op: "remove_module_port", module_id, port_id }], rationale ?? `MCP H6: remove port ${port_id} from ${module_id}`, module_id),
  ),
);

server.registerTool(
  "instantiate_module",
  {
    description:
      "Place a module definition as a child instance in a parent module through a ChangeSet. expected_interface_version defaults to the child module's current version; use connect_module_endpoint for explicit cross-module wiring." + hierarchyEditGuidance,
    inputSchema: z.object({
      project_id: nonEmptyId,
      parent_module_id: nonEmptyId,
      instance_id: nonEmptyId,
      refdes: nonEmptyId,
      module_id: nonEmptyId,
      expected_interface_version: z.number().int().positive().optional().describe("Interface version accepted by this instance; omitted uses the child module's current version"),
      parameters: z.record(z.string(), z.string()).default({}),
      rationale: z.string().trim().min(1).optional(),
    }),
  },
  tool(async ({ project_id, parent_module_id, instance_id, refdes, module_id, expected_interface_version, parameters, rationale }) => {
    const child = await get<{ interface_version: number }>(`/api/v1/projects/${encodeURIComponent(project_id)}/modules/${encodeURIComponent(module_id)}`);
    return applyHierarchyAndValidate(project_id, "instantiate-module", [{
      op: "instantiate_module",
      parent_module_id,
      instance: { id: instance_id, refdes, module_id, expected_interface_version: expected_interface_version ?? child.interface_version, parameters: parameters ?? {} },
    }], rationale ?? `MCP H7: instantiate ${module_id} as ${instance_id}`, parent_module_id);
  }),
);

server.registerTool(
  "remove_module_instance",
  {
    description:
      "Remove an unconnected child module instance through a ChangeSet. Read get_module first and remove its explicit instance_port endpoints before deletion." + hierarchyEditGuidance,
    inputSchema: z.object({ project_id: nonEmptyId, parent_module_id: nonEmptyId, instance_id: nonEmptyId, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, parent_module_id, instance_id, rationale }) =>
    applyHierarchyAndValidate(project_id, "remove-module-instance", [{ op: "remove_module_instance", parent_module_id, instance_id }], rationale ?? `MCP H6: remove instance ${instance_id}`, parent_module_id),
  ),
);

server.registerTool(
  "connect_module_endpoint",
  {
    description:
      "Attach one explicit endpoint to a module-scoped net through a ChangeSet. instance_port/module_port selections are whole, bit(index), or ascending inclusive range(start,end); omitted is whole. Selections must fit the typed port width." + hierarchyEditGuidance,
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, net_name: nonEmptyId, endpoint: endpointSchema, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, net_name, endpoint, rationale }) =>
    applyHierarchyAndValidate(project_id, "connect-module-endpoint", [{ op: "connect_module_endpoint", module_id, net_name, endpoint: endpoint as NetEndpoint }], rationale ?? `MCP H6: connect ${endpoint.kind} to ${net_name} in ${module_id}`, module_id),
  ),
);

server.registerTool(
  "disconnect_module_endpoint",
  {
    description:
      "Detach one explicit endpoint from a module-scoped net through a ChangeSet. The endpoint must currently be on that net; a net left with no endpoints is dropped. This is how a connected port is detached so it can be rewired, edited, or removed — call get_module first to read the exact endpoint (kind, ids, selection)." + hierarchyEditGuidance,
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, net_name: nonEmptyId, endpoint: endpointSchema, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, net_name, endpoint, rationale }) =>
    applyHierarchyAndValidate(project_id, "disconnect-module-endpoint", [{ op: "disconnect_module_endpoint", module_id, net_name, endpoint: endpoint as NetEndpoint }], rationale ?? `MCP H6: disconnect ${endpoint.kind} from ${net_name} in ${module_id}`, module_id),
  ),
);

server.registerTool(
  "accept_module_instance_interface_version",
  {
    description:
      "Accept a child module's reviewed interface version for one instance. Use after ERC reports HIER_INTERFACE_VERSION_MISMATCH; this does not alter ports or connections.",
    inputSchema: z.object({ project_id: nonEmptyId, parent_module_id: nonEmptyId, instance_id: nonEmptyId, expected_interface_version: z.number().int().positive(), rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, parent_module_id, instance_id, expected_interface_version, rationale }) =>
    applyHierarchyAndValidate(project_id, "accept-module-interface-version", [{ op: "accept_module_instance_interface_version", parent_module_id, instance_id, expected_interface_version }], rationale ?? `MCP H7: accept interface version for ${instance_id}`, parent_module_id),
  ),
);

server.registerTool(
  "patch_module_layout",
  {
    description:
      "Patch selected component placements, instance placements, or label positions atomically; unlisted entries remain. Attached pin labels and wire ends follow moved components unless explicitly repositioned. Geometry determines connectivity: re-read nets and run_design_check after a move. Use arrange_schematic for whole-sheet layout. label_nets, label_mirrors and page replace their whole field. Legacy routes are rejected; use connect_nets for wiring." + hierarchyEditGuidance,
    inputSchema: z.object({
      project_id: nonEmptyId,
      module_id: nonEmptyId,
      components: z.record(z.string(), symbolPlacementSchema).optional(),
      instances: z.record(z.string(), instancePlacementSchema).optional(),
      routes: z.record(z.string(), wireRouteSchema).optional(),
      labels: z.record(z.string(), pointSchema).optional(),
      label_nets: z.array(z.string()).optional().describe("Nets drawn as named stubs instead of wires"),
      label_mirrors: z.array(z.string()).optional().describe(
        "Every netlabel:* key (see get_module layout.labels) drawn left-reading: text to the LEFT of its anchor. " +
        "connect_net/connect_nets already set this from the pin direction (a pin pointing left gets a left-reading label); " +
        "pass the whole set only to override that, e.g. after rotating a part. Presentation only — the anchor and connectivity do not move.",
      ),
      page: pageSchema.optional().nullable(),
      rationale: z.string().trim().min(1).optional(),
    }),
  },
  tool(async ({ project_id, module_id, components, instances, routes, labels, label_nets, label_mirrors, page }) => {
    if (routes !== undefined) throw new Error("Legacy routes are migration-only; use connect_nets for schematic wiring.");
    const path = `/api/v1/projects/${encodeURIComponent(project_id)}`;
    await post(`${path}/modules/${encodeURIComponent(module_id)}/layout`, {
      merge: true, components, instances, labels, label_nets, label_mirrors, page,
    });
    const projectValidation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(`${path}/validation`);
    const moduleValidation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(`${path}/modules/${encodeURIComponent(module_id)}/validation`);
    return ok({ validation: {
      project: summarizeValidation(projectValidation.report),
      module: summarizeValidation(moduleValidation.report),
    } });
  }),
);

server.registerTool(
  "add_module_component",
  {
    description:
      "Add one component to a module definition through a ChangeSet, then return the updated module, hierarchy, and validation.",
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, component: moduleComponentSchema, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, component, rationale }) =>
    applyHierarchyAndValidate(project_id, "add-module-component", [{ op: "add_module_component", module_id, component: component as Component }], rationale ?? `MCP H6: add ${component.refdes} to ${module_id}`, module_id),
  ),
);

server.registerTool(
  "remove_module_component",
  {
    description:
      "Remove one component from a module definition through a ChangeSet; its module-scoped net endpoints are pruned.",
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, component_id: nonEmptyId, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, component_id, rationale }) =>
    applyHierarchyAndValidate(project_id, "remove-module-component", [{ op: "remove_module_component", module_id, component_id }], rationale ?? `MCP H6: remove ${component_id} from ${module_id}`, module_id),
  ),
);

server.registerTool(
  "connect_module_component_pin",
  {
    description:
      "Attach one component pin to a module-scoped net through a ChangeSet. This is additive and preserves other net memberships.",
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, net_name: nonEmptyId, component_id: nonEmptyId, pin: nonEmptyId, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, net_name, component_id, pin, rationale }) =>
    applyHierarchyAndValidate(project_id, "connect-module-component-pin", [{ op: "connect_module_component_pin", module_id, net_name, component_id, pin }], rationale ?? `MCP H6: connect ${component_id}:${pin} to ${net_name}`, module_id),
  ),
);

server.registerTool(
  "set_module_component_pin_net",
  {
    description:
      "Set or clear a component pin's module-scoped net label through a ChangeSet. An empty net_name clears the label.",
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, net_name: z.string(), component_id: nonEmptyId, pin: nonEmptyId, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, net_name, component_id, pin, rationale }) =>
    applyHierarchyAndValidate(project_id, "set-module-component-pin-net", [{ op: "set_module_component_pin_net", module_id, net_name, component_id, pin }], rationale ?? `MCP H6: set ${component_id}:${pin} to ${net_name || "no net"}`, module_id),
  ),
);

server.registerTool(
  "replace_module_component_part",
  {
    description:
      "Replace selected part metadata for a component in one module definition through a ChangeSet.",
    inputSchema: z.object({ project_id: nonEmptyId, module_id: nonEmptyId, target_component_id: nonEmptyId, replacement: moduleComponentReplacementSchema, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, module_id, target_component_id, replacement, rationale }) =>
    applyHierarchyAndValidate(project_id, "replace-module-component-part", [{ op: "replace_module_component_part", module_id, target_component_id, replacement }], rationale ?? `MCP H6: replace part metadata on ${target_component_id}`, module_id),
  ),
);

const symbolUnitIdentitySchema = z.object({project_id:nonEmptyId,module_id:nonEmptyId,component_id:nonEmptyId});
const symbolUnitDefinitionsSchema = z.array(z.object({id:z.string().regex(/^[A-Za-z0-9_-]{1,80}$/),name:z.string().trim().min(1).max(80),pins:z.array(nonEmptyId).min(1)})).max(64);
server.registerTool("get_symbol_units", {
  description:"Inspect a component's exact library pin records, saved library units, active placements and suggested partitions. Call get_module and get_library_part first. Units share one physical component in BOM/PCB.",
  inputSchema:symbolUnitIdentitySchema,annotations:{readOnlyHint:true,destructiveHint:false},
},tool(async({project_id,module_id,component_id})=>ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/schematic/symbol-units?${new URLSearchParams({module_id,component_id})}`))));
server.registerTool("preview_symbol_units", {
  description:"Read-only preview of reusable library unit authoring and placement. Each physical pin must occur exactly once. Saves concrete unit names/pins/geometry in a new library variant and pins it to the project on apply. Existing affected wires become same-name labels at all endpoints. Empty units merges the drawing. Require safe_to_apply, connectivity_preserved and board_unchanged; retain base_revision and plan_hash.",
  inputSchema:symbolUnitIdentitySchema.extend({units:symbolUnitDefinitionsSchema}),annotations:{readOnlyHint:true,destructiveHint:false},
},tool(async({project_id,...request})=>ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/schematic/symbol-units/preview`,request))));
server.registerTool("apply_symbol_units", {
  description:"Apply the exact previewed library unit definition and placements as one undo step. Require the identical units and exact expected_revision/expected_plan_hash returned by preview_symbol_units. Shared library variant and pinned project definition preserve reproducibility. Run run_validation and run_design_check afterward.",
  inputSchema:symbolUnitIdentitySchema.extend({units:symbolUnitDefinitionsSchema,expected_revision:nonEmptyId,expected_plan_hash:nonEmptyId}),
},tool(async({project_id,...request})=>ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/schematic/symbol-units`,request))));

server.registerTool(
  "preview_module_extraction",
  {
    description:
      "Preview extracting selected parent-module components into a child page. Preserves internal wire geometry, splits boundary wires with visible continuations, and remaps PCB component paths. Read-only: call get_module first, inspect typed boundary ports, require connectivity_preserved and board_geometry_preserved, and retain source_fingerprint. Do not delete wires/labels to bypass a rejected preview." + hierarchyEditGuidance,
    inputSchema: z.object({ project_id: nonEmptyId, request: extractionRequestSchema }),
  },
  tool(async ({ project_id, request }) =>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/modules/extraction-preview`, request as ModuleExtractionRequest)),
  ),
);

server.registerTool(
  "extract_module",
  {
    description:
      "Confirm module extraction through the existing ChangeSet endpoint after preview_module_extraction. Call get_module and preview first; submit the identical request with expected_fingerprint set to the preview source_fingerprint. A stale/missing fingerprint is rejected. Boundary nets become typed ports and explicit instance_port connections; board copper and placement are preserved." + hierarchyEditGuidance,
    inputSchema: z.object({ project_id: nonEmptyId, request: extractionRequestSchema, rationale: z.string().trim().min(1).optional() }),
  },
  tool(async ({ project_id, request, rationale }) =>
    applyHierarchyAndValidate(project_id, "extract-module", [{ op: "extract_module", request: request as ModuleExtractionRequest }], rationale ?? `MCP H6: extract ${request.module_id} from ${request.parent_module_id}`, request.module_id),
  ),
);

// ════════════════════════════════════════════════════════════════════
//  Component library tools
//
//  The library is a set of self-contained components (symbol + footprint +
//  3D model in one record), served by /api/v1/components. A component's `id`
//  is what goes into `symbol_ref` on add_component, so search → id → place is
//  the whole flow; there is no separate symbol index or supplier import step.
// ════════════════════════════════════════════════════════════════════

type ComponentIndexEntry = {
  id: string;
  name: string;
  category: string;
  tags: string[];
  manufacturer: string | null;
  mpn: string | null;
  pin_count: number;
  designator_prefix: string;
  footprint: string;
};

server.registerTool(
  "search_library",
  {
    description:
      "Search the component library. Each hit carries the `id` you pass as `symbol_ref` to " +
      "add_component, plus its footprint and pin count. Filter by category to narrow a broad query.",
    inputSchema: z.object({
      q: z.string().optional().describe("Free-text query over id, name and tags"),
      category: z
        .string()
        .optional()
        .describe("Exact category, e.g. 'resistor', 'capacitor', 'mcu', 'connector' (see list_categories)"),
      limit: z.number().int().min(1).max(200).default(30),
    }),
  },
  tool(async ({ q, category, limit }) => {
    const params = new URLSearchParams();
    if (q) params.set("q", q);
    if (category) params.set("category", category);
    params.set("limit", String(limit ?? 30));
    const res = await get<{ components: ComponentIndexEntry[]; total: number }>(
      `/api/v1/components?${params.toString()}`,
    );
    return ok({ total: res.total, returned: res.components.length, items: res.components });
  }),
);

server.registerTool(
  "search_sourcing_candidates",
  {
    description:
      "Search the small reviewed JLCPCB candidate catalog (not a live full catalog). Returns exact value/footprint compatibility, MPN, C-number, specs, dated tier and official source links. Stock and prices are explicitly unverified. No library or circuit changes.",
    inputSchema: z.object({ q: z.string().optional(), value: z.string().optional(), footprint_ref: z.string().optional(), limit: z.number().int().min(1).max(100).default(20) }),
  },
  tool(async (args) => {
    const query = new URLSearchParams();
    for (const [key, value] of Object.entries(args)) if (value !== undefined) query.set(key, String(value));
    return ok(await get(`/api/v1/sourcing/catalog?${query}`));
  }),
);

server.registerTool(
  "get_project_sourcing",
  {
    description:
      "Read grouped procurement requirements and selections without downloading project/copper. Includes canonical physical component paths, exact candidate IDs, per-board/build quantities, stale selections and front/back assembly counts. Read catalog specs separately. Manufacturing release is always a separate gate.",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/sourcing`))),
);

server.registerTool(
  "set_project_sourcing",
  {
    description:
      "Preview/apply a COMPLETE procurement plan, in groups of physical component paths; omitted components become pending. Get current sourcing first. Pass its revision as a STRING and catalog_revision. Exact value/footprint guards prevent unsafe substitutions. Preview with apply=false, then send the identical plan with apply=true. Only procurement metadata changes; undo and durable save are supported. No supplier order/upload. method: jlcpcb (assembled by the supplier), hand (purchased, fitted by hand), not_assembled (no purchased part at all — mounting hole, wire land, test pad; requires exclusion_reason, no candidate). rotation_reviews records the reviewed zero-angle offset per (candidate_id, footprint_ref); status=verified requires a reviewer; omit the field to keep the saved reviews.",
    inputSchema: z.object({ project_id: z.string(), expected_revision: z.string(), catalog_revision: z.string(), board_quantity: z.number().int().min(1).max(100000), apply: z.boolean().default(false),
      selections: z.array(z.object({ component_paths: z.array(z.string()).min(1), expected_value: z.string(), expected_footprint: z.string(), method: z.enum(["jlcpcb", "hand", "not_assembled"]), candidate_id: z.string().nullable(), exclusion_reason: z.string().min(1).optional() })),
      rotation_reviews: z.array(z.object({
        candidate_id: z.string().min(1), footprint_ref: z.string().min(1),
        rotation_offset_deg: z.number().int().min(-359).max(359),
        status: z.enum(["verified", "pending"]), reviewer: z.string().min(1).optional(), note: z.string().optional(),
      })).optional() }),
  },
  tool(async ({ project_id, ...request }) => ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/sourcing`, request))),
);

server.registerTool(
  "export_jlcpcb_bom",
  {
    description:
      "Export a JLCPCB-format per-board BOM from saved sourcing. Merges distinct schematic values sharing the same LCSC Part # into one row and flattens unique hierarchical designators by default. Hand-assembled and not_assembled parts are excluded. Incomplete/stale mappings block normal export; draft=true explicitly includes unresolved rows with blank C-numbers.",
    inputSchema: z.object({
      project_id: z.string(),
      draft: z.boolean().default(false),
      flatten_refdes: z.boolean().optional().describe("Flatten unique hierarchical refdes (default true)"),
    }),
  },
  tool(async ({ project_id, draft, flatten_refdes }) => {
    const suffix = flatten_refdes === undefined ? "" : `&flatten_refdes=${flatten_refdes}`;
    return ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/export/jlcpcb-bom?draft=${draft}${suffix}`));
  }),
);

server.registerTool(
  "resolve_jlcpcb_orientations",
  {
    description:
      "Fetch EasyEDA/JLCPCB 0-degree footprint pad geometry on demand for parts in the project's sourcing plan, cache raw payloads with SHA-256, compute deterministic Pin-1 CCW rotation offsets, and optionally persist matched offsets into rotation_reviews.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      refresh: z.boolean().default(false).describe("Re-fetch EasyEDA data instead of reading local cache"),
      apply_to_reviews: z.boolean().default(false).describe("Save matched EasyEDA offsets into project rotation_reviews"),
      lcsc_ids: z.array(z.string().min(1)).optional().describe("Restrict resolution to specific LCSC C-numbers"),
    }),
  },
  tool(async ({ project_id, refresh, apply_to_reviews, lcsc_ids }) =>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/sourcing/resolve-orientations`, {
      refresh,
      apply_to_reviews,
      lcsc_ids: lcsc_ids ?? [],
    })),
  ),
);

server.registerTool(
  "compare_parts",
  {
    description:
      "Compare a library part with a proposed replacement before swapping. class is identical, " +
      "pin_compatible_spec_differs (same footprint and pin map; e.g. a flash-size variant), pin_map_differs, " +
      "or footprint_change. Lists pin differences, quantities found only on one side (512kb vs 256kb, mhz, v, ...) " +
      "and follow_up work the swap implies (firmware linker/clock settings, pin mux, land-pattern review, new " +
      "evidence for a critical part). Record the follow-ups with the change rather than after it.",
    inputSchema: z.object({ from: nonEmptyId, to: nonEmptyId }),
  },
  tool(async ({ from, to }) =>
    ok(await get(`/api/v1/components/compare?from=${encodeURIComponent(from)}&to=${encodeURIComponent(to)}`)),
  ),
);

server.registerTool(
  "update_sourcing_catalog",
  {
    description:
      "Replace the reviewed supplier catalog at run time — no rebuild or restart. Send the complete catalog " +
      "(get it from the sourcing catalog search with a high limit, edit, and give it a NEW revision). Preview " +
      "with apply=false: returns added/removed/changed item ids, content hashes and selections_to_review — only " +
      "saved selections whose own catalog entry was removed or changed. A content change that keeps the old " +
      "revision is refused, as is any stock or price (the catalog is not live inventory). Then send the identical " +
      "catalog with apply=true; it is written to the catalog file.",
    inputSchema: z.object({ catalog: z.record(z.string(), z.any()), apply: z.boolean().default(false) }),
  },
  tool(async ({ catalog, apply }) => ok(await put(`/api/v1/sourcing/catalog`, { catalog, apply }))),
);

server.registerTool(
  "export_jlcpcb_package",
  {
    description:
      "Build one JLCPCB order package from the current project revision: Gerber/Excellon, the supplier BOM, " +
      "a CPL (Designator, Mid X, Mid Y, Layer, Rotation; mm, Y up, origin = the Gerber export bounds, bottom XY " +
      "in top view and never mirrored twice), an assembly checklist with pin-1 position and rotation-review state " +
      "per assembled part, the excluded-part list (hand / not_assembled with reasons), an assembly SVG, README.txt " +
      "(the get_manufacturing_status stages) and manifest.json (revision, checks, CRC32 per file). Blocked (422) " +
      "when the Gerber gate fails, the BOM mapping is incomplete or an assembled part is unplaced, unless " +
      "draft=true, which prefixes every file with DRAFT-. With output_dir, writes the files plus a ZIP there and " +
      "returns only the summary. checks.bom_cpl_match and checks.orientation_unverified must be reported as-is.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      draft: z.boolean().default(false),
      flatten_refdes: z.boolean().optional().describe("Flatten unique hierarchical refdes (default true)"),
      output_dir: z.string().min(1).optional().describe("Directory to write the package files and ZIP into"),
    }),
  },
  tool(async ({ project_id, draft, flatten_refdes, output_dir }) => {
    const files = output_dir ? localFiles() : undefined;
    const flattenSuffix = flatten_refdes === undefined ? "" : `&flatten_refdes=${flatten_refdes}`;
    const base = `/api/v1/projects/${encodeURIComponent(project_id)}/export/jlcpcb-package?draft=${draft}${flattenSuffix}`;
    const pkg = await get<{
      project_id: string; project_revision: string; draft: boolean; ready_to_order: boolean;
      checks: unknown; files: Record<string, string>;
    }>(base);
    const summary = {
      project_revision: pkg.project_revision, draft: pkg.draft, ready_to_order: pkg.ready_to_order,
      checks: pkg.checks, files: Object.keys(pkg.files),
    };
    if (!output_dir || !files) return ok({ ...summary, files: pkg.files });
    const root = resolve(output_dir);
    for (const [name, content] of Object.entries(pkg.files)) {
      const targetPath = resolve(root, name);
      if (targetPath !== root && !targetPath.startsWith(root + sep)) {
        throw new Error(`refusing to write outside output_dir: ${name}`);
      }
      await files.mkdir(dirname(targetPath), { recursive: true });
      await files.writeFile(targetPath, content);
    }
    const zip = await apiFetch(`${API_BASE}${base}&format=zip`);
    if (!zip.ok) throw new Error(`zip export failed: ${zip.status} ${await zip.text()}`);
    const zipName = `${pkg.draft ? "DRAFT-" : ""}${pkg.project_id}-jlcpcb-${pkg.project_revision}.zip`;
    await files.writeFile(join(root, zipName), Buffer.from(await zip.arrayBuffer()));
    return ok({ ...summary, output_dir: root, zip: zipName });
  }),
);

server.registerTool(
  "check_export_freshness",
  {
    description:
      "Tell whether an exported package still matches the design: reads project_revision from the package's " +
      "manifest.json (or takes it directly) and compares it with the current project revision. stale=true " +
      "means the design changed after export; regenerate before ordering.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      manifest_path: z.string().min(1).optional(),
      revision: z.string().min(1).optional(),
    }),
  },
  tool(async ({ project_id, manifest_path, revision }) => {
    const files = manifest_path ? localFiles() : undefined;
    const exported = revision
      ?? (manifest_path && files ? JSON.parse(await files.readFile(manifest_path, "utf8")).project_revision as string | undefined : undefined);
    if (!exported) throw new Error("pass manifest_path or revision");
    return ok(await get(
      `/api/v1/projects/${encodeURIComponent(project_id)}/export/freshness?revision=${encodeURIComponent(exported)}`,
    ));
  }),
);

server.registerTool(
  "list_categories",
  {
    description:
      "List the library's component categories with how many parts each holds. Use to pick a " +
      "`category` filter for search_library.",
    inputSchema: z.object({}),
  },
  tool(async () => ok(await get(`/api/v1/components/categories`))),
);

server.registerTool(
  "add_library_part",
  {
    description:
      "Publish a shared part for all AIR-eda users. Requires mcp:library:write over HTTP; reauthorize if missing. The server records the author. Existing IDs are never overwritten by this tool. Use when the part does not " +
      "exist yet — search_library first. The `id` you give becomes the part's symbol_ref for " +
      "add_component. Pins are required (a part with nothing to wire cannot go on a schematic), " +
      "and footprint_ref, if given, must be one search_footprints returns.\n" +
      "To add a power port (a rail glyph that connects by name, like GND or +3V3): set " +
      "designator_prefix to '#PWR', symbol_name to the rail, and give it one power_in pin. " +
      "The glyph — supply arrow or ground triangle — is drawn from the rail name, so there " +
      "are no coordinates to get right, and a power port takes no footprint.",
    inputSchema: z.object({
      id: z
        .string()
        .describe("Lower-case slug, e.g. 'acme_sensor_x1'. Becomes the symbol_ref."),
      name: z.string().describe("Human-readable name, e.g. 'ACME SensorX1'"),
      symbol_name: z
        .string()
        .optional()
        .describe(
          "The name the symbol carries in its library. For a power port this is the rail it " +
            "drives ('VM', '+3V3', 'PGND') and it is required — the id is a slug, and '+3V3' " +
            "slugs to '3v3'.",
        ),
      category: z
        .string()
        .optional()
        .describe("resistor / capacitor / ic / connector / ... (see list_categories)"),
      description: z.string().optional(),
      manufacturer: z.string().optional(),
      mpn: z.string().optional(),
      tags: z.array(z.string()).optional(),
      footprint_ref: z
        .string()
        .optional()
        .describe("'Library:Name' from search_footprints. Omit to decide later."),
      designator_prefix: z.string().describe("Reference prefix: R, C, U, J, ..."),
      pins: z
        .array(
          z.object({
            number: z.string().describe("Pad number this pin maps to, e.g. '1'"),
            name: z.string().describe("Pin name, e.g. 'VDD'"),
            type: z.string().default("passive").describe("passive / input / output / power_in / ..."),
            x: z.number().describe("Pin position in symbol mm, KiCad convention (Y up)"),
            y: z.number(),
            angle: z.number().describe("0 points right, 90 up, 180 left, 270 down"),
            length: z.number().default(2.54),
          }),
        )
        .min(1),
    }),
  },
  tool(async ({ id, name, symbol_name, category, description, manufacturer, mpn, tags, footprint_ref, designator_prefix, pins }) => {
    return ok(
      await post(`/api/v1/components`, {
        id,
        name,
        category,
        description,
        manufacturer,
        mpn,
        tags: tags ?? [],
        footprint_ref,
        symbol: { designator_prefix, name: symbol_name, pins, primitives: [], units: [] },
      }),
    );
  }),
);

server.registerTool(
  "get_library_part",
  {
    description:
      "Fetch one component in full by its id: the symbol (per-pin number, name, position), the " +
      "footprint (pads, body) and the 3D model. Use this after search_library to learn a part's real " +
      "pin numbers (e.g. which pin is VDD/VSS/a GPIO) before connect_net, instead of guessing.",
    inputSchema: z.object({
      project_id: nonEmptyId.optional().describe("Read the project-owned definition when inspecting an existing design"),
      component_id: z
        .string()
        .describe("Component id from search_library, e.g. 'r_0603_1608metric' or 'stm32f100c4tx'"),
    }),
  },
  tool(async ({ component_id, project_id }) => {
    const path = project_id ? `/api/v1/projects/${encodeURIComponent(project_id)}/library/components/${encodeURIComponent(component_id)}` : `/api/v1/components/${encodeURIComponent(component_id)}`;
    return ok(await get(path));
  }),
);

server.registerTool(
  "set_component_provenance",
  {
    description:
      "Record primary-document provenance and engineering review for a library component. Mark critical " +
      "parts only after verifying their actual datasheet pinout and land pattern. Critical parts block " +
      "board checks and fabrication export until every evidence field is present and both verifications are 'verified'.",
    inputSchema: z.object({
      component_id: z.string().min(1).describe("Library component id, not a schematic instance id"),
      critical: z.boolean().describe("Whether fabrication must require completed review evidence"),
      datasheet_url: z.string().url().optional().describe("Primary manufacturer datasheet URL"),
      document_revision: z.string().min(1).optional().describe("Datasheet/document revision actually reviewed"),
      retrieved_at: z.string().min(1).optional().describe("ISO-8601 date/time the document was retrieved"),
      pin_verification: z.enum(["verified", "pending", "failed"]).optional(),
      footprint_verification: z.enum(["verified", "pending", "failed"]).optional(),
      reviewer: z.string().min(1).optional().describe("Person or accountable review identity"),
    }),
  },
  tool(async ({ component_id, critical, datasheet_url, document_revision, retrieved_at, pin_verification, footprint_verification, reviewer }) => {
    const provenance = {
      critical, datasheet_url, document_revision, retrieved_at,
      pin_verification, footprint_verification, reviewer,
    };
    const record = await put<Record<string, unknown>>(
      `/api/v1/components/${encodeURIComponent(component_id)}/provenance`, provenance,
    );
    // Current value and required value stay apart: "field=verified" alone
    // reads as though the field were already verified.
    const requirement = (field: string, actual: string | undefined, required: string) =>
      ({ field, actual_value: actual ?? null, required_value: required });
    const missing = critical ? [
      !datasheet_url && requirement("datasheet_url", undefined, "recorded"),
      !document_revision && requirement("document_revision", undefined, "recorded"),
      !retrieved_at && requirement("retrieved_at", undefined, "recorded"),
      pin_verification !== "verified" && requirement("pin_verification", pin_verification, "verified"),
      footprint_verification !== "verified" && requirement("footprint_verification", footprint_verification, "verified"),
      !reviewer && requirement("reviewer", undefined, "recorded"),
    ].filter((entry): entry is ReturnType<typeof requirement> => Boolean(entry)) : [];
    return ok({ record, critical_verification_missing: missing });
  }),
);

server.registerTool(
  "record_part_evidence",
  {
    description:
      "Record one primary-source document for a library part, separately per kind: pin_table, package_drawing, " +
      "land_pattern, package_identity. Each carries url, document_revision, page, retrieved_at, optional sha256, " +
      "reviewer and scope. A land_pattern says land_source: manufacturer_recommended, " +
      "derived_from_manufacturer_formula (then derivation: inputs with units, formula, units, tolerance_evaluated, " +
      "unevaluated_conditions) or compared_with_library. extraction=automatic marks tool-extracted values that a " +
      "person has not confirmed; they are shown but never verify anything. package_drawing and land_pattern " +
      "evidence is pinned to the footprint geometry at record time — editing the footprint retires it. Once a " +
      "critical part has any structured evidence, pin_verification=verified needs a counted pin_table and " +
      "footprint_verification=verified needs counted package_drawing AND land_pattern evidence; a package-code " +
      "match (package_identity) never stands in for lands. remove=true deletes the evidence with that id.",
    inputSchema: z.object({
      component_id: nonEmptyId,
      evidence_id: nonEmptyId,
      remove: z.boolean().default(false),
      kind: z.enum(["pin_table", "package_drawing", "land_pattern", "package_identity"]).optional(),
      url: z.string().url().optional(),
      document_revision: z.string().min(1).optional(),
      page: z.string().optional(),
      retrieved_at: z.string().min(1).optional(),
      sha256: z.string().optional(),
      reviewer: z.string().min(1).optional(),
      scope: z.string().min(1).optional(),
      extraction: z.enum(["manual", "automatic"]).default("manual"),
      land_source: z.enum(["manufacturer_recommended", "derived_from_manufacturer_formula", "compared_with_library"]).optional(),
      derivation: z.object({
        inputs: z.record(z.string(), z.string()),
        formula: z.string().min(1),
        units: z.string().min(1),
        tolerance_evaluated: z.boolean().default(false),
        unevaluated_conditions: z.array(z.string()).default([]),
      }).optional(),
    }),
  },
  tool(async ({ component_id, evidence_id, remove, ...fields }) => {
    const base = `/api/v1/components/${encodeURIComponent(component_id)}/evidence`;
    if (remove) return ok(await del(`${base}/${encodeURIComponent(evidence_id)}`));
    return ok(await put(base, { id: evidence_id, ...fields }));
  }),
);

server.registerTool(
  "get_part_evidence",
  {
    description:
      "Read a library part's structured evidence and what it establishes now: per-document states (counts, " +
      "why_not — automatic extraction, or reviewed against a different footprint geometry), the nominal vs " +
      "tolerance evaluation of a derived land pattern, the current footprint_fingerprint, and the requirements " +
      "still unmet for the verification the provenance claims.",
    inputSchema: z.object({ component_id: nonEmptyId }),
  },
  tool(async ({ component_id }) =>
    ok(await get(`/api/v1/components/${encodeURIComponent(component_id)}/evidence`)),
  ),
);

// ════════════════════════════════════════════════════════════════════
//  Footprint / PCB-readiness tools
//  (Board layout itself lives in the frontend and is not server-driveable yet.)
// ════════════════════════════════════════════════════════════════════

server.registerTool(
  "search_footprints",
  {
    description:
      "Search the footprints the component library carries. Returns 'Library:Name' refs " +
      "usable as footprint_ref for add_component / replace_part.",
    inputSchema: z.object({
      q: z.string().optional().describe("Case-insensitive substring over 'Library:Name'"),
      limit: z.number().int().min(1).max(200).default(30),
    }),
  },
  tool(async ({ q, limit }) => {
    const params = new URLSearchParams();
    if (q) params.set("q", q);
    params.set("limit", String(limit ?? 30));
    const refs = await get<string[]>(`/api/v1/footprints?${params.toString()}`);
    return ok({ total: refs.length, refs });
  }),
);

server.registerTool(
  "add_footprint",
  {
    description:
      "Publish a shared footprint for all AIR-eda users. Requires mcp:library:write over HTTP; reauthorize if missing. The server records the author. Existing refs are never overwritten by this tool. Use when search_footprints has " +
      "nothing suitable. Geometry is in canvas units (10 units = 1 mm) with pad x/y as the " +
      "top-left corner, matching what get_footprint_geometry returns.",
    inputSchema: z.object({
      ref: z.string().describe("'Library:Name', e.g. 'ACME:SensorX1_SON4'"),
      width: z.number().describe("Overall geometry box width, canvas units"),
      height: z.number(),
      body: z
        .object({ x: z.number(), y: z.number(), width: z.number(), height: z.number() })
        .describe("The part body outline inside the box"),
      pads: z
        .array(
          z.object({
            pin: z.string().describe("Pad number a schematic pin matches on, e.g. '1'"),
            x: z.number().describe("Top-left corner of the pad, canvas units"),
            y: z.number(),
            width: z.number(),
            height: z.number(),
            shape: z.string().default("rect"),
            plated_through: z.boolean().default(false),
            hole_diameter: z.number().default(0),
          }),
        )
        .min(1),
    }),
  },
  tool(async (args) => ok(await post(`/api/v1/footprints`, args))),
);

server.registerTool(
  "get_footprint_geometry",
  {
    description:
      "Get the pad geometry (pads, holes, body, bounding box) of a footprint by its " +
      "'Library:Name' ref — the same geometry the router, the DRC and the Gerber export " +
      "work from. Useful to verify pad/pin counts before wiring.",
    inputSchema: z.object({ project_id: nonEmptyId.optional().describe("Use the pinned geometry of this project"), footprint_ref: z.string().describe("e.g. 'Resistor_SMD:R_0603_1608Metric'") }),
  },
  tool(async ({ footprint_ref, project_id }) => {
    const path = project_id ? `/api/v1/projects/${encodeURIComponent(project_id)}/library/footprint?ref=${encodeURIComponent(footprint_ref)}` : `/api/v1/footprints/geometry?ref=${encodeURIComponent(footprint_ref)}`;
    return ok(await get(path));
  }),
);

server.registerTool(
  "list_missing_footprints",
  {
    description:
      "List the project's components that have no footprint assigned, with the footprint their " +
      "library component declares as a suggestion. Use before PCB work: a component without a " +
      "footprint cannot be placed on the board.",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => {
    const project = await get<ProjectDto>(
      `/api/v1/projects/${encodeURIComponent(project_id)}`,
    );
    const missing = project.schematic.components.filter(
      (component) => !component.footprint_ref?.trim(),
    );

    const items = await Promise.all(
      missing.map(async (component) => {
        // The component's symbol_ref is the library component's id, and that
        // record names the footprint it was built for.
        const componentId = component.symbol_ref?.split("#")[0]?.trim();
        let suggested: string | null = null;
        if (componentId) {
          try {
            const part = await get<{ footprint?: { name?: string | null } | null }>(
              `/api/v1/components/${encodeURIComponent(componentId)}`,
            );
            suggested = part.footprint?.name ?? null;
          } catch {
            // Not in the library (or removed): report it with no suggestion
            // rather than failing the whole listing.
          }
        }
        return {
          component_id: component.id,
          refdes: component.refdes,
          symbol_ref: component.symbol_ref ?? null,
          suggested_footprint_ref: suggested,
        };
      }),
    );

    return ok({ total: items.length, items });
  }),
);

// ════════════════════════════════════════════════════════════════════
//  PCB board layout tools (persisted server-side in project.board)
//  Coordinates are canvas units (10 px per mm), matching the web editor.
// ════════════════════════════════════════════════════════════════════

server.registerTool(
  "get_board",
  {
    description:
      "Return just the PCB layout of a project: placed parts, traces, vias, and net settings.",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => {
    const project = await get<ProjectDto>(
      `/api/v1/projects/${encodeURIComponent(project_id)}`,
    );
    return ok(project.board);
  }),
);

server.registerTool(
  "get_pcb_territories",
  {
    description:
      "Return concrete PCB placement territories projected from schematic module instances, including canonical path, refdes chain, member component paths, persisted bounds, and placed/unplaced counts.",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) =>
    ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/pcb-territories`)),
  ),
);

server.registerTool(
  "analyze_board_placement",
  {
    annotations: { readOnlyHint: true },
    description:
      "Read-only quantitative PCB placement audit using resolved pad coordinates: decoupling capacitor distances to their target IC supply pins (good <= 2.5 mm, warn <= 4.5 mm, far > 4.5 mm), territory coherence/fragmentation outliers and overlaps, distant passive satellites (series resistors, crystals, pull-ups), longest non-GND nets by HPWL, ratsnest crossing count, declared placement_group spans, tight_courtyard_pairs (< 0.30 mm gap), board outline/chamfer edge_clearances (< 0.50 mm gap or outside), passive 180° + IC 4-way rotation_hints, and ic_rotation_comparisons (wire_mm + crossings per cardinal angle). Run during Stage 3 placement and before routing.",
    inputSchema: z.object({ project_id: nonEmptyId }),
  },
  tool(async ({ project_id }) =>
    ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/board/placement-analysis`)),
  ),
);

server.registerTool(
  "get_board_pads",
  {
    description:
      "Resolve every placed part's pads to world coordinates (canvas units, 10 = 1 mm), tagged with " +
      "refdes, pin, the net it belongs to, size (w,h) and board side. This is the ground truth for " +
      "routing and verification — use it instead of computing pad_world = part.xy + pad.xy yourself. " +
      "Returns { pads: [{refdes, component_id, pin, net, x, y, w, h, side}] }.",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => {
    return ok(
      await get(`/api/v1/projects/${encodeURIComponent(project_id)}/board/pads`),
    );
  }),
);

server.registerTool(
  "inspect_board_region",
  {
    description:
      "Return a compact manual-routing view of pads, traces and vias touching bbox (canvas units; 10 = 1 mm). Traces crossing the box are included even when both endpoints are outside. Defaults to copper traces; include_graphics=true also returns silkscreen and outline strokes. include_courtyards=true returns native assembly bounds [x_min,y_min,x_max,y_max], four corners in perimeter order, mounting layer and has_plated_pads for each footprint whose bounds touch the box. net_names filters the pads, traces and vias independently of the courtyards. limit is a per-kind cap; the response has total per-kind counts, truncated, the board revision and next_offset. Page with offset=next_offset plus that revision: a page from a changed board is refused (409) rather than mixed in. all_pages=true fetches every page against one revision and returns complete lists with complete=true.",
    inputSchema: z.object({ project_id: nonEmptyId, bbox: z.object({ x_min: z.number(), y_min: z.number(), x_max: z.number(), y_max: z.number() }).strict(), net_names: z.array(nonEmptyId).optional(), include_graphics: z.boolean().default(false), include_courtyards: z.boolean().default(false), limit: z.number().int().min(0).max(200).optional(), offset: z.number().int().min(0).optional(), revision: z.string().min(1).optional(), all_pages: z.boolean().default(false) }),
  },
  tool(async ({ project_id, bbox, net_names, include_graphics, include_courtyards, limit, offset, revision, all_pages }) => {
    type Page = { courtyards?: unknown[]; pads: unknown[]; traces: unknown[]; vias: unknown[]; truncated: boolean; total: Record<string, number>; revision: string; next_offset?: number };
    const fetchPage = (pageOffset: number | undefined, pageRevision: string | undefined) => {
      const query = new URLSearchParams({ x_min: String(bbox.x_min), y_min: String(bbox.y_min), x_max: String(bbox.x_max), y_max: String(bbox.y_max) });
      if (include_courtyards) query.set("include_courtyards", "true");
      if (include_graphics) query.set("include_graphics", "true");
      if (net_names?.length) query.set("net_names", net_names.join(","));
      if (limit !== undefined) query.set("limit", String(limit));
      if (pageOffset !== undefined) query.set("offset", String(pageOffset));
      if (pageRevision) query.set("revision", pageRevision);
      return get<Page>(`/api/v1/projects/${encodeURIComponent(project_id)}/board/region?${query}`);
    };
    const first = await fetchPage(offset, revision);
    if (include_courtyards && !Array.isArray(first.courtyards)) {
      throw new Error("The connected API did not return the requested footprint courtyards.");
    }
    if (!all_pages) return ok(first);
    if (limit === 0) throw new Error("all_pages needs a positive limit");
    const merged = { ...first, pads: [...first.pads], traces: [...first.traces], vias: [...first.vias] };
    let next = first.next_offset;
    while (next !== undefined) {
      const page = await fetchPage(next, first.revision);
      if (merged.courtyards && page.courtyards) merged.courtyards.push(...page.courtyards);
      merged.pads.push(...page.pads);
      merged.traces.push(...page.traces);
      merged.vias.push(...page.vias);
      next = page.next_offset;
    }
    const expected = (kind: string) => Math.max(0, (first.total[kind] ?? 0) - (offset ?? 0));
    const complete = merged.pads.length === expected("pads")
      && merged.traces.length === expected("traces")
      && merged.vias.length === expected("vias")
      && (!include_courtyards || merged.courtyards?.length === expected("courtyards"));
    return ok({ ...merged, truncated: false, next_offset: undefined, complete });
  }),
);

server.registerTool(
  "probe_board_route_geometry",
  {
    description:
      "Read-only routing arithmetic against the current complete board, including inner-layer copper, part-owned copper strokes and resolved authored silkscreen (including visible text). Via queries check the physical drill hole against authored legend on both sides at 0.15 mm minimum; segment queries do not treat silk as copper. The silk group reports signed edge gap, clearance margin, complete counts and nearest strokes. First inspect pads and the all-net corridor, then pass that project revision; reuse both returned revision and geometry_revision for later probes. A changed project or resolved footprint geometry is refused. Query arbitrary via coordinates/surface segments, or expand a full proposed route. Returns signed margins, complete obstacle/violation counts and nearest physical witnesses per kind. Pads use conservative rotated rectangles, matching the evaluated routing helper. allowed_bbox checks proposed points only and never filters obstacles. No copper is added or removed. Zero negative margins or pad visits do not prove connectivity, legality, or completion: still preview the full identical changeset, check all-net nonregression and endpoint connectivity, then save/reload. Zones, keepouts, new copper against itself, planned removals/moves, silkscreen mask/width/edge rules, optional library legend and other manufacturing rules are not checked. Use at most eight probe calls per local routing decision; do not spend them guessing unrelated corridors.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      revision: nonEmptyId,
      geometry_revision: nonEmptyId.optional(),
      net_name: nonEmptyId,
      width: z.number().finite().positive().max(1e6),
      via_spec: z.object({ diameter: z.number().finite().positive().max(1e6), drill: z.number().finite().positive().max(1e6), count: z.number().int().nonnegative().optional() }).strict(),
      allowed_bbox: z.array(z.number().finite()).length(4).optional(),
      witness_limit: z.number().int().min(1).max(8).default(1),
      request: z.union([
        z.object({ queries: z.array(z.discriminatedUnion("kind", [
          z.object({ kind: z.literal("via"), point: coordinatePair }).strict(),
          z.object({ kind: z.literal("segment"), points: z.array(coordinatePair).length(2), layer: z.enum(["front_copper", "back_copper"]) }).strict(),
        ])).min(1).max(32) }).strict(),
        z.object({ route: z.object({ points: z.array(coordinatePair).min(2).max(24), layers: z.array(z.enum(["front_copper", "back_copper"])).min(2).max(24) }).strict() }).strict(),
      ]),
    }).strict(),
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
  },
  tool(async ({ project_id, ...request }) => ok(
    await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/route-geometry`, request),
  )),
);

server.registerTool(
  "render_board",
  {
    description:
      "Render the current board layout to an SVG string (outline, copper front=red/back=blue, pads, " +
      "vias, refdes labels). Optionally overlay unrouted ratsnest lines (show_ratsnest=true, " +
      "exclude_power_ratsnest=true) and component courtyard polygons (show_courtyards=true). " +
      "Returns { svg, width, height }; the svg can be shown to the user or saved to a .svg file.",
    inputSchema: z.object({
      project_id: z.string(),
      show_ratsnest: z.boolean().optional().default(false),
      show_courtyards: z.boolean().optional().default(false),
      exclude_power_ratsnest: z.boolean().optional().default(false),
    }),
  },
  tool(async ({ project_id, show_ratsnest, show_courtyards, exclude_power_ratsnest }) => {
    const query = new URLSearchParams();
    if (show_ratsnest) query.set("show_ratsnest", "true");
    if (show_courtyards) query.set("show_courtyards", "true");
    if (exclude_power_ratsnest) query.set("exclude_power_ratsnest", "true");
    const qs = query.toString();
    return ok(
      await get(`/api/v1/projects/${encodeURIComponent(project_id)}/board/render${qs ? `?${qs}` : ""}`),
    );
  }),
);

// Parametric profiles retain exact arcs through save/load, DRC and Gerber.
const outlineCornerSchema = z.discriminatedUnion("kind", [
  z.object({kind:z.literal("sharp")}).strict(),
  z.object({kind:z.literal("chamfer"),size:z.number().finite().positive()}).strict(),
  z.object({kind:z.literal("fillet"),size:z.number().finite().positive()}).strict(),
]);
const boardOutlineSchema = z.discriminatedUnion("kind", [
  z.object({kind:z.literal("circle"),center:coordinatePair,radius:z.number().finite().positive()}).strict(),
  z.object({kind:z.literal("polygon"),vertices:z.array(z.object({point:coordinatePair,corner:outlineCornerSchema.default({kind:"sharp"})}).strict()).min(3).max(64)}).strict(),
]);
server.registerTool("get_board_outline", {
  description:"Read the exact native board profile or a legacy Edge.Cuts polygon. Coordinates use canvas units (10 = 1 mm). No mutation.",
  inputSchema:z.object({project_id:nonEmptyId}),
  annotations:{readOnlyHint:true,destructiveHint:false,openWorldHint:false},
},tool(async({project_id})=>ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/board/outline`))));
server.registerTool("preview_board_outline", {
  description:"Clone-only preview of a circle or polygon with per-vertex C chamfers/R fillets. C size is setback; R size is radius. Returns exact geometry, DRC delta and revision/hash guards. No mutation. Apply only when safe_to_apply and regression_issue_count=0; the raw delta may include unrouted nets.",
  inputSchema:z.object({project_id:nonEmptyId,outline:boardOutlineSchema}),
  annotations:{readOnlyHint:true,destructiveHint:false,openWorldHint:false},
},tool(async({project_id,outline})=>ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/outline/preview`,{outline}))));
server.registerTool("apply_board_outline", {
  description:"Apply an exact board profile directly without requiring a DRC pass. Optional expected_revision/expected_plan_hash enforce optimistic concurrency if provided. Atomically replaces legacy Edge.Cuts and records undo/snapshot.",
  inputSchema:z.object({project_id:nonEmptyId,outline:boardOutlineSchema,expected_revision:nonEmptyId.optional(),expected_plan_hash:nonEmptyId.optional()}),
},tool(async({project_id,...request})=>ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/outline`,request))));
// Send image bytes explicitly. Do not open arbitrary paths on the MCP host.
const projectInfoPath=(id:string)=>`/api/v1/projects/${encodeURIComponent(id)}/info`;
function compactInfo(row:Record<string,unknown>){
  if(!row.info)return row;
  const {thumbnail,...fields}=row.info as Record<string,unknown>;
  return {...row,info:{...fields,has_thumbnail:!!thumbnail}};
}
server.registerTool("get_project_info",{
 description:"Read project name, version and editable metadata. See skill://air-eda-project-settings/SKILL.md.",
 annotations:{readOnlyHint:true},
 inputSchema:z.object({project_id:nonEmptyId})
},tool(async({project_id})=>ok(compactInfo(await get(projectInfoPath(project_id))))));
const shortField=z.string().max(120).optional();
server.registerTool("update_project_info",{
 description:"Preview or save a metadata patch without renaming the project ID. Defaults to preview. Review legend_changes before accepting printed changes.",
 inputSchema:z.object({project_id:nonEmptyId,expected_version:nonEmptyId,preview:z.boolean().default(true),accept_legend_changes:z.boolean().default(false),name:z.string().trim().min(1).max(120).optional(),info:z.object({
 description:z.string().max(4000).optional(),product_number:shortField,revision:shortField,stage:z.enum(["","Prototype","EVT","DVT","PVT","MP","EOL"]).optional(),author:shortField,organization:shortField,tags:z.array(z.string().trim().min(1).max(40)).max(24).optional(),archived:z.boolean().optional()
 }).strict().optional()})
},tool(async({project_id,...patch})=>ok(compactInfo(await put(projectInfoPath(project_id),patch)))));

const textLayer = z.enum(["front_silkscreen", "back_silkscreen", "front_fab", "back_fab", "user_comments", "user_drawings"]);
const textContent = z.string().min(1).describe("Literal PCB text or project template, up to 512 characters after expansion.");
const textStyle = {
  text: textContent.optional(),
  layer: textLayer.optional(),
  height: z.number().min(2).max(200).optional().describe("Canvas height, default 10 (1 mm)."),
  thickness: z.number().min(0.5).max(20).optional().describe("Stroke width in canvas units, at most half the height. Omit for the board silkscreen minimum (otherwise 1.5) on creation. Updates preserve existing width."),
  rotation: z.number().min(-36000).max(36000).optional().describe("Clockwise degrees."),
  mirrored: z.boolean().optional().describe("New back layers default to mirrored. Omit to preserve when staying on the same layer."),
};
const textPlacement = {
  ...textStyle, x: z.number().optional(), y: z.number().optional(),
  allow_overlap: z.boolean().optional().describe("Allow conservative ink bounding box overlaps only after visual review. Does not bypass silk DRC."),
};
const textRevision = nonEmptyId.describe("Exact revision string from preview, space search or list. Refresh after any edit.");
const textProject = {project_id: nonEmptyId};
const textDetails = {include_strokes: z.boolean().optional().describe("Include rendered stroke points. Use with a single text or small page.")};
const textHelp = " Native PCB editor text. Board top view, 10 units/mm, x/y at the unrotated top-left anchor. See skill://air-eda-pcb-text/SKILL.md.";
function boardTextTool<T extends z.ZodRawShape>(name: string, action: string, description: string, fields: T) {
  server.registerTool(name, {
    description: description + textHelp,
    inputSchema: z.object({...textProject, ...fields}).strict(),
  }, tool(async (args: Record<string, unknown>) => {
    const {project_id, ...input} = args;
    return ok(await post(`/api/v1/projects/${encodeURIComponent(String(project_id))}/board/texts`, {...input, action}));
  }));
}
boardTextTool("list_board_texts", "list", "List editable PCB texts, raw and expanded values, bounds, IDs and revision. Optional read-only fields may use part-local coordinates.", {
  id: nonEmptyId.optional(), layer: textLayer.optional(), include_readonly: z.boolean().optional(),
  offset: z.number().int().nonnegative().optional(), limit: z.number().int().min(1).max(200).optional(), ...textDetails,
});
boardTextTool("preview_board_text", "preview", "Preview new text (text,x,y) or changes to id without writing. Check can_apply, issues and possible_overlaps. Only silkscreen layers receive silk checks.", {
  id: nonEmptyId.optional(), ...textPlacement, ...textDetails,
});
boardTextTool("find_board_text_space", "find", "Read-only search for a free silkscreen rectangle for text or an existing id. Reuse returned item.x/y and the same style, check can_apply.", {
  id: nonEmptyId.optional(), ...textStyle, layer: z.enum(["front_silkscreen","back_silkscreen"]).optional(),
});
boardTextTool("add_board_text", "add", "Place a new editable PCB text after preview. Returns item.id and new revision.", {
  ...textPlacement, text: textContent, x: z.number(), y: z.number(), expected_revision: textRevision,
});
boardTextTool("update_board_text", "update", "Change only the supplied fields of an editable PCB text after preview.", {
  ...textPlacement, id: nonEmptyId, expected_revision: textRevision,
});
boardTextTool("remove_board_text", "remove", "Remove a single editable PCB text by exact ID. Imported text and component fields are protected.", {
  id: nonEmptyId, expected_revision: textRevision,
});

const printRgb=z.string().regex(/^#[0-9a-fA-F]{6}$/);
const printFace=z.object({base:printRgb,ink:printRgb}).strict();
server.registerTool("set_board_color_silk",{
  description:"Replace the complete print palette on a copy. Use check_board_artwork for the current palette and revision. Keys are silk part_id values from board/render-model, drawing or artwork IDs. null restores monochrome after converting images. Proof only: blocks production Gerber and JLCPCB ZIP.",
  inputSchema:z.object({
    project_id:nonEmptyId,expected_revision:nonEmptyId,
    settings:z.object({front:printFace,back:printFace,overrides:z.record(z.string(),printRgb),
      mask:z.enum(["white","other","unknown"]),finish:z.enum(["enig","other","unknown"]),
      outer_oz:z.number().min(0).max(20).describe("Declared outer copper oz, 0 if unknown"),
    }).strict().nullable()
  }),
},tool(async({project_id,expected_revision,settings})=>
  ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/artwork`,
    {action:"color",expected_revision,artwork:settings,compact:true}))));
const artworkSettings = z.object({
  original_color:z.boolean().optional().describe("Use original colors and alpha in color mode. Set false to recompute monochrome ink."),
  source:z.string().max(4200000).optional().describe("Image data URL, base64 encoded SVG/PNG/JPEG/WebP (max 3 MiB). No remote URLs."),
  name:z.string().max(512).optional(),side:z.enum(["front","back"]).optional(),
  x:z.number().finite().optional(),y:z.number().finite().optional(),
  width:z.number().min(1).max(10000).optional(),height:z.number().min(1).max(10000).optional(),
  rotation:z.number().finite().optional(),threshold:z.number().int().min(0).max(255).optional(),
  invert:z.boolean().optional(),smooth:z.number().min(0).max(1).optional(),correct:z.boolean().optional(),locked:z.boolean().optional(),
}).strict();
const artworkHelp=" Board space is top view, center x/y and dimensions in canvas units (10/mm), clockwise degrees. Back is mirrored automatically. Read skill://air-eda-silk-artwork/SKILL.md.";
for(const [name,action,description] of [
  ["preview_board_artwork","preview","Convert and inspect artwork without writing. Omit id for new artwork. Returns revision, areas, errors and possible overlaps."],
  ["find_artwork_space","find","Find a conservative empty silk rectangle using side, width and height. Returns center x/y."],
  ["check_board_artwork","check","List artwork IDs and check saved print geometry against the board."],
  ["import_board_artwork","import","Add a new silk image with the exact settings from preview and its expected_revision."],
  ["update_board_artwork","update","Reprocess or move an existing silk image by id with the revision from preview. Unlock separately."],
  ["remove_board_artwork","remove","Remove an unlocked silk image by id with the revision from check_board_artwork."],
] as const){
  const write=["import","update","remove"].includes(action);
  server.registerTool(name,{
    description:description+artworkHelp,
    inputSchema:z.object({
      project_id:nonEmptyId,
      id:action==="remove"||action==="update"?nonEmptyId:nonEmptyId.optional(),
      expected_revision:write?nonEmptyId:nonEmptyId.optional(),
      artwork:artworkSettings.optional(),
      include_regions:z.boolean().default(false).describe("Return print polygons for a read-only preview. Can be large."),
    }),
  },tool(async({project_id,id,expected_revision,artwork,include_regions})=>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/artwork`,
      {action,id,expected_revision,artwork:artwork??{},compact:write||!include_regions}))));
}

server.registerTool("set_board_outline", {
  description:"Set a rectangular native board profile with optional equal C chamfers directly without running a blocking DRC preview. Canvas units: 10 = 1 mm. Legacy corner_radius means C setback, preserved for compatibility. Use apply_board_outline for circles or per-corner C/R.",
  inputSchema:z.object({project_id:nonEmptyId,x:z.number().finite(),y:z.number().finite(),width:z.number().finite().positive(),height:z.number().finite().positive(),corner_radius:z.number().finite().nonnegative().default(0)}),
},tool(async({project_id,x,y,width,height,corner_radius})=>{
  const outline={kind:"polygon",vertices:[[x,y],[x+width,y],[x+width,y+height],[x,y+height]].map(point=>({point,corner:corner_radius>0?{kind:"chamfer",size:corner_radius}:{kind:"sharp"}}))};
  return ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/outline`,{outline}));
}));

server.registerTool(
  "auto_place_parts",
  {
    description:
      "Place schematic components using a net-aware layout (HPWL) with decoupling caps pulled next to " +
      "their IC's power pins (just clear of the IC courtyard, no overlap). Skips power/# symbols. " +
      "By default idempotent (keeps existing placements, places only unplaced parts); pass replace=true " +
      "to re-place everything (clears existing placements and routing first). Returns the placed count, " +
      "any footprints it couldn't size, and the updated board (then confirm with get_board).",
    inputSchema: z.object({
      project_id: z.string(),
      origin_x: z.number().default(120).describe("Top-left of the placement block (canvas units)"),
      origin_y: z.number().default(120),
      gap: z.number().default(25).describe("Edge-to-edge spacing between footprints (canvas units)"),
      territory_gap: z.number().default(80).describe("Gap between module-instance placement territories (canvas units)"),
      layer: z.enum(["front", "back"]).default("front"),
      replace: z
        .boolean()
        .default(false)
        .describe("Re-place every component: clear existing placements + routing first, then lay out fresh"),
    }),
  },
  tool(async ({ project_id, origin_x, origin_y, gap, territory_gap, layer, replace }) => {
    const result = (await post(
      `/api/v1/projects/${encodeURIComponent(project_id)}/board/auto-place`,
      { origin_x, origin_y, gap, territory_gap, layer, replace },
    )) as { placed: number; skipped_unresolved: string[]; territories: unknown[]; project: unknown };
    const validation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/validation`,
    );
    // Return compact: placement counts + validation, not full project
    return ok({
      placed: result.placed,
      skipped_unresolved: result.skipped_unresolved,
      territory_count: (result.territories as any)?.length ?? 0,
      validation: summarizeValidation(validation.report),
    });
  }),
);

server.registerTool(
  "place_part",
  {
    description:
      "Place (or replace by id) a single footprint on the board for a schematic component, then re-validate.",
    inputSchema: z.object({
      project_id: z.string(),
      component_id: z.string().describe("Schematic component id this placement realizes"),
      refdes: z.string(),
      footprint_ref: z.string(),
      x: z.number(),
      y: z.number(),
      layer: z.enum(["front", "back"]).default("front"),
      rotation: z.number().default(0).describe("0/90/180/270"),
      flipped: z.boolean().default(false),
      part_id: z.string().optional().describe("Board part id; defaults to 'bp-<component_id>'"),
    }),
  },
  tool(async ({ project_id, component_id, refdes, footprint_ref, x, y, layer, rotation, flipped, part_id }) => {
    return applyAndValidate(
      project_id,
      [
        {
          op: "place_part",
          part: {
            id: part_id ?? `bp-${component_id}`,
            component_id,
            // Matches schematic_board_parts' source key for a top-level part, so
            // the editor can reconcile this placement back to its schematic part.
            source_key: `${component_id}@0`,
            refdes,
            footprint_ref,
            x,
            y,
            layer,
            rotation,
            flipped,
          },
        },
      ],
      `Place ${refdes}`,
    );
  }),
);

const movePartSpecSchema = z.object({
  part_id: z.string(),
  x: z.number().optional(),
  y: z.number().optional(),
  center_x: z.number().optional().describe("Target courtyard centre X (canvas units, 10 = 1 mm)"),
  center_y: z.number().optional().describe("Target courtyard centre Y (canvas units, 10 = 1 mm)"),
  pin1_x: z.number().optional().describe("Target Pad 1 centre X (canvas units)"),
  pin1_y: z.number().optional().describe("Target Pad 1 centre Y (canvas units)"),
  dx: z.number().optional().describe("Relative X delta from current centre (canvas units)"),
  dy: z.number().optional().describe("Relative Y delta from current centre (canvas units)"),
  rotation: z.number().optional(),
  flipped: z.boolean().optional(),
  layer: z.enum(["front", "back"]).optional(),
  anchor: z.enum(["origin", "center", "pin1"]).optional().describe("How x/y are interpreted (defaults to origin unless center_x/y or pin1_x/y is given)"),
});

server.registerTool(
  "move_part",
  {
    description:
      "Update a placed part's position / rotation / side using origin, center (center_x/center_y), " +
      "pin1 (pin1_x/pin1_y), or delta (dx/dy) coordinates. Returns a compact moved-part summary and placement delta.",
    inputSchema: movePartSpecSchema.extend({
      project_id: z.string(),
      preview: z.boolean().optional().default(false),
    }),
  },
  tool(async ({ project_id, preview, ...spec }) => {
    return ok(
      await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/move-parts`, {
        parts: [spec],
        preview,
      }),
    );
  }),
);

server.registerTool(
  "move_parts",
  {
    description:
      "Batch move/rotate/flip multiple parts atomically in a single changeset (supports center_x/y, pin1_x/y, dx/dy, anchor, and preview=true) returning compact diff & HPWL/crossing deltas.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      parts: z.array(movePartSpecSchema).min(1),
      preview: z.boolean().optional().default(false),
      rationale: z.string().optional(),
    }),
  },
  tool(async ({ project_id, ...body }) =>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/move-parts`, body)),
  ),
);

server.registerTool(
  "place_near_pin",
  {
    description:
      "Place a part (e.g., decoupling cap or series resistor) right beside a target IC pin, auto-rotating so the matching-net pad (or pin 1) faces the pin while preserving courtyard clearance.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      part_id: nonEmptyId,
      target_part_id: nonEmptyId,
      target_pin: z.string().min(1),
      side: z.enum(["auto", "north", "south", "east", "west"]).optional().default("auto"),
      clearance_mm: z.number().nonnegative().optional().default(0.25),
      prefer_net_pad: z.boolean().optional().default(true),
      preview: z.boolean().optional().default(false),
    }),
  },
  tool(async ({ project_id, ...body }) =>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/place-near-pin`, body)),
  ),
);

server.registerTool(
  "align_parts",
  {
    description:
      "Align multiple parts along x or y axis (courtyard center) and optionally distribute them evenly (even_center or even_gap with spacing_mm).",
    inputSchema: z.object({
      project_id: nonEmptyId,
      part_ids: z.array(nonEmptyId).min(1),
      axis: z.enum(["x", "y"]),
      align: z.enum(["first", "center", "min", "max"]).optional().default("center"),
      distribute: z.enum(["none", "even_center", "even_gap"]).optional().default("none"),
      spacing_mm: z.number().nonnegative().optional(),
      anchor_value: z.number().optional(),
      preview: z.boolean().optional().default(false),
    }),
  },
  tool(async ({ project_id, ...body }) =>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/align-parts`, body)),
  ),
);

server.registerTool(
  "snap_to_edge",
  {
    description:
      "Snap an edge connector or component (e.g., USB-C J1, Pmod J2) to top/bottom/left/right board edge with exact overhang_mm.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      part_id: nonEmptyId,
      edge: z.enum(["top", "bottom", "left", "right"]),
      overhang_mm: z.number().optional().default(0),
      along_mm: z.number().optional(),
      rotation: z.number().optional(),
      preview: z.boolean().optional().default(false),
    }),
  },
  tool(async ({ project_id, ...body }) =>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/snap-to-edge`, body)),
  ),
);

server.registerTool(
  "reflow_parts_into_outline",
  {
    description:
      "Nudge unlocked non-connector parts that sit outside or closer than margin_mm to a shrunken/chamfered board outline back inside without overlapping courtyards (defaults to preview=true).",
    inputSchema: z.object({
      project_id: nonEmptyId,
      margin_mm: z.number().nonnegative().optional().default(0.5),
      include_edge_connectors: z.boolean().optional().default(false),
      preview: z.boolean().optional().default(true),
    }),
  },
  tool(async ({ project_id, ...body }) =>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/reflow-into-outline`, body)),
  ),
);

server.registerTool(
  "move_refdes",
  {
    description:
      "Move, rotate, resize, or hide/show an individual part's RefDes label as portable silkscreen artwork (kept attached to the part).",
    inputSchema: z.object({
      project_id: nonEmptyId,
      part_id: nonEmptyId,
      x: z.number().optional(),
      y: z.number().optional(),
      dx: z.number().optional(),
      dy: z.number().optional(),
      rotation: z.number().optional(),
      size_mm: z.number().positive().optional(),
      line_width_mm: z.number().positive().optional(),
      visible: z.boolean().optional(),
    }),
  },
  tool(async ({ project_id, ...body }) =>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/move-refdes`, body)),
  ),
);

server.registerTool(
  "auto_place_silkscreen",
  {
    description:
      "Automatically place RefDes labels for placed parts avoiding pads, mask openings, vias, board edges, courtyards, and other RefDes text.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      part_ids: z.array(nonEmptyId).optional(),
      text_height_mm: z.number().positive().optional().default(0.8),
      line_width_mm: z.number().positive().optional().default(0.15),
      clearance_mm: z.number().nonnegative().optional().default(0.18),
      preview: z.boolean().optional().default(false),
    }),
  },
  tool(async ({ project_id, ...body }) =>
    ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/auto-place-silkscreen`, body)),
  ),
);

server.registerTool(
  "set_part_lock",
  {
    description:
      "Fix a placed part where it is (locked=true) or release it (locked=false). Use for mounting holes, " +
      "connectors, sensors and anything else the enclosure or mechanics depend on. While locked, every " +
      "move_part, footprint-swapping place_part and remove_board_part on it is refused — in previews too — " +
      "so a placement repair cannot quietly shift a hole. Releasing is its own recorded change; never " +
      "release a lock just to clear a DRC warning without the mechanical owner agreeing. tolerance_mm turns the " +
      "lock into a movement envelope: the part may then move up to that distance from where it was locked " +
      "(its anchor), never rotate or change side.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      part_id: nonEmptyId,
      locked: z.boolean(),
      reason: z.string().min(1).optional().describe("Why the position is fixed, e.g. 'M3 boss in enclosure rev B'"),
      tolerance_mm: z.number().min(0).max(50).optional().describe("Allowed movement from the anchor, mm"),
    }),
  },
  tool(async ({ project_id, part_id, locked, reason, tolerance_mm }) =>
    applyAndValidate(
      project_id,
      [{ op: "set_part_lock", part_id, lock: locked ? { reason, tolerance_mm } : null }],
      locked ? `Lock ${part_id}` : `Release lock on ${part_id}`,
    ),
  ),
);

server.registerTool(
  "set_board_keepout",
  {
    description:
      "Add/replace (keepout given) or remove (remove=true) a design-intent keep-out area. Each kind is chosen " +
      "separately — forbid_parts, forbid_traces, forbid_vias, forbid_pours — on the listed copper layers, so a " +
      "'no parts near the magnetic sensor' area need not also forbid the GND pour under it. A part counts on its " +
      "side's outer layer (through-hole parts on every layer); a via counts when any layer is listed. Violations " +
      "are BOARD_KEEPOUT_VIOLATION errors in board DRC, previews and the Gerber gate. max_component_height_mm " +
      "limits part height instead (mm from the side's face, e.g. under an enclosure lid): parts taller by their 3D " +
      "model are BOARD_COMPONENT_HEIGHT errors and parts of unknown height BOARD_COMPONENT_HEIGHT_UNVERIFIED " +
      "warnings; through-hole leads count on the far side. Preview first with " +
      "preview_board_changeset (add_board_keepout / remove_board_keepout) to see what it would flag.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      keepout_id: nonEmptyId,
      remove: z.boolean().default(false),
      outline: z.array(coordinatePair).min(3).optional().describe("Polygon, canvas units (10 = 1 mm)"),
      layers: z.array(z.string().regex(/_copper$/)).min(1).optional(),
      forbid_parts: z.boolean().default(false),
      forbid_traces: z.boolean().default(false),
      forbid_vias: z.boolean().default(false),
      forbid_pours: z.boolean().default(false),
      max_component_height_mm: z.number().finite().min(0).optional(),
      reason: z.string().min(1).optional(),
    }),
  },
  tool(async ({ project_id, keepout_id, remove, outline, layers, forbid_parts, forbid_traces, forbid_vias, forbid_pours, max_component_height_mm, reason }) => {
    if (remove) {
      return applyAndValidate(project_id, [{ op: "remove_board_keepout", keepout_id }], `Remove keep-out ${keepout_id}`);
    }
    if (!outline || !layers) throw new Error("outline and layers are required unless remove=true");
    return applyAndValidate(project_id, [{
      op: "add_board_keepout",
      keepout: { id: keepout_id, outline, layers, forbid_parts, forbid_traces, forbid_vias, forbid_pours, max_component_height_mm, reason },
    }], `Keep-out ${keepout_id}`);
  }),
);

server.registerTool(
  "set_placement_group",
  {
    description:
      "Add/replace (part_ids given) or remove (remove=true) a placement group: parts that belong together, " +
      "e.g. one IC's decoupling capacitors or a gate-drive loop. With max_span_mm, board DRC warns " +
      "(BOARD_PLACEMENT_GROUP_SPREAD) when any two members' body centres are farther apart, naming both parts.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      group_id: nonEmptyId,
      remove: z.boolean().default(false),
      name: z.string().min(1).optional(),
      part_ids: z.array(nonEmptyId).min(2).optional(),
      max_span_mm: z.number().positive().optional(),
    }),
  },
  tool(async ({ project_id, group_id, remove, name, part_ids, max_span_mm }) => {
    if (remove) {
      return applyAndValidate(project_id, [{ op: "remove_placement_group", group_id }], `Remove group ${group_id}`);
    }
    if (!part_ids) throw new Error("part_ids are required unless remove=true");
    return applyAndValidate(project_id, [{
      op: "set_placement_group",
      group: { id: group_id, name: name ?? group_id, part_ids, max_span_mm },
    }], `Placement group ${group_id}`);
  }),
);

server.registerTool(
  "set_power_path",
  {
    description:
      "Record (or remove with remove=true) a high-current path: the nets that carry the full current, the " +
      "continuous current_a, outer/inner copper weight (oz), allowed temperature rise (°C), allowed drop per net " +
      "(mV) and optionally the current-sense shunt (part_id plus its two Kelvin sense nets). Conditions left out " +
      "stay missing — the path is then reported unverified, never assumed. Persisted with the board; undoable.",
    inputSchema: z.object({
      project_id: nonEmptyId,
      path_id: nonEmptyId,
      remove: z.boolean().default(false),
      name: z.string().min(1).optional(),
      nets: z.array(nonEmptyId).min(1).optional(),
      current_a: z.number().positive().optional(),
      outer_copper_oz: z.number().positive().optional(),
      inner_copper_oz: z.number().positive().optional(),
      max_temp_rise_c: z.number().positive().optional(),
      max_drop_mv: z.number().positive().optional(),
      shunt: z.object({ part_id: nonEmptyId, sense_nets: z.array(nonEmptyId).length(2) }).optional(),
    }),
  },
  tool(async ({ project_id, path_id, remove, name, nets, current_a, ...conditions }) => {
    if (remove) {
      return applyAndValidate(project_id, [{ op: "remove_power_path", path_id }], `Remove power path ${path_id}`);
    }
    if (!nets || current_a === undefined) throw new Error("nets and current_a are required unless remove=true");
    return applyAndValidate(project_id, [{
      op: "set_power_path",
      path: { id: path_id, name: name ?? path_id, nets, current_a, ...conditions },
    }], `Power path ${path_id}`);
  }),
);

// Extension jobs and their presentation share one protocol across all adapters.
const analysisProject = z.object({ project_id: nonEmptyId });
const analysisJob = analysisProject.extend({ job_id: nonEmptyId });
const extensionConditions = analysisProject.extend({ extension: nonEmptyId });
const analysisParameters = z.record(z.string(), z.unknown());
server.registerTool("get_analysis_pc_app", {
  description: "Get a versioned Docker-free analysis application for the USER PC, with download URL, SHA-256, supported platform/extensions, executable and connection arguments. Download and run only on the user's PC using local execution tools, never on this MCP server. Verify SHA-256 before extraction/execution. The user must personally approve the connection in the browser; never automate approval or expose credentials. Empty packages means unsupported platform. Release packages support Windows x64, macOS Apple Silicon/Intel and Ubuntu x64 with DC, thermal and EMC (built-in FDTD solver); no user Python or Docker installation is required.",
  inputSchema: analysisProject.extend({ platform: z.enum(["macos-arm64", "macos-x64", "windows-x64", "linux-x64"]).optional() }),
}, tool(async ({ project_id, platform }) => ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/analysis/pc-app${platform ? `?platform=${platform}` : ''}`))));
server.registerTool("get_analysis_pc_status", {
  description: "Read the current user's project-scoped PC connections and heartbeat status. No credentials are returned. A connected PC can execute only its supported extensions; connection alone is not proof of completed analysis.",
  inputSchema: analysisProject,
}, tool(async ({ project_id }) => ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/analysis/runners`))));

server.registerTool("list_analysis_extensions", {
  description: "Discover registered analysis extensions, versions, parameter schemas, limits and visualization kinds. Thermal/DC-loss are board scalar fields; radiation is a far-field polar diagram, never a board-surface electric field.",
  inputSchema: z.object({}),
}, tool(async () => ok(await get('/api/v1/analysis/extensions'))));
server.registerTool("get_analysis_conditions", {
  description: "Read extension conditions, exact revision/fingerprint, execution policy and PC runner availability. Defaults are assumptions, not measured operating conditions. Use these guards when saving/submitting. No design mutation.",
  inputSchema: extensionConditions,
}, tool(async ({ project_id, extension }) => ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/analysis/conditions?extension=${encodeURIComponent(extension)}`))));
server.registerTool("set_analysis_conditions", {
  description: "Save a complete extension parameter object from get_analysis_conditions with expected_revision. Backend validates the registered extension schema. Does not change copper or run the solver.",
  inputSchema: extensionConditions.extend({ expected_revision: nonEmptyId, parameters: analysisParameters }),
}, tool(async ({ project_id, ...body }) => ok(await put(`/api/v1/projects/${encodeURIComponent(project_id)}/analysis/conditions`, body))));
server.registerTool("run_analysis", {
  description: "Enqueue an extension analysis of an immutable design snapshot. Requires exact revision and fingerprint from get_analysis_conditions plus complete parameters. Default execution is on the user PC; keep the PC runner connected. Identical inputs may return an existing job with reused=true. Returns job_id as id; poll get_analysis_result until terminal status. A queued job is not a result or a validation pass. No design mutation.",
  inputSchema: extensionConditions.extend({ expected_revision: nonEmptyId, expected_fingerprint: nonEmptyId, parameters: analysisParameters }),
}, tool(async ({ project_id, ...body }) => ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/analysis/jobs`, body))));
server.registerTool("list_analysis_results", {
  description: "List saved extension jobs for this project without large field meshes. Includes queued/running/failed jobs; use get_analysis_result for result quality, saved conditions and current-design staleness.",
  inputSchema: analysisProject.extend({ extension: nonEmptyId.optional() }),
}, tool(async ({ project_id, extension }) => {
  const list = await get<{jobs: Array<{extension: string}>}>(`/api/v1/projects/${encodeURIComponent(project_id)}/analysis/jobs`);
  return ok({ ...list, jobs: extension ? list.jobs.filter(job => job.extension === extension) : list.jobs });
}));
function compactAnalysisFields(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(compactAnalysisFields);
  if (!value || typeof value !== 'object') return value;
  const out: Record<string, unknown> = {};
  for (const [key, child] of Object.entries(value)) {
    if ((key === 'cells' || key === 'e_rms_v_m') && Array.isArray(child)) out[`${key}_count`] = child.length;
    else out[key] = compactAnalysisFields(child);
  }
  return out;
}
server.registerTool("get_analysis_result", {
  description: "Get an extension job's status, progress, immutable parameters, result quality/warnings and current-design staleness. Large mesh/pattern arrays are omitted by default; include_field=true returns them for visualization. Never interpret unverified or stale results as validated predictions.",
  inputSchema: analysisJob.extend({ include_field: z.boolean().default(false) }),
}, tool(async ({ project_id, job_id, include_field }) => {
  const job = await get<Record<string, unknown>>(`/api/v1/projects/${encodeURIComponent(project_id)}/analysis/jobs/${encodeURIComponent(job_id)}`);
  return ok(include_field ? job : { ...job, result: compactAnalysisFields(job.result) });
}));
server.registerTool("cancel_analysis", {
  description: "Cancel a queued/running extension job. Keeps completed history and does not alter the board.",
  inputSchema: analysisJob,
}, tool(async ({ project_id, job_id }) => ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/analysis/jobs/${encodeURIComponent(job_id)}/cancel`, {}))));
server.registerTool("show_analysis_result", {
  description: "Request that the web workspace for this project opens Analysis and overlays a completed saved result. Shared across extensions. Rejects stale/missing/incomplete results; unverified requires explicit allow_unverified=true and stays labeled. Opacity is 0..1; layer applies to board scalar fields and frequency_index to far-field patterns. The response confirms a durable presentation request, NOT that a browser displayed it. An open workspace consumes it within a few seconds; a later workspace can consume it too. Does not change the board.",
  inputSchema: analysisJob.extend({ allow_unverified: z.boolean().default(false), opacity: z.number().min(0).max(1).default(.85), layer: nonEmptyId.optional(), frequency_index: z.number().int().nonnegative().optional() }),
}, tool(async ({ project_id, ...body }) => ok(await put(`/api/v1/projects/${encodeURIComponent(project_id)}/analysis/view`, { ...body, visible: true }))));
server.registerTool("hide_analysis_result", {
  description: "Request that this project's web analysis workspace hides its result overlay. Keeps saved results and board geometry.",
  inputSchema: analysisProject,
}, tool(async ({ project_id }) => ok(await put(`/api/v1/projects/${encodeURIComponent(project_id)}/analysis/view`, { job_id: null, visible: false }))));
server.registerTool("get_analysis_view", {
  description: "Read this project's latest durable presentation request, including requested job/extension/visibility/opacity/layer/frequency. This is not browser acknowledgement; get_analysis_result rechecks current result staleness.",
  inputSchema: analysisProject,
}, tool(async ({ project_id }) => ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/analysis/view`))));

const dcCaseSchema = z.object({
  id: nonEmptyId, name: z.string().max(200), net: nonEmptyId,
  source: z.object({ pad_key: nonEmptyId, voltage_v: z.number().positive().max(1000) }).nullable().default(null),
  loads: z.array(z.object({ id: nonEmptyId, pad_key: nonEmptyId, current_a: z.number().positive().max(10000), min_voltage_v: z.number().nonnegative().nullable().default(null) })).max(64).default([]),
  layers: z.array(z.object({ layer: nonEmptyId, copper_um: z.number().positive().max(1000).nullable().default(null), z_mm: z.number().min(0).max(100).nullable().default(null) })).max(20).default([]),
  temperature_c: z.number().min(-50).max(150).nullable().default(null),
  via_plating_um: z.number().positive().max(500).nullable().default(null),
  mesh_step_mm: z.number().min(0.005).max(5).nullable().default(null),
});
server.registerTool("get_dc_analysis_conditions", {
  description: "Read saved PCB DC cases, current design revision/fingerprint and live physical pad keys with resolved path/pin/side/rectangle. Use these exact pad keys, never infer a terminal from refdes proximity. Conditions are in the project, checkpoints and ZIP. No design mutation.",
  inputSchema: z.object({ project_id: nonEmptyId }),
}, tool(async ({ project_id }) => ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/board/dc-analysis`))));
server.registerTool("set_dc_analysis_conditions", {
  description: "Save the complete list of DC boundary-condition cases, with expected_revision from get_dc_analysis_conditions. Does not change copper; undoable and durable. Each case has one fixed-voltage physical source pad and multiple constant-current loads to an ideal external return. Enter copper thickness per used layer, fixed temperature, coarse mesh step, and through-barrel plating/layer z when used. Null conditions stay unverified; no hidden material/thickness defaults.",
  inputSchema: z.object({ project_id: nonEmptyId, expected_revision: nonEmptyId, cases: z.array(dcCaseSchema).max(32) }),
}, tool(async ({ project_id, expected_revision, cases }) => ok(await put(`/api/v1/projects/${encodeURIComponent(project_id)}/board/dc-analysis`, { expected_revision, cases }))));
server.registerTool("analyze_dc_distribution", {
  description: "Queue DC current/voltage-drop analysis of a saved case on the user's connected PC runner. Returns a job id and queued/running/succeeded status, not an inline field report. Poll get_analysis_result for completion and use show_analysis_result to display it. Uses an immutable board snapshot and the same cut-cell resistance solver; does not change copper or approve manufacture. Missing PC connection leaves the job queued. include_field is retained for compatibility; retrieve fields from the completed job.",
  inputSchema: z.object({ project_id: nonEmptyId, case_id: nonEmptyId, include_field: z.boolean().default(false) }),
}, tool(async ({ project_id, case_id, include_field }) => {
  const report = await post<{ result?: { cells?: unknown[]; [key: string]: unknown }; [key: string]: unknown }>(`/api/v1/projects/${encodeURIComponent(project_id)}/board/dc-analysis/${encodeURIComponent(case_id)}/analyze`);
  if (!include_field && report.result?.cells) { report.result.cell_count = report.result.cells.length; delete report.result.cells; }
  return ok(report);
}));

// ── schematic circuit simulation (SPICE) ───────────────────────────
const simWaveformSchema = z.discriminatedUnion("shape", [
  z.object({ shape: z.literal("dc"), value: z.number() }),
  z.object({ shape: z.literal("pulse"), initial: z.number(), pulsed: z.number(), delay_s: z.number().min(0), rise_s: z.number().positive(), fall_s: z.number().positive(), width_s: z.number().min(0), period_s: z.number().positive() }),
  z.object({ shape: z.literal("sine"), offset: z.number(), amplitude: z.number(), frequency_hz: z.number().positive(), delay_s: z.number().min(0).default(0) }),
  z.object({ shape: z.literal("pwl"), points: z.array(z.tuple([z.number().min(0), z.number()])).min(1).max(10000) }),
]);
const simSettingsSchema = z.object({
  ground_net: nonEmptyId.default("GND"),
  sources: z.array(z.object({
    id: nonEmptyId,
    name: nonEmptyId,
    kind: z.enum(["voltage", "current"]),
    positive_net: nonEmptyId,
    negative_net: nonEmptyId.nullable().optional().describe("Omit/null for the ground net"),
    waveform: simWaveformSchema,
    ac_magnitude: z.number().nullable().optional(),
  })).max(64).default([]),
  components: z.record(z.string(), z.object({
    exclude: z.boolean().optional(),
    model: nonEmptyId.nullable().optional(),
    value: z.string().nullable().optional(),
  })).optional().describe("Per-occurrence overrides keyed by component path /top/(i/<instance>)*/c/<component>"),
  analysis: z.discriminatedUnion("kind", [
    z.object({ kind: z.literal("operating_point") }),
    z.object({ kind: z.literal("transient"), step_s: z.number().positive(), stop_s: z.number().positive(), start_s: z.number().min(0).default(0) }),
    z.object({ kind: z.literal("dc_sweep"), source_id: nonEmptyId, start: z.number(), stop: z.number(), step: z.number() }),
    z.object({ kind: z.literal("ac"), points_per_decade: z.number().int().min(1).max(1000), start_hz: z.number().positive(), stop_hz: z.number().positive() }),
  ]).default({ kind: "operating_point" }),
});
type SimulationView = { revision: string; saved: boolean; settings: unknown; nets: string[]; netlist: NetlistResult };
const simulationBase = (projectId: string) => `/api/v1/projects/${encodeURIComponent(projectId)}/simulation`;

server.registerTool("get_circuit_simulation", {
  description: "Read the schematic circuit-simulation setup: saved stimulus/analysis (defaults when none saved), revision for set_circuit_simulation, the schematic nets sources can drive, the SPICE model library, and the generated ngspice netlist with diagnostics. Stimulus is attached to nets (e.g. +5V–GND = 5 V), never placed as parts, so it cannot reach the board or BOM. Diagnostics with severity error block running; generic-model warnings mean results are not the real part's characteristics. ICs are excluded (pins open) for now. No design mutation.",
  inputSchema: z.object({ project_id: nonEmptyId }),
}, tool(async ({ project_id }) => ok(await get(simulationBase(project_id)))));

server.registerTool("set_circuit_simulation", {
  description: "Save the complete circuit-simulation setup (ground net, net-attached voltage/current sources with DC/pulse/sine/PWL waveforms, per-component exclude/model/value overrides, one analysis) with expected_revision from get_circuit_simulation. settings=null removes it. Changes no part, wire or copper; undoable and durable. Returns the new revision and the rebuilt netlist diagnostics.",
  inputSchema: z.object({ project_id: nonEmptyId, expected_revision: nonEmptyId, settings: simSettingsSchema.nullable() }),
}, tool(async ({ project_id, expected_revision, settings }) => ok(await put(simulationBase(project_id), { expected_revision, settings }))));

server.registerTool("run_circuit_simulation", {
  description: "Run the schematic circuit simulation with AIR-eda's circuit simulator (WebAssembly, the same engine as the web editor; SPICE device models and numerical controls, checked against ngspice) and return a summary in schematic terms. Uses the saved setup, or `settings` as an unsaved draft without saving it. Refuses when the netlist has error diagnostics (returned) or would exceed 200000 points. Operating point: every net voltage, resistor drop/current/power, transistor/diode currents and source supply currents. Transient/DC sweep/AC: per-trace min/max (with where), first/final value, and at most max_samples evenly spaced samples; AC traces are magnitude dB and phase. `nets` limits waveform traces to those nets or refdes. Always report generic-model warnings with the numbers: they are textbook models, not the real parts. Not a manufacturing check." +
    (options.simulateInEditor
      ? " The user's open AIR-eda web editor runs the simulation and returns the summary (computed_in). If no editor is open, open the project in the web editor and retry."
      : " Runs on this computer using the bundled WebAssembly simulator."),
  inputSchema: z.object({
    project_id: nonEmptyId,
    settings: simSettingsSchema.optional(),
    nets: z.array(nonEmptyId).max(64).optional(),
    max_samples: z.number().int().min(2).max(2000).default(50),
    timeout_s: z.number().int().min(1).max(300).default(60),
  }),
}, tool(async ({ project_id, settings, nets, max_samples, timeout_s }) => {
  const view = settings
    ? await post<SimulationView>(`${simulationBase(project_id)}/netlist`, { settings })
    : await get<SimulationView>(simulationBase(project_id));
  const analysis = ((settings ?? view.settings) as { analysis: Analysis }).analysis;
  const diagnostics = view.netlist.diagnostics;
  const blocking = diagnostics.filter((d) => d.severity === "error");
  if (!view.netlist.ok || blocking.length > 0) {
    return { content: [{ type: "text", text: JSON.stringify({ status: "blocked", revision: view.revision, errors: blocking, warnings: diagnostics.filter((d) => d.severity === "warning") }) }], isError: true };
  }
  const points = pointCount(analysis);
  if (!(points <= MCP_MAX_POINTS)) {
    throw new Error(`analysis would produce about ${Math.round(points)} points; MCP runs are limited to ${MCP_MAX_POINTS} (coarsen the step or shorten the span)`);
  }
  const started = Date.now();
  const netlist = runnableNetlist(view.netlist.netlist, analysis);
  const report = (computedIn: string, engineMessages: string[], result: unknown) => ok({
    status: "completed",
    computed_in: computedIn,
    revision: view.revision,
    saved_settings_used: !settings,
    elapsed_ms: Date.now() - started,
    warnings: diagnostics.filter((d) => d.severity === "warning"),
    models_used: view.netlist.models_used,
    engine_messages: engineMessages.slice(-10),
    result,
  });
  if (options.simulateInEditor) {
    const done = await options.simulateInEditor(project_id, {
      netlist,
      netlist_info: { nodes: view.netlist.nodes, elements: view.netlist.elements },
      analysis,
      nets,
      max_samples,
      timeout_s,
    });
    return report("web editor", done.engine_messages ?? [], done.summary);
  }
  const run = await runNetlist(netlist, timeout_s * 1000);
  return report("local MCP server", run.errors, summarize(run.result, view.netlist, analysis, { maxSamples: max_samples, nets }));
}));

server.registerTool(
  "get_power_paths",
  {
    description:
      "Evaluate every recorded power path: per net the IPC-2221 width needed at the path current and temperature " +
      "rise, every narrower segment (neck) with what it carries, each segment's DC drop and a series upper bound, " +
      "via barrel current and how many vias one layer change needs, pours that carry current this estimate cannot " +
      "see, and whether each shunt sense net ends on the shunt's own pad. status is pass | fail | unverified; " +
      "missing conditions are listed. It is an estimate, not a thermal simulation — and an empty list of paths " +
      "is not evidence that the board carries its current.",
    inputSchema: z.object({ project_id: nonEmptyId }),
  },
  tool(async ({ project_id }) =>
    ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/board/power-paths`)),
  ),
);

server.registerTool(
  "remove_board_part",
  {
    description:
      "Remove a placed footprint from the board (schematic is untouched), then re-validate.",
    inputSchema: z.object({ project_id: z.string(), part_id: z.string() }),
  },
  tool(async ({ project_id, part_id }) => {
    return applyAndValidate(project_id, [{ op: "remove_board_part", part_id }], `Remove ${part_id}`);
  }),
);

server.registerTool(
  "add_trace",
  {
    description:
      "Add a copper track (or graphic) segment to the board. Copper layers: 'front_copper'/'back_copper'. " +
      "Set net_name for copper tracks. Then re-validate.",
    inputSchema: z.object({
      project_id: z.string(),
      layer: z.string().default("front_copper"),
      x1: z.number(),
      y1: z.number(),
      x2: z.number(),
      y2: z.number(),
      width: z.number().default(2.4),
      net_name: z.string().optional(),
      trace_id: z.string().optional(),
    }),
  },
  tool(async ({ project_id, layer, x1, y1, x2, y2, width, net_name, trace_id }) => {
    const id = trace_id ?? `trace-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    return applyAndValidate(
      project_id,
      [{ op: "add_trace", trace: { id, layer, width, net_name, x1, y1, x2, y2 } }],
      net_name ? `Route ${net_name}` : "Add segment",
    );
  }),
);

server.registerTool(
  "add_via",
  {
    description:
      "Add a layer-transition via at (x,y). diameter is the annular ring; drill must be smaller. " +
      "For a connecting via, net_name is required and must match the routed copper. Then re-validate.",
    inputSchema: z.object({
      project_id: z.string(),
      x: z.number(),
      y: z.number(),
      diameter: z.number().default(12),
      drill: z.number().default(5),
      net_name: z.string().optional(),
      via_id: z.string().optional(),
    }),
  },
  tool(async ({ project_id, x, y, diameter, drill, net_name, via_id }) => {
    const id = via_id ?? `via-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    return applyAndValidate(
      project_id,
      [{ op: "add_via", via: { id, x, y, diameter, drill, net_name } }],
      net_name ? `Add ${net_name} via` : "Add via",
    );
  }),
);

server.registerTool(
  "sync_board_from_schematic",
  {
    description:
      "Reconcile PCB parts with the current schematic on the server. Existing matching " +
      "parts keep their placement, orientation, and board side; new schematic parts are " +
      "placed at their server-owned schematic positions. strategy 'replace' (default) also " +
      "removes board parts no longer implied by the schematic and copper ending on them; " +
      "'merge' keeps those orphaned board parts. Set apply=false to preview the result " +
      "without changing the project. Returns changed part records and counts by default; include_board=true opts into all copper geometry.",
    inputSchema: z.object({
      project_id: z.string(),
      strategy: z
        .enum(["replace", "merge"])
        .default("replace")
        .describe("replace removes parts absent from the schematic; merge keeps them"),
      apply: z
        .boolean()
        .default(true)
        .describe("False returns the server reconciliation without persisting it"),
      include_board: z.boolean().default(false).describe("Return the full board geometry; normally changed parts and counts suffice"),
    }),
  },
  tool(async ({ project_id, strategy, apply, include_board }) => {
    type SyncPart = Record<string, unknown> & { id: string };
    type SyncBoard = { parts?: SyncPart[]; traces?: unknown[]; vias?: unknown[]; zones?: unknown[] };
    const before = await get<{ board: SyncBoard }>(`/api/v1/projects/${encodeURIComponent(project_id)}`);
    const result = await post(
      `/api/v1/projects/${encodeURIComponent(project_id)}/board/sync-from-schematic`,
      { strategy, apply },
    ) as {
      added: number;
      kept: number;
      removed: number;
      traces_pruned: number;
      applied: boolean;
      board: SyncBoard;
    };
    const validation = apply
      ? await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
        `/api/v1/projects/${encodeURIComponent(project_id)}/validation`,
      )
      : undefined;
    return ok({
      added: result.added,
      kept: result.kept,
      removed: result.removed,
      traces_pruned: result.traces_pruned,
      applied: result.applied,
      changed_parts: (result.board.parts ?? []).filter(part => {
        const old = before.board.parts?.find(p => p.id === part.id);
        return !old || Object.keys(part).some(key => part[key] !== old[key])
          || Object.keys(old).some(key => !(key in part));
      }),
      removed_part_ids: (before.board.parts ?? []).filter(p => !result.board.parts?.some(q => p.id === q.id)).map(p => p.id),
      board_counts: { parts: result.board.parts?.length ?? 0, traces: result.board.traces?.length ?? 0, vias: result.board.vias?.length ?? 0, zones: result.board.zones?.length ?? 0 },
      ...(include_board ? { board: result.board } : {}),
      validation: validation ? summarizeValidation(validation.report) : undefined,
    });
  }),
);

server.registerTool(
  "set_board_layer_count",
  {
    description:
      "Set the board stackup copper-layer count (2..20) through a ChangeSet. Set this before applying a manufacturing preset so routing and manufacturing checks use the same stackup.",
    inputSchema: z.object({ project_id: z.string(), layer_count: z.number().int().min(2).max(20) }),
  },
  tool(async ({ project_id, layer_count }) =>
    applyAndValidate(
      project_id,
      [{ op: "set_board_layer_count", layer_count }],
      `Set board stackup to ${layer_count} layers`,
    ),
  ),
);

server.registerTool(
  "set_net_setting",
  {
    description:
      "Set per-net routing overrides (trace width / via size). Upserts by net_name. Then re-validate.",
    inputSchema: z.object({
      project_id: z.string(),
      net_name: z.string(),
      trace_width: z.number().optional(),
      via_diameter: z.number().optional(),
      via_drill: z.number().optional(),
    }),
  },
  tool(async ({ project_id, net_name, trace_width, via_diameter, via_drill }) => {
    return applyAndValidate(
      project_id,
      [{ op: "set_net_setting", setting: { net_name, trace_width, via_diameter, via_drill } }],
      `Net class for ${net_name}`,
    );
  }),
);

server.registerTool(
  "auto_route",
  {
    description:
      "Auto-route the board: for each net, generate copper tracks connecting its pads, computed from " +
      "footprint geometry. For one supply rail on a fixed placement, preview_pour_island_stitches with supply_net reserves return paths before routing. Requires placed parts with resolvable footprints — " +
      "KiCad 'Library:Name' refs work best. mode 'astar' (default) is a rip-up & retry, negotiated-" +
      "congestion router: it routes connections on a shared N-layer grid (layer_count, default 2, up " +
      "to 20 — F.Cu/In1..In(n-2).Cu/B.Cu), using the saved profile for through or HDI transitions, " +
      "and only commits a track when it crosses no other net — when congested it rips up and re-routes " +
      "blockers. Fine-pitch escapes automatically try cardinal directions, endpoint neck-downs, and " +
      "via-in-pad escapes subject to geometry and process checks. Connections it cannot resolve are left " +
      "UNROUTED and reported in astar_fallbacks plus unrouted_connections (net/from/to; never drawn as " +
      "a shorting straight line). mode 'direct' = naive straight tracks (crosses pads/nets — avoid). " +
      "Nets carried by a copper pour (add_pour) are connected by that plane and are skipped " +
      "automatically (unless you name them in `nets`); a pad on a poured net that sits on the opposite " +
      "copper layer from its plane (e.g. a front SMD ground pad over a back ground plane) is stitched " +
      "to the plane with a via automatically. Replaces tracks/vias for the routed nets. Returns " +
      "traces_created, vias_created, wirelength, remaining_shorts, astar_fallbacks (unrouted) — then " +
      "run_validation and check endpoint completion. Start with max_iterations=1; increase only after " +
      "inspecting failed endpoints. Set run_async=true and poll get_route_progress for longer runs.",
    inputSchema: z.object({
      project_id: z.string(),
      nets: z
        .array(z.string())
        .optional()
        .describe("Restrict to these net names; omit to route every net"),
      layer: z
        .string()
        .default("front_copper")
        .describe("Primary copper layer for the generated tracks ('front_copper' | 'inN_copper' | 'back_copper')"),
      mode: z
        .enum(["direct", "astar"])
        .default("astar")
        .describe("'astar' (default) = obstacle-avoiding grid router; 'direct' = naive straight tracks (crosses pads/nets — avoid)"),
      multi_layer: z
        .boolean()
        .default(true)
        .describe("astar only: fall back to other layers with vias instead of a crossing (default on)"),
      optimize: z
        .boolean()
        .default(true)
        .describe("astar only: iterate net orderings and keep the lowest-cost (fewest shorts) board"),
      max_iterations: z
        .number()
        .int()
        .min(1)
        .max(8)
        .default(1)
        .describe("Routing orderings to evaluate (1..8); one first pass avoids expensive blind retries"),
      run_async: z.boolean().default(false).describe("Return immediately; poll get_route_progress, then validate the completed board"),
      layer_count: z
        .number()
        .int()
        .min(2)
        .max(20)
        .optional()
        .describe("Copper layers in the stackup (2..20). Defaults to the board's layer_count (2)."),
      length_targets: z
        .record(z.string(), z.number())
        .optional()
        .describe(
          "Length-specified routing: net name -> target length in canvas units (10 = 1 mm). " +
            "Each listed net is routed so its total copper length reaches the target (distributed " +
            "across its connections), detouring through open space where the shortest path is too " +
            "short. Nets without a target route normally. Use for DRAM/high-speed buses.",
        ),
    }),
  },
  tool(async ({ project_id, nets, layer, mode, multi_layer, optimize, max_iterations, layer_count, length_targets, run_async }) => {
    const result = await post(`/api/v1/projects/${encodeURIComponent(project_id)}/autoroute`, {
      nets,
      layer,
      mode,
      multi_layer,
      optimize,
      max_iterations,
      layer_count,
      length_targets,
      run_async,
    });
    return ok(result);
  }),
);

server.registerTool(
  "get_route_progress",
  {
    description:
      "Read auto-route progress counters without streaming partial copper. Completion is not a DRC/connectivity pass; inspect get_board_routing_summary and run_board_design_check after running=false.",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => {
    const { partial_traces, partial_vias, ...progress } = await get<Record<string, unknown>>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/autoroute/progress`,
    );
    return ok(progress);
  }),
);

server.registerTool(
  "fix_shorts",
  {
    description:
      "Targeted repair after auto_route: find every net involved in a copper short, rip them ALL up, " +
      "and re-route just that conflict cluster jointly (other nets stay fixed) with the optimiser. " +
      "Smarter than ripping up one net (which can box itself in). Keeps the result only if the short " +
      "count drops, else reverts. Returns { before_shorts, after_shorts, rerouted_nets, applied }. " +
      "Run repeatedly; if it stops improving, fix the rest by hand (add_trace/add_via) or re-place.",
    inputSchema: z.object({
      project_id: z.string(),
      max_iterations: z
        .number()
        .int()
        .min(1)
        .max(200)
        .default(40)
        .describe("Optimiser passes for the cluster re-route"),
    }),
  },
  tool(async ({ project_id, max_iterations }) => {
    return ok(
      await post(`/api/v1/projects/${encodeURIComponent(project_id)}/fix-shorts`, {
        max_iterations,
      }),
    );
  }),
);

server.registerTool(
  "get_board_routing_summary",
  {
    description:
      "Get server-derived PCB routing data: all nets, each net's copper length in canvas units " +
      "(10 = 1 mm), and detected differential-pair candidates. Use this instead of summing " +
      "tracks or inferring pair names locally.",
    inputSchema: z.object({
      project_id: z.string(),
    }),
  },
  tool(async ({ project_id }) =>
    ok(await get(`/api/v1/projects/${encodeURIComponent(project_id)}/board/routing-summary`)),
  ),
);

server.registerTool(
  "preview_length_smoothing",
  {
    description: "Preview length-preserving fillets on tuned nets. Set bezier=true to regenerate complete approaches on unbranched single-layer routes with a semicircular interactive meander, using cubic curves encoded as tangent arcs. Does not write copper. Use inspect_length_tuning first. Review new issues, endpoint connectivity and pair metrics before apply_board_candidate. A null candidate means no accepted change.",
    inputSchema: z.object({ project_id: nonEmptyId, nets: z.array(nonEmptyId).min(1), bezier: z.boolean().optional() }),
  },
  tool(async ({project_id, nets, bezier}) => ok(
    await post(`/api/v1/projects/${encodeURIComponent(project_id)}/autoroute/smooth-tuning-preview`, {nets, bezier}),
  )),
);

server.registerTool(
  "inspect_length_tuning",
  {
    description: "Read-only audit of saved AIR-EDA length tuning. Count native arcs and tangent breaks over 2 degrees within lm-/lt- chains, with examples. Run before and after match_lengths. An empty result means no recognized tuning, not a pass.",
    inputSchema: z.object({ project_id: z.string(), nets: z.array(z.string()).optional() }),
  },
  tool(async ({ project_id, nets }) => ok(inspectTuning(
    await get(`/api/v1/projects/${encodeURIComponent(project_id)}`), nets,
  ))),
);

server.registerTool(
  "match_lengths",
  {
    description:
      "Equal-length (length-matching) routing for high-speed nets such as a DRAM bus. Measures each " +
      "net's routed copper length and inserts tangent circular-arc meanders on open straight runs " +
      "of the short nets until they reach the group target within tolerance. The target defaults to " +
      "the longest routed net in the group; every serpentine is verified against a clearance grid " +
      "(pads, vias, other nets' copper, board edge) so a match never creates a short. Nets in a " +
      "congested channel that have no room are left short and reported (run this after routing, and " +
      "route buses through inner layers for room). Returns { target, tolerance, nets_matched, " +
      "traces_added, results: [{net, before, after, traces_added, target}] }. Check inspect_length_tuning for residual corners and verify actual length error, then run_validation.",
    inputSchema: z.object({
      project_id: z.string(),
      nets: z
        .array(z.string())
        .optional()
        .describe("Restrict matching to these net names; omit to match every routed net"),
      target: z
        .number()
        .optional()
        .describe("Target length in canvas units (10 = 1 mm); defaults to the longest routed net"),
      tolerance: z
        .number()
        .optional()
        .describe("Length tolerance in canvas units; default 5 (0.5 mm)"),
      layer_count: z
        .number()
        .int()
        .min(2)
        .max(20)
        .optional()
        .describe("Copper layers in the stackup (2..20). Defaults to the board's layer_count."),
    }),
  },
  tool(async ({ project_id, nets, target, tolerance, layer_count }) => {
    return ok(
      await post(`/api/v1/projects/${encodeURIComponent(project_id)}/autoroute/match-lengths`, {
        nets,
        target,
        tolerance,
        layer_count,
      }),
    );
  }),
);

server.registerTool(
  "add_pour",
  {
    description:
      "Add a copper pour (filled plane) tied to a net — typically GND on in1_copper or 3V3 on in2_copper. " +
      "Uses the full board outline as the default boundary, or a custom polygon outline when supplied. Full-board pours remove that net's redundant same-layer tracks; custom outlines retain existing same-net traces. " +
      "the poured layer. Supports any copper layer: front_copper, back_copper, in1_copper … in18_copper. " +
      "Set the board outline first (set_board_outline). Returns pour details + validation.",
    inputSchema: z.object({
      project_id: z.string(),
      net: z.string().describe("Net to pour, e.g. 'GND', '3V3'"),
      layer: z
        .string()
        .default("back_copper")
        .describe("Copper layer: 'front_copper', 'back_copper', 'in1_copper', 'in2_copper', …"),
      clearance: z
        .number()
        .default(2.5)
        .describe("Gap to foreign copper / board edge (canvas units, 10 = 1 mm)"),
      thermal_relief: z
        .boolean()
        .default(true)
        .describe("Connect same-net pads/vias with spokes instead of a solid flood"),
      spoke_width: z.number().default(2.5).describe("Thermal spoke width (canvas units)"),
      edge_clearance: z
        .number()
        .default(2.5)
        .describe("Gap between the pour and the board edge (canvas units)"),
      outline: z
        .array(z.object({ x: z.number(), y: z.number() }).strict())
        .min(3)
        .optional()
        .describe("Optional custom pour-boundary polygon; omit to use the full board outline"),
    }),
  },
  tool(async ({ project_id, net, layer, clearance, thermal_relief, spoke_width, edge_clearance, outline }) => {
    const result = (await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/pour`, {
      net,
      layer,
      clearance,
      thermal_relief,
      spoke_width,
      edge_clearance,
      outline,
    })) as { net: string; layer: string; vertices: number; removed_traces: number };
    const validation = await get<{ report: Parameters<typeof summarizeValidation>[0] }>(
      `/api/v1/projects/${encodeURIComponent(project_id)}/validation`,
    );
    // Return compact: pour details + validation, not full project
    return ok({
      net: result.net,
      layer: result.layer,
      vertices: result.vertices,
      removed_traces: result.removed_traces,
      validation: summarizeValidation(validation.report),
    });
  }),
);

server.registerTool(
  "preview_pour_island_stitches",
  {
    description: "Preview through-vias and short pad escapes joining disconnected filled copper on different layers. Native pours are checked for return paths wide enough to survive refill. Inspect skipped for pad groups that still need a route. Pass supply_net to search a power route on the fixed placement, reserving returns into the selected reference planes first. Pass ordered manual part moves and copper edits as extra_operations to plan stitches at the resulting pad positions. Review the combined preview and affected-net connectivity before using apply_board_candidate with preview.candidate_id.",
    inputSchema: z.object({
      project_id: z.string(),
      zone_ids: z.array(nonEmptyId).min(1),
      supply_net: nonEmptyId.optional(),
      search_inner_transitions: z.boolean().optional().describe("With supply_net, also search paths that change layers along an inner-layer run. Compare the refilled rail cost and reference coverage against the default preview."),
      extra_operations: z.array(z.union([stitchCopperOperationSchema, movePartOperationSchema])).optional(),
    }),
  },
  tool(async ({ project_id, zone_ids, supply_net, search_inner_transitions, extra_operations }) => ok(await post(
    `/api/v1/projects/${encodeURIComponent(project_id)}/board/pour/island-stitch-preview`,
    { zone_ids, supply_net, search_inner_transitions, extra_operations },
  ))),
);

server.registerTool(
  "stitch_pour_vias",
  {
    description:
      "Plan or apply through-vias that stitch SMD pads to copper pours. zone_ids order sets plane priority. Optional extra_operations can atomically add/remove a zone or replace a reviewed greedy stitch; planning runs on that cloned intermediate state. Default apply=false returns the exact combined changeset and advisory preview; apply=true applies directly regardless of DRC preview status.",
    inputSchema: z.object({
      project_id: z.string(),
      zone_ids: z.array(z.string().min(1)).optional().describe("Optional unique pour zone IDs in planning-priority order; omit for all eligible zones in stable ID order"),
      omit_generated_ids: z.array(nonEmptyId).optional().describe("Exact add-trace/add-via IDs from a prior dry-run to omit when extra_operations provide a reviewed replacement"),
      extra_operations: z.array(stitchCopperOperationSchema).optional().describe("Optional ordered add/remove trace/via/zone operations applied to a planning clone, then previewed and committed atomically with generated stitches"),
      apply: z.boolean().default(false),
    }),
  },
  tool(async ({ project_id, zone_ids, omit_generated_ids, extra_operations, apply }) => ok(await post(
    `/api/v1/projects/${encodeURIComponent(project_id)}/board/pour/stitch`,
    { zone_ids, omit_generated_ids, extra_operations, apply },
  ))),
);

server.registerTool(
  "remove_pour",
  {
    description:
      "Remove a copper pour by net (optionally narrowed to one layer). Does not restore the tracks the " +
      "pour replaced — re-route those. Returns { removed, project }.",
    inputSchema: z.object({
      project_id: z.string(),
      net: z.string().describe("Net whose pour to remove, e.g. 'GND'"),
      layer: z
        .string()
        .optional()
        .describe("Restrict to one copper layer (front_copper, back_copper, in1_copper …); omit to remove the net's pour on all layers"),
    }),
  },
  tool(async ({ project_id, net, layer }) => {
    return ok(
      await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/pour/remove`, {
        net,
        layer,
      }),
    );
  }),
);

// ── Differential-pair constraints and atomic paired routing ────────

server.registerTool(
  "list_diff_pair_constraints",
  {
    description:
      "List the saved differential-pair constraints for a board. Dimensions and skew are canvas " +
      "units (10 = 1 mm); target impedance is ohms.",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => ok(await get(
    `/api/v1/projects/${encodeURIComponent(project_id)}/board/diff-pairs`,
  ))),
);

server.registerTool(
  "set_diff_pair_constraint",
  {
    description:
      "Create or update a differential-pair constraint. spacing, max_skew and length_tolerance are " +
      "canvas units (10 = 1 mm). Set the target from the approved fabrication stackup; this records " +
      "a constraint but does not itself establish impedance.",
    inputSchema: z.object({
      project_id: z.string(),
      constraint: z.object({
        id: z.string().min(1),
        plus_net: z.string().min(1),
        minus_net: z.string().min(1),
        target_impedance_ohms: z.number().positive(),
        spacing: z.number().positive().describe("Edge-to-edge spacing in canvas units (10 = 1 mm)"),
        max_skew: z.number().nonnegative().describe("Maximum permitted pair skew in canvas units (10 = 1 mm)"),
        length_tolerance: z.number().nonnegative().describe("Allowed pair length tolerance in canvas units (10 = 1 mm)"),
        reference_layer: z.string().min(1).optional().describe("Continuous reference plane/layer name"),
      }).strict(),
    }),
  },
  tool(async ({ project_id, constraint }) => ok(await post(
    `/api/v1/projects/${encodeURIComponent(project_id)}/board/diff-pairs`, { constraint },
  ))),
);

server.registerTool(
  "remove_diff_pair_constraint",
  {
    description:
      "Remove one saved differential-pair constraint. This does not delete its already-routed traces.",
    inputSchema: z.object({ project_id: z.string(), constraint_id: z.string().min(1) }),
  },
  tool(async ({ project_id, constraint_id }) => ok(await del(
    `/api/v1/projects/${encodeURIComponent(project_id)}/board/diff-pairs/${encodeURIComponent(constraint_id)}`,
  ))),
);

server.registerTool(
  "preview_diff_pair_route",
  {
    description:
      "Required before applying a differential-pair route: dry-run the exact route_diff_pair request on a clone. Selective pair-trace removals, plain or per-branch layered copper, and member vias are one atomic preview. State is unchanged; response includes the changeset ID, removed/added trace IDs, via IDs, metrics, and board-preview delta.",
    inputSchema: z.object({
      project_id: z.string(),
      constraint_id: z.string().min(1),
      centerline: z.array(z.object({ x: z.number(), y: z.number() }).strict()).describe(
        "Use 2+ points for offset routing, or [] to add explicit plain and/or layered branches for both members (requires replace_existing=false)",
      ),
      plus_branches: z.array(z.array(z.object({ x: z.number(), y: z.number() }).strict()).min(2)).default([]),
      minus_branches: z.array(z.array(z.object({ x: z.number(), y: z.number() }).strict()).min(2)).default([]),
      plus_layered_branches: z.array(z.object({ layer: z.string().min(1), points: z.array(z.object({ x: z.number(), y: z.number() }).strict()).min(2) }).strict()).default([]),
      minus_layered_branches: z.array(z.object({ layer: z.string().min(1), points: z.array(z.object({ x: z.number(), y: z.number() }).strict()).min(2) }).strict()).default([]),
      plus_vias: z.array(z.object({ x: z.number(), y: z.number(), diameter: z.number().positive(), drill: z.number().positive() }).strict()).default([]),
      minus_vias: z.array(z.object({ x: z.number(), y: z.number(), diameter: z.number().positive(), drill: z.number().positive() }).strict()).default([]),
      layer: z.string().min(1).describe("Copper layer, e.g. front_copper or back_copper"),
      width: z.number().positive().describe("Trace width in canvas units (10 = 1 mm)"),
      replace_existing: z.boolean().default(false),
      remove_trace_ids: z.array(nonEmptyId).default([]).describe("Selectively remove existing traces on this pair; cannot combine with replace_existing"),
      remove_via_ids: z.array(nonEmptyId).default([]).describe("Selectively remove existing vias on this pair; cannot combine with replace_existing"),
      pre_operations: z.array(z.record(z.string(), z.unknown())).default([]).describe("Bounded placement/footprint and non-pair copper operations before the paired route"),
      post_operations: z.array(z.record(z.string(), z.unknown())).default([]).describe("Bounded scalar/legend and unchanged-pin part/sourcing operations after the paired route"),
      candidate_id: z.string().optional().describe("Optional atomic preview candidate_id; when omitted, compound route applies directly"),
    }),
  },
  tool(async ({ project_id, constraint_id, pre_operations, post_operations, candidate_id, ...route }) => {
    if (pre_operations.length || post_operations.length || candidate_id) return ok(await post(
      `/api/v1/projects/${encodeURIComponent(project_id)}/board/diff-pairs/${encodeURIComponent(constraint_id)}/route-atomic-preview`,
      { route, pre_operations, post_operations, candidate_id },
    ));
    return ok(await previewDiffPairRoute(project_id, constraint_id, route));
  }),
);

server.registerTool(
  "route_diff_pair",
  {
    description:
      "Route both members atomically and return its changeset/trace/via IDs. A nonempty centerline is offset using the saved constraint; an empty " +
      "centerline with replace_existing=false extends both existing members using plain and/or per-branch layered copper plus member vias. " +
      "remove_trace_ids/remove_via_ids can retract only unique existing copper on this constraint and cannot be combined with replace_existing. " +
      "In branch-only mode, reported lengths and skew cover only newly authored branch copper and do not subtract selective removals, so use the routing summary " +
      "for whole-net lengths. Coordinates, width, spacing and lengths are canvas units (10 = 1 mm). Use " +
      "only after the manufacturing stackup and impedance geometry have been confirmed; review the " +
      "result and board design check before fabrication.",
    inputSchema: z.object({
      project_id: z.string(),
      constraint_id: z.string().min(1),
      centerline: z.array(z.object({ x: z.number(), y: z.number() }).strict()).describe(
        "Use 2+ points for offset routing, or [] to add explicit plain and/or layered branches for both members (requires replace_existing=false)",
      ),
      plus_branches: z.array(z.array(z.object({ x: z.number(), y: z.number() }).strict()).min(2)).default([]),
      minus_branches: z.array(z.array(z.object({ x: z.number(), y: z.number() }).strict()).min(2)).default([]),
      plus_layered_branches: z.array(z.object({ layer: z.string().min(1), points: z.array(z.object({ x: z.number(), y: z.number() }).strict()).min(2) }).strict()).default([]),
      minus_layered_branches: z.array(z.object({ layer: z.string().min(1), points: z.array(z.object({ x: z.number(), y: z.number() }).strict()).min(2) }).strict()).default([]),
      plus_vias: z.array(z.object({ x: z.number(), y: z.number(), diameter: z.number().positive(), drill: z.number().positive() }).strict()).default([]),
      minus_vias: z.array(z.object({ x: z.number(), y: z.number(), diameter: z.number().positive(), drill: z.number().positive() }).strict()).default([]),
      layer: z.string().min(1).describe("Copper layer, e.g. front_copper or back_copper"),
      width: z.number().positive().describe("Trace width in canvas units (10 = 1 mm)"),
      replace_existing: z.boolean().default(false).describe("Remove both member nets' existing traces before routing"),
      remove_trace_ids: z.array(nonEmptyId).default([]).describe("Selectively remove existing traces on this pair; cannot combine with replace_existing"),
      remove_via_ids: z.array(nonEmptyId).default([]).describe("Selectively remove existing vias on this pair; cannot combine with replace_existing"),
      pre_operations: z.array(z.record(z.string(), z.unknown())).default([]).describe("Bounded placement/footprint and non-pair copper operations before the paired route"),
      post_operations: z.array(z.record(z.string(), z.unknown())).default([]).describe("Bounded scalar/legend and unchanged-pin part/sourcing operations after the paired route"),
      candidate_id: z.string().optional().describe("Optional atomic preview candidate_id; when omitted, compound route applies directly"),
    }),
  },
  tool(async ({ project_id, constraint_id, pre_operations, post_operations, candidate_id, ...route }) => {
    if (pre_operations.length || post_operations.length || candidate_id) return ok(await post(
      `/api/v1/projects/${encodeURIComponent(project_id)}/board/diff-pairs/${encodeURIComponent(constraint_id)}/route-atomic`,
      { route, pre_operations, post_operations, candidate_id },
    ));
    return ok(await post(`/api/v1/projects/${encodeURIComponent(project_id)}/board/diff-pairs/${encodeURIComponent(constraint_id)}/route`, route));
  }),
);

// ════════════════════════════════════════════════════════════════════
//  Export tools (manufacturing / handoff deliverables)
// ════════════════════════════════════════════════════════════════════

server.registerTool(
  "export_bom",
  {
    description:
      "Export the bill of materials, grouping components by value + footprint. " +
      "format 'csv' returns CSV text; 'json' returns structured rows.",
    inputSchema: z.object({
      project_id: z.string(),
      format: z.enum(["csv", "json"]).default("csv"),
    }),
  },
  tool(async ({ project_id, format }) => {
    const result = await get(
      `/api/v1/projects/${encodeURIComponent(project_id)}/export/bom?format=${format}`,
    );
    return ok(result);
  }),
);

server.registerTool(
  "export_netlist",
  {
    description:
      "Export a readable text netlist: the component list plus every net with its " +
      "resolved pins (refdes.pin). Useful for handoff or review.",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => {
    const result = await get(`/api/v1/projects/${encodeURIComponent(project_id)}/export/netlist`);
    return ok(result);
  }),
);

server.registerTool(
  "export_placement",
  {
    description:
      "Export placed board parts as a deterministic centroid CSV. Returns { filename, content } " +
      "plus schema_version=2 and coordinate_system. Centres come from resolved footprint bodies; XY uses the exact Gerber origin, mm, Y up, common top view for both sides. " +
      "target='jlcpcb' emits JLCPCB CPL format with resolved zero-angle offsets and flattened designators; default 'generic' emits the review CSV.",
    inputSchema: z.object({
      project_id: z.string(),
      target: z.enum(["generic", "jlcpcb"]).optional().describe("Output convention: 'generic' (default) or 'jlcpcb'"),
      flatten_refdes: z.boolean().optional().describe("Flatten unique hierarchical refdes when target='jlcpcb' (default true)"),
    }),
  },
  tool(async ({ project_id, target, flatten_refdes }) => {
    const params = new URLSearchParams();
    if (target !== undefined) params.set("target", target);
    if (flatten_refdes !== undefined) params.set("flatten_refdes", String(flatten_refdes));
    const qs = params.toString();
    return ok(await get(
      `/api/v1/projects/${encodeURIComponent(project_id)}/export/placement${qs ? `?${qs}` : ""}`,
    ));
  }),
);

server.registerTool(
  "export_assembly",
  {
    description:
      "Export a deterministic assembly-review SVG with board outline, placed-part bounding boxes, " +
      "top/bottom identification, coordinate legend, and unique hierarchical reference chains. " +
      "This is review material and does not assert release eligibility.",
    inputSchema: z.object({ project_id: z.string() }),
  },
  tool(async ({ project_id }) => ok(await get(
    `/api/v1/projects/${encodeURIComponent(project_id)}/export/assembly`,
  ))),
);

server.registerTool(
  "export_gerber",
  {
    description:
      "Export fabrication files (RS-274X Gerber + Excellon drill) for the board. Emits one copper " +
      "Gerber per stackup layer (F_Cu.gtl / In1_Cu.g1 … / B_Cu.gbl), plus Edge.Cuts (.gm1), retained library silkscreens " +
      "(.gto/.gbo), solder masks (.gts/.gbs), solder paste stencils (.gtp/.gbp with windowpane thermal-pad segmentation), each with X2 FileFunction attributes so fabs detect every layer, " +
      "the via/PTH drill file, and an -NPTH.drl for non-plated holes (no copper). Pour clearances are clipped to their own pour. Through-hole pads and vias flash on every copper layer; " +
      "SMD pads on their own side. Round plated through-hole drills and cardinal oval slots are emitted; " +
      "missing or non-cardinal PTH drill metadata is rejected. Stored rectangular, circular, oval and roundrect pad shapes are retained on copper and mask. Pad rotation is approximated. When fabrication is " +
      "blocked with HTTP 422, returns a low-token blocker summary with error, issue_count, by_code, and one " +
      "representative issue per code instead of discarding the gate details. Copper also includes pad/via functions, net names and outer-layer component pins. " +
      "via_process explicitly marks all BoardVia drills as IPC-4761 VII; component/mounting holes remain open. For submission, include the generated requirements, inspection report and checksums. Disabled DFM and unresolved DFM warnings block output.",
    inputSchema: z.object({
      project_id: z.string(),
      via_process: z.enum(["epoxy_filled_capped"]).optional().describe("Explicit all-via epoxy-fill and copper-cap instruction; never applies to component or mounting holes"),
      preview: z.boolean().optional().describe("Return non-release visual-audit files with blockers even when fabrication is gated"),
      output_dir: z.string().min(1).optional().describe("Directory to write the generated Gerber, Excellon drill, and job files into"),
    }),
  },
  tool(async ({ project_id, preview, via_process, output_dir }) => {
    const files = output_dir ? localFiles() : undefined;
    let result: { files: Record<string, string>, submission_files?: Record<string, string>, release_eligible?: boolean, blocking_issues?: unknown[], via_process?: "epoxy_filled_capped" };
    const params = new URLSearchParams();
    if (preview) params.set("preview", "true");
    if (via_process) params.set("via_process", via_process);
    try {
      result = await get<{ files: Record<string, string> }>(
        `/api/v1/projects/${encodeURIComponent(project_id)}/export/gerber?${params}`,
      );
    } catch (error) {
      if (error instanceof ApiError && error.status === 422) {
        const body = error.body as { error?: unknown; issues?: unknown } | null;
        const issues = Array.isArray(body?.issues) ? body.issues : [];
        const byCode: Record<string, number> = {};
        const representatives = new Map<string, unknown>();
        for (const issue of issues) {
          const code = issue && typeof issue === "object" && "code" in issue && typeof issue.code === "string"
            ? issue.code
            : "API_ERROR";
          byCode[code] = (byCode[code] ?? 0) + 1;
          if (!representatives.has(code)) representatives.set(code, issue);
        }
        return ok({
          blocker: {
            error: body && typeof body.error === "string" ? body.error : error.message,
            issue_count: issues.length,
            by_code: byCode,
            issues: [...representatives.values()],
            issues_are_representative: true,
          },
        });
      }
      throw error;
    }
    if (!preview && result.release_eligible && result.submission_files) {
      result.files = { ...result.files, ...result.submission_files };
    }
    let writtenDir: string | undefined;
    if (output_dir && files) {
      const root = resolve(output_dir);
      for (const [name, content] of Object.entries(result.files)) {
        const targetPath = resolve(root, name);
        if (targetPath !== root && !targetPath.startsWith(root + sep)) {
          throw new Error(`refusing to write outside output_dir: ${name}`);
        }
        await files.mkdir(dirname(targetPath), { recursive: true });
        await files.writeFile(targetPath, content);
      }
      writtenDir = root;
    }
    // Keep the reply compact: list files with sizes rather than dumping every layer.
    const summary = Object.fromEntries(
      Object.entries(result.files).map(([name, content]) => [name, `${content.length} bytes`]),
    );
    const issues = result.blocking_issues ?? [];
    const byCode: Record<string, number> = {};
    for (const issue of issues) {
      const code = issue && typeof issue === "object" && "code" in issue && typeof issue.code === "string" ? issue.code : "API_ERROR";
      byCode[code] = (byCode[code] ?? 0) + 1;
    }
    return ok({
      files: summary,
      ...(writtenDir ? { output_dir: writtenDir } : {}),
      preview: !!preview,
      via_process: result.via_process,
      release_eligible: !preview && result.release_eligible === true,
      blocker_count: issues.length,
      blockers_by_code: byCode,
      note: writtenDir
        ? `Gerber files written to ${writtenDir}. via_process reports the effective instruction (explicit request or a matching design process).`
        : "Full contents available via the /export/gerber endpoint or by passing output_dir. via_process reports the effective instruction (explicit request or a matching design process). A request alone never clears DFM blockers.",
    });
  }),
);

return server;
}

// ── boot ────────────────────────────────────────────────────────────

async function main() {
  await (runtime as {startAgentSession?:(base:string)=>Promise<void>}).startAgentSession?.(API_BASE);
  const transport = new StdioServerTransport();
  await createServer().connect(transport);
  // stderr is safe for logs; stdout is reserved for the MCP protocol.
  console.error(`[air-eda mcp] connected. API base: ${API_BASE}`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main().catch((error) => {
  console.error(`[air-eda mcp] fatal: ${(error as Error).stack ?? error}`);
  process.exit(1);
});
