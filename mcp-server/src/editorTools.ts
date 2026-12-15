// The editor engines own geometry and persistence. Keep MCP previews bound to
// both their inputs and their revision; do not turn a changed request into a write.
import { createHash } from "node:crypto";
import type { McpServer } from "@modelcontextprotocol/server";
import { z } from "zod";
import { get, post } from "./apiClient.js";

const id = z.string().trim().min(1);
const coord = z.number().finite();
const point = z.tuple([coord, coord]);
const project = { project_id: id };
const review = {
  commit_token: id
    .optional()
    .describe("Omit to preview. To save, repeat identical inputs with the returned review_token."),
};
const units = " Board units: 10/mm, Y down. See skill://air-eda-editor-operations/SKILL.md.";
const base = (p: string) => "/api/v1/projects/" + encodeURIComponent(p);
const history = (p: string) => get<{ revision: string }>(base(p) + "/edit-history");
const sha = (value: unknown) => createHash("sha256").update(JSON.stringify(value)).digest("hex");
type Row = Record<string, unknown>;
type Result = { content: { type: "text"; text: string }[]; isError?: boolean };

function register<S extends z.ZodRawShape>(
  server: McpServer,
  name: string,
  description: string,
  fields: S,
  run: (input: z.output<z.ZodObject<S>>) => Promise<unknown>,
) {
  const inputSchema = z.object(fields).strict();
  server.registerTool(name, { description, inputSchema }, async (args: unknown): Promise<Result> => {
    try {
      const data = await run(inputSchema.parse(args));
      return { content: [{ type: "text", text: JSON.stringify(data) }] };
    } catch (e) {
      return {
        isError: true,
        content: [{ type: "text", text: "Error: " + (e instanceof Error ? e.message : String(e)) }],
      };
    }
  });
}

type BoardResult = Row & { board?: { zones?: Array<{ id: string }>; unfilled_zones?: Array<{ id: string }> } };
async function reviewed(
  p: string,
  path: string,
  body: unknown,
  token: string | undefined,
  mode: "pour" | "curve" | "tune",
  exactEndpoints?: [number, number, number, number],
) {
  const { revision } = await history(p);
  const review_token = sha([p, revision, path, body, exactEndpoints]);
  if (token && token !== review_token) throw Error("Request or project changed. Preview again.");
  const suffix = mode === "pour" ? "" : token ? "/commit" : mode === "tune" ? "/preview" : "";
  const query = new URLSearchParams({ expected_revision: revision });
  if (mode === "pour" && !token) query.set("preview_pour", "true");
  const { board, ...result } = await post<BoardResult>(base(p) + path + suffix + "?" + query, body);
  if (!token && (await history(p)).revision !== revision) throw Error("Project changed during preview. Retry.");
  if (mode === "curve" && !token && (!Array.isArray(result.segments) || !result.segments.length))
    throw Error("No clear curve. Adjust the handles, width or endpoints.");
  if (!token && exactEndpoints) {
    const point = z.object({ x: z.number(), y: z.number() });
    const { start, end } = z.object({ start: point, end: point }).parse(result);
    if ([start.x, start.y, end.x, end.y].some((v, i) => Math.abs(v - exactEndpoints[i]) > 1e-6))
      throw Error(`Endpoints snapped. Retry control_points with start=[${start.x},${start.y}] and end=[${end.x},${end.y}].`);
  }
  return {
    ...result,
    base_revision: revision,
    committed: !!token,
    ...(token ? {} : { review_token }),
    ...(mode === "pour" ? { filled_zones: board?.zones?.length, unfilled_zones: board?.unfilled_zones?.length } : {}),
  };
}

const source = z
  .object({
    component_id: z.string().default(""),
    component_path: id.optional(),
    pin: z.string().default(""),
    net_name: id,
    x: coord,
    y: coord,
    width: coord.positive(),
    tip_trace_id: id.optional(),
    start_via_id: id.optional(),
  })
  .strict();
const bus = { ...project, layer: id, sources: z.array(source).min(2).max(32) };
const candidate =
  " Returns preview.candidate_id for apply_board_candidate. Inspect the preview first. Run full board checks after applying.";
const pourScope = { ...project, ...review, zone_ids: z.array(id).min(1).optional(), all: z.boolean().optional() };
const handle = z.tuple([coord.min(0.05).max(0.95), coord.min(-1.5).max(1.5)]);

export function registerEditorTools(server: McpServer) {
  register(
    server,
    "get_edit_history",
    "Read live undo/redo heads, availability, changeset IDs and exact revision. Separate from saved versions.",
    project,
    ({ project_id }) => history(project_id),
  );
  for (const direction of ["undo", "redo"] as const) {
    register(
      server,
      direction + "_project_edit",
      "Move one " +
        direction +
        " step only if both revision and history head still match get_edit_history. Re-read before the next step.",
      { ...project, expected_revision: id, expected_changeset_id: id },
      ({ project_id, ...input }) => post(base(project_id) + "/edit-history", { direction, ...input }),
    );
  }
  register(
    server,
    "preview_neck_repair",
    "Preview native copper neck repairs. Supply all length-locked net names. Check process warnings and moves." +
      candidate,
    {
      ...project,
      max_via_travel_mm: coord.positive().default(0.08),
      length_locked_nets: z.array(id).default([]),
      include_details: z.boolean().default(false).describe("Return full changeset and issue lists. Can be large."),
    },
    async ({ project_id, include_details, ...input }) => {
      const plan = await post<{
        preview: Row & { new_issues?: Row[]; regression_issues?: Row[] };
        changeset: { operations: Row[] };
        skipped: unknown[];
        via_ids: string[];
        trace_ids: string[];
      }>(base(project_id) + "/board/pour/neck-repair-preview", input);
      if (include_details) return plan;
      const { new_issues = [], regression_issues = [], ...preview } = plan.preview;
      const counts = (items: Row[], key: string) => {
        const grouped = new Map<string, number>();
        for (const item of items) {
          const k = String(item[key]);
          grouped.set(k, (grouped.get(k) ?? 0) + 1);
        }
        return Object.fromEntries(grouped);
      };
      return {
        preview: {
          ...preview,
          new_by_code: counts(new_issues, "code"),
          regressions_by_code: counts(regression_issues, "code"),
        },
        operations: counts(plan.changeset.operations, "op"),
        trace_ids: plan.trace_ids,
        via_ids: plan.via_ids,
        skipped: plan.skipped,
        next_action: preview.safe_to_apply
          ? "Review geometry before applying"
          : "Do not auto-apply. Inspect include_details=true and review regressions.",
      };
    },
  );
  register(
    server,
    "cancel_autoroute",
    "Request cancellation of the active autorouter for this project. Check get_route_progress afterward.",
    project,
    ({ project_id }) => post(base(project_id) + "/autoroute/cancel", {}),
  );
  register(
    server,
    "update_pour",
    "Preview editing a native zone in place. Omitted properties are preserved. Imported KiCad fills cannot be edited." +
      units,
    {
      ...project,
      ...review,
      zone_id: id,
      outline: z.array(point).min(3).optional(),
      net: id.optional(),
      layer: id.optional(),
      clearance: coord.nonnegative().optional(),
      edge_clearance: coord.nonnegative().optional(),
      thermal_relief: z.boolean().optional(),
      spoke_width: coord.positive().optional(),
    },
    async ({ project_id, commit_token, ...input }) => {
      if (Object.keys(input).length < 2) throw Error("Supply a zone property to change.");
      return reviewed(project_id, "/board/pour/update", input, commit_token, "pour");
    },
  );
  for (const action of ["fill", "unfill"] as const) {
    register(
      server,
      action + "_pours",
      "Preview " +
        action +
        " of named native zones or explicitly all=true. Unfill preserves outlines. Recheck power and connectivity." +
        units,
      { ...pourScope, ...(action === "fill" ? { include_unfilled: z.boolean().optional() } : {}) },
      async ({ project_id, commit_token, all, ...input }) => {
        if (!!all === !!input.zone_ids) throw Error("Specify either zone_ids or all=true.");
        return reviewed(project_id, "/board/pour/" + action, input, commit_token, "pour");
      },
    );
  }
  register(
    server,
    "tune_trace_span",
    "Preview a meander on a straight or curved trace. Start is the click, end is the final cursor. target_mm=0 selects free drag. Positive targets are whole net lengths." +
      units,
    {
      ...project,
      ...review,
      trace_id: id,
      start: point,
      end: point,
      target_mm: coord.nonnegative().default(0),
      tolerance_mm: coord.nonnegative().default(0.5),
      min_amplitude_mm: coord.positive().default(0.1),
      max_amplitude_mm: coord.positive().default(1),
      spacing_mm: coord.positive().default(0.6),
      radius_percent: coord.positive().max(100).default(100),
    },
    ({ project_id, commit_token, trace_id, end: [x, y], target_mm, tolerance_mm, ...meander }) =>
      reviewed(
        project_id,
        "/autoroute/length-tune",
        { trace_id, x, y, target: target_mm * 10, tolerance: tolerance_mm * 10, meander },
        commit_token,
        "tune",
      ),
  );
  register(
    server,
    "route_bezier",
    "Preview cubic Bézier copper from a pad, via or continuation. Specify two absolute control_points or two handles [along,normal] as fractions of the chord. Positive normal goes down on a rightward chord." +
      units,
    {
      ...project,
      ...review,
      start: point,
      end: point,
      handles: z.tuple([handle, handle]).optional(),
      control_points: z
        .tuple([point, point])
        .optional()
        .describe("Alternative absolute cubic control points in board coordinates. Use the exact snapped endpoints."),
      requested_layer: id.optional(),
      width_override: coord.positive().optional(),
      source_anchor: z.object({ component_id: id, component_path: id.optional(), pin: id }).strict().optional(),
      start_via_id: id.optional(),
      continuation: z
        .object({ trace_id: id, endpoint: z.enum(["start", "end"]), via_id: id.optional() })
        .strict()
        .optional(),
    },
    async ({ project_id, commit_token, start: [x1, y1], end: [x2, y2], handles, control_points, ...input }) => {
      if (!!handles === !!control_points) throw Error("Choose handles or control_points.");
      if (control_points) {
        const dx = x2 - x1,
          dy = y2 - y1,
          denom = dx * dx + dy * dy;
        if (denom < 1e-12) throw Error("Coincident endpoints.");
        handles = z
          .tuple([handle, handle])
          .parse(
            control_points.map(([x, y]) => [
              ((x - x1) * dx + (y - y1) * dy) / denom,
              ((y - y1) * dx - (x - x1) * dy) / denom,
            ]),
          );
      }
      if (!handles) throw Error("Missing handles.");
      if (handles[0][0] > handles[1][0]) throw Error("Handles must be ordered along the chord.");
      if ([input.start_via_id, input.source_anchor, input.continuation].filter(Boolean).length > 1)
        throw Error("Specify only one start anchor.");
      return reviewed(
        project_id,
        "/board/interactive-route",
        { ...input, x1, y1, x2, y2, start_is_anchor: !!input.source_anchor, curve: { kind: "bezier", handles } },
        commit_token,
        "curve",
        control_points ? [x1, y1, x2, y2] : undefined,
      );
    },
  );
  register(
    server,
    "preview_connected_drag",
    "Preview the editor's connectivity-preserving drag of stored trace IDs, including arc and via-adjacent sections. Use drag_endpoint for one endpoint. Lightweight checks only." +
      candidate +
      units,
    {
      ...project,
      picked_id: id,
      trace_ids: z.array(id).min(1).max(512).optional(),
      grab: point,
      cursor: point,
      drag_endpoint: z.enum(["start", "end"]).optional(),
    },
    async ({
      project_id,
      picked_id,
      trace_ids,
      grab: [grab_x, grab_y],
      cursor: [cursor_x, cursor_y],
      drag_endpoint,
    }) => {
      const ids = trace_ids ?? [picked_id];
      if (!ids.includes(picked_id) || new Set(ids).size !== ids.length)
        throw Error("Include picked_id once and use distinct trace IDs.");
      const { board } = await get<{ board: { traces: Array<Row & { id: string }> } }>(base(project_id));
      const byId = new Map(board.traces.map((t) => [t.id, t]));
      const traces = ids.map((key) => {
        const t = byId.get(key);
        if (!t) throw Error("Unknown trace " + key);
        return t;
      });
      return post(base(project_id) + "/board/drag-route-preview", {
        traces,
        picked_id,
        grab_x,
        grab_y,
        cursor_x,
        cursor_y,
        drag_endpoint,
      });
    },
  );
  register(
    server,
    "preview_bus_route",
    "Plan 2–32 ordered bus lanes from exact pad or saved tip data. Lightweight candidate checks." + candidate + units,
    { ...bus, end_x: coord, end_y: coord, destination_pad: z.boolean().default(false) },
    ({ project_id, ...data }) => post(base(project_id) + "/board/bus-route-preview", data),
  );
  register(
    server,
    "preview_bus_vias",
    "Plan bus vias from saved trace tips to next_layer. Lightweight candidate checks." + candidate + units,
    { ...bus, next_layer: id },
    ({ project_id, ...data }) => post(base(project_id) + "/board/bus-via-preview", data),
  );
  registerDocumentTools(server);
}

const annotation = z.discriminatedUnion("kind", [
  z
    .object({
      kind: z.literal("text"),
      x: coord,
      y: coord,
      text: z.string().trim().min(1).max(4096),
      font_size: coord.positive().optional(),
    })
    .strict(),
  z
    .object({
      kind: z.literal("rect"),
      x: coord,
      y: coord,
      width: coord.positive(),
      height: coord.positive(),
      stroke: z.enum(["solid", "dashed"]).optional(),
      stroke_width: coord.positive().optional(),
    })
    .strict(),
]);
const sheet = { ...project, module_id: id };
const sheetPath = (p: string, m: string) => base(p) + "/modules/" + encodeURIComponent(m);
type Annotation = { kind: string } & Row;
async function readAnnotations(p: string, m: string) {
  const { revision } = await history(p);
  const { layout } = await get<{ layout?: { annotations?: Record<string, Annotation> } }>(sheetPath(p, m));
  if ((await history(p)).revision !== revision) throw Error("Sheet changed while reading. Retry.");
  return { revision, items: layout?.annotations ?? {} };
}
const library = { ...project, kind: z.enum(["symbols", "footprints"]) };
const doc = { ...library, document_id: id };
const libPath = (p: string, k: string, d?: string) =>
  base(p) + "/editor-libraries/" + k + (d ? "/" + encodeURIComponent(d) : "");
const itemProps = z.record(z.string(), z.unknown());
const change = z.discriminatedUnion("action", [
  z
    .object({
      action: z.literal("add"),
      item: itemProps.describe(
        "Complete editor primitive. Symbols: pin, line, circle, rect, polyline, arc or text. Footprints: pad, line, rect, circle or polyline. Use the current document's units.",
      ),
    })
    .strict(),
  z.object({ action: z.literal("set"), id, patch: itemProps }).strict(),
  z.object({ action: z.literal("move"), id, dx: coord, dy: coord }).strict(),
  z.object({ action: z.literal("rotate"), id }).strict(),
  z.object({ action: z.literal("delete"), id }).strict(),
]);

function registerDocumentTools(server: McpServer) {
  register(
    server,
    "list_sheet_annotations",
    "Read module annotations and project revision. Text and rect are editable. Loose wires are read-only here.",
    sheet,
    ({ project_id, module_id }) => readAnnotations(project_id, module_id),
  );
  register(
    server,
    "edit_sheet_annotations",
    "Preview adding, replacing or deleting notes and rectangles in sheet coordinates. Provide complete replacement geometry. Existing wires and unrelated items are preserved.",
    {
      ...sheet,
      ...review,
      changes: z
        .array(
          z.discriminatedUnion("action", [
            z.object({ action: z.enum(["add", "replace"]), id, item: annotation }).strict(),
            z.object({ action: z.literal("delete"), id }).strict(),
          ]),
        )
        .min(1)
        .max(256),
    },
    async ({ project_id, module_id, commit_token, changes }) => {
      const { revision, items } = await readAnnotations(project_id, module_id);
      const next = new Map(Object.entries(items));
      for (const op of changes) {
        const old = next.get(op.id);
        if ((op.action === "add") === !!old) throw Error("Annotation ID already exists or is missing: " + op.id);
        if (old && !["text", "rect"].includes(old.kind)) throw Error("Protected annotation: " + op.id);
        if (op.action === "delete") next.delete(op.id);
        else next.set(op.id, op.item);
      }
      const review_token = sha([project_id, module_id, revision, changes]);
      const diff = changes.map(({ id }) => ({ id, before: items[id] ?? null, after: next.get(id) ?? null }));
      if (!commit_token) return { revision, review_token, diff };
      if (commit_token !== review_token) throw Error("Sheet or request changed. Preview again.");
      await post(sheetPath(project_id, module_id) + "/layout?expected_revision=" + revision, {
        merge: true,
        annotations: Object.fromEntries(next),
      });
      return { committed: true, diff };
    },
  );
  register(
    server,
    "list_editor_libraries",
    "Search canonical symbol or footprint documents by name or ID.",
    { ...library, q: z.string().default(""), limit: z.number().int().min(1).max(500).default(50) },
    ({ project_id, kind, q, limit }) =>
      get(libPath(project_id, kind) + "?q=" + encodeURIComponent(q) + "&limit=" + limit),
  );
  register(
    server,
    "get_editor_library",
    "Read the editor's canonical library document, geometry, item IDs, validation and library revision.",
    doc,
    ({ project_id, kind, document_id }) => get(libPath(project_id, kind, document_id)),
  );
  register(
    server,
    "edit_library_items",
    "Preview individual primitive edits using native document units. Writes affect the canonical library beyond the current project. Saving needs explicit library permission, review token and confirm_library_write=true. Re-read after save; IDs may change.",
    {
      ...doc,
      ...review,
      base_revision: z.number().int().nonnegative(),
      changes: z.array(change).min(1).max(256),
      confirm_library_write: z.boolean().default(false),
    },
    async ({ project_id, kind, document_id, base_revision, changes, confirm_library_write, commit_token }) => {
      const path = libPath(project_id, kind, document_id) + "/item-edits";
      const body = { base_revision, changes };
      const review_token = sha([path, body]);
      if (commit_token && (!confirm_library_write || commit_token !== review_token))
        throw Error("Review the exact library edits and confirm the shared library write.");
      const document = await post<Row>(path, { ...body, commit: !!commit_token });
      return {
        scope: "canonical_library",
        document,
        committed: !!commit_token,
        ...(commit_token ? {} : { review_token }),
      };
    },
  );
}
