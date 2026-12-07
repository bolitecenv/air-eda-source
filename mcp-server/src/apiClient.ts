// Thin HTTP client over the AIR-eda api-rs server (Layer 5).
// The MCP server never touches the domain directly — every tool goes through here.

export const API_BASE =
  process.env.AIR_EDA_API_BASE?.replace(/\/$/, "") ?? "http://127.0.0.1:8080";

// One active work unit per project in this MCP connection. The backend owns
// the durable state and rejects stopped/stale IDs even after this client loses
// contact. Unrelated projects never inherit the active activity header.
const localActivities = new Map<string, string>();
export function activeProjectActivity(projectId: string) { return localActivities.get(projectId); }
export function setProjectActivity(projectId: string, id?: string) {
  if (id) localActivities.set(projectId, id); else localActivities.delete(projectId);
}

export class ApiError extends Error {
  constructor(
    public status: number,
    public path: string,
    message: string,
    /** Parsed JSON error payload when the API supplied one (else raw text). */
    public body: unknown,
  ) {
    super(`API ${status} ${path}: ${message}`);
    this.name = "ApiError";
  }
}

/**
 * Call the api-rs server and return the parsed JSON body.
 * Throws ApiError on non-2xx, or a plain Error when the server is unreachable.
 */
export async function api<T = unknown>(
  path: string,
  init?: RequestInit,
): Promise<T> {
  const url = `${API_BASE}${path}`;
  const projectMatch = path.match(/^\/api\/v1\/projects\/([^/?]+)(?:\/|$)/);
  const isActivityRoute = /^\/api\/v1\/projects\/[^/?]+\/activity(?:[/?]|$)/.test(path);
  const activityId = projectMatch && !isActivityRoute
    ? localActivities.get(decodeURIComponent(projectMatch[1])) : undefined;
  let title: string | undefined;
  if (typeof init?.body === 'string') {
    try { title = (JSON.parse(init.body) as { rationale?: string }).rationale; } catch { /* binary/empty */ }
  }
  // Report a tool's phase before it begins, even while the project is unchanged.
  // This also stops queued AI calls cheaply after the web's Stop action.
  if (activityId && projectMatch && (init?.method !== 'GET' || /validation|design-check|integrity/.test(path))) {
    const detail = /preview/.test(path) ? '変更案を検証中' : /validation|design-check|integrity/.test(path) ? '設計を検証中' : title || '設計を更新中';
    await api(`/api/v1/projects/${projectMatch[1]}/activity/${encodeURIComponent(activityId)}`, {
      method: 'PUT', body: JSON.stringify({ status: 'running', detail }),
    });
  }
  let res: Response;
  try {
    res = await apiFetch(url, {
      ...init,
      headers: {
        "content-type": "application/json",
        "x-air-eda-source": "ai",
        ...(activityId ? { "x-air-eda-activity": activityId } : {}),
        ...(typeof title === 'string' ? { "x-air-eda-title": Buffer.from(title.slice(0, 600)).toString('hex') } : {}),
        ...(init?.headers ?? {}),
      },
    });
  } catch (error) {
    throw new Error(
      `AIR-eda API unreachable at ${url}. Open AIR-eda Desktop and copy its MCP settings again if the port changed. ` +
        `Underlying error: ${(error as Error).message}`,
    );
  }

  const text = await res.text();
  let body: unknown = text;
  if (text) {
    try {
      body = JSON.parse(text);
    } catch {
      /* keep raw text */
    }
  }

  if (!res.ok) {
    const message =
      body && typeof body === "object" && "error" in body
        ? [String((body as { error: unknown }).error),
            'required_scope' in body ? `required_scope=${String(body.required_scope)}` : '',
            'message' in body ? String(body.message) : ''].filter(Boolean).join(': ')
        : text || res.statusText;
    throw new ApiError(res.status, path, message, body);
  }

  return body as T;
}

export function get<T = unknown>(path: string): Promise<T> {
  return api<T>(path, { method: "GET" });
}

export function post<T = unknown>(path: string, payload?: unknown): Promise<T> {
  return api<T>(path, {
    method: "POST",
    body: payload === undefined ? undefined : JSON.stringify(payload),
  });
}

export function del<T = unknown>(path: string): Promise<T> {
  return api<T>(path, { method: "DELETE" });
}

export function put<T = unknown>(path: string, payload?: unknown): Promise<T> {
  return api<T>(path, {
    method: "PUT",
    body: payload === undefined ? undefined : JSON.stringify(payload),
  });
}

// ── ChangeSet helpers ──────────────────────────────────────────────

export type ChangeSetOperation =
  | { op: "add_component"; component: Component }
  | { op: "connect_net"; net_name: string; pin: string }
  // Presentation only: whether a net is drawn as wires between its pins, or as
  // a named stub at each one. The netlist is identical either way.
  | { op: "set_net_style"; net_name: string; style: "wire" | "label"; module_id?: string }
  // A pin deliberately left unconnected (no-connect cross). ERC stops reporting
  // it as unused, and reports it if something is connected anyway.
  | { op: "set_no_connect"; pin: string; no_connect: boolean; module_id?: string }
  | { op: "remove_component"; component_id: string; occurrence?: number }
  | {
      op: "replace_part";
      target_component_id: string;
      replacement: {
        value?: string;
        footprint_ref?: string;
        symbol_ref?: string;
      };
    }
  | { op: "update_constraint"; rule: string }
  | { op: "create_module"; module: SchematicModule }
  | { op: "restore_module_definition"; module: SchematicModule }
  | { op: "add_module_component"; module_id: string; component: Component }
  | { op: "remove_module_component"; module_id: string; component_id: string }
  | { op: "connect_module_component_pin"; module_id: string; net_name: string; component_id: string; pin: string }
  | { op: "set_module_component_pin_net"; module_id: string; net_name: string; component_id: string; pin: string }
  | { op: "replace_module_component_part"; module_id: string; target_component_id: string; replacement: { value?: string; footprint_ref?: string; symbol_ref?: string } }
  | { op: "update_module"; module_id: string; name?: string; description?: string | null }
  | { op: "remove_module"; module_id: string }
  | { op: "add_module_port"; module_id: string; port: ModulePort }
  | { op: "update_module_port"; module_id: string; port_id: string; port: ModulePort }
  | { op: "remove_module_port"; module_id: string; port_id: string }
  | { op: "instantiate_module"; parent_module_id: string; instance: ModuleInstance }
  | { op: "remove_module_instance"; parent_module_id: string; instance_id: string }
  | { op: "accept_module_instance_interface_version"; parent_module_id: string; instance_id: string; expected_interface_version: number }
  | { op: "connect_module_endpoint"; module_id: string; net_name: string; endpoint: NetEndpoint }
  | { op: "disconnect_module_endpoint"; module_id: string; net_name: string; endpoint: NetEndpoint }
  | { op: "patch_module_layout"; module_id: string; components?: Record<string, SymbolPlacement>; instances?: Record<string, ModuleInstancePlacement>; routes?: Record<string, WireRoute>; labels?: Record<string, { x: number; y: number }>; label_nets?: string[]; page?: SchematicPage | null }
  | { op: "extract_module"; request: ModuleExtractionRequest }
  // ── PCB board layout operations ──
  | { op: "place_part"; part: BoardPart }
  | {
      op: "move_part";
      part_id: string;
      x?: number;
      y?: number;
      rotation?: number;
      flipped?: boolean;
      layer?: string;
    }
  | { op: "remove_board_part"; part_id: string }
  | { op: "set_part_lock"; part_id: string; lock: { reason?: string; tolerance_mm?: number } | null }
  | { op: "add_board_keepout"; keepout: BoardKeepout }
  | { op: "remove_board_keepout"; keepout_id: string }
  | { op: "set_placement_group"; group: PlacementGroup }
  | { op: "remove_placement_group"; group_id: string }
  | { op: "set_power_path"; path: PowerPath }
  | { op: "remove_power_path"; path_id: string }
  | { op: "add_trace"; trace: BoardTrace }
  | { op: "remove_trace"; trace_id: string }
  | { op: "add_via"; via: BoardVia }
  | { op: "remove_via"; via_id: string }
  | { op: "add_board_zone"; zone: BoardZone }
  | { op: "remove_board_zone"; zone_id: string }
  | { op: "set_net_setting"; setting: BoardNetSetting }
  | { op: "set_board_layer_count"; layer_count: number };

export interface Component {
  id: string;
  refdes: string;
  value: string;
  footprint_ref: string | null;
  symbol_ref?: string | null;
}

export type PortDirection = "input" | "output" | "bidirectional" | "power_in" | "power_out" | "passive";
export type SignalType = "digital" | "analog" | "clock" | "reset" | "power" | "ground" | "unspecified";

export interface ModulePort {
  id: string;
  name: string;
  direction: PortDirection;
  signal_type: SignalType;
  width: number;
  required: boolean;
  description?: string | null;
}

export interface ModuleInstance {
  id: string;
  refdes: string;
  module_id: string;
  expected_interface_version: number;
  parameters: Record<string, string>;
}

export type NetEndpoint =
  | { kind: "component_pin"; component_id: string; pin: string }
  | { kind: "instance_port"; instance_id: string; port_id: string; selection?: PortSelection }
  | { kind: "module_port"; port_id: string; selection?: PortSelection };

export type PortSelection = { kind: "whole" } | { kind: "bit"; index: number } | { kind: "range"; start: number; end: number };

export interface SymbolPlacement {
  x: number;
  y: number;
  rotation?: number;
}

export interface ModuleInstancePlacement {
  x: number;
  y: number;
  width?: number;
  height?: number;
}

export interface WireRoute {
  mode: string;
  mid?: number;
  start?: { x: number; y: number } | null;
  end?: { x: number; y: number } | null;
  waypoints?: Array<{ x: number; y: number }>;
}

export interface SchematicPage {
  name: string;
  width_mm: number;
  height_mm: number;
}

export interface SchematicModule {
  id: string;
  name: string;
  interface_version: number;
  description?: string | null;
  ports: ModulePort[];
  components: Component[];
  instances: ModuleInstance[];
  nets: Array<{ name: string; endpoints: NetEndpoint[] }>;
  layout: {
    components: Record<string, SymbolPlacement>;
    instances: Record<string, ModuleInstancePlacement>;
    routes: Record<string, WireRoute>;
    labels?: Record<string, { x: number; y: number }>;
    page?: SchematicPage | null;
  };
}

export interface ModuleExtractionRequest {
  expected_fingerprint?: string;
  port_types?: Record<string, { direction: ModulePort["direction"]; signal_type: ModulePort["signal_type"] }>;
  parent_module_id: string;
  component_ids: string[];
  module_id: string;
  module_name: string;
  instance_id: string;
  instance_refdes: string;
}

export interface BoardPart {
  id: string;
  component_id: string;
  component_path?: string | null;
  /** `{component_id}@{occurrence}` — the schematic board-part source key. */
  source_key?: string | null;
  refdes: string;
  footprint_ref: string;
  x: number;
  y: number;
  layer: string; // "front" | "back"
  rotation: number;
  flipped: boolean;
  /** Set while the part is a fixed mechanical position; see `set_part_lock`. */
  lock?: { reason?: string | null; tolerance_mm?: number | null; anchor?: [number, number] | null } | null;
}

export interface BoardKeepout {
  id: string;
  outline: Array<[number, number]>;
  layers: string[];
  forbid_parts?: boolean;
  forbid_traces?: boolean;
  forbid_vias?: boolean;
  forbid_pours?: boolean;
  /** Tallest part allowed on the listed side(s), mm from that face. */
  max_component_height_mm?: number;
  reason?: string;
}

export interface PlacementGroup {
  id: string;
  name: string;
  part_ids: string[];
  max_span_mm?: number;
}

export interface PowerPath {
  id: string;
  name: string;
  nets: string[];
  current_a: number;
  outer_copper_oz?: number;
  inner_copper_oz?: number;
  max_temp_rise_c?: number;
  max_drop_mv?: number;
  shunt?: { part_id: string; sense_nets: string[] };
}

export interface BoardTrace {
  id: string;
  layer: string; // "front_copper" | "back_copper" | ...
  width: number;
  net_name?: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

export interface BoardVia {
  id: string;
  x: number;
  y: number;
  diameter: number;
  drill: number;
  net_name?: string;
}

export interface BoardZone {
  id: string;
  layer: string;
  net_name: string;
  outline: Array<[number, number]>;
  clearance: number;
  edge_clearance: number;
  thermal_relief: boolean;
  spoke_width: number;
}

export interface BoardNetSetting {
  net_name: string;
  trace_width?: number;
  via_diameter?: number;
  via_drill?: number;
}

export interface ChangeSet {
  id: string;
  author: string;
  operations: ChangeSetOperation[];
  rationale: string | null;
  created_at: string;
}

/** Build a ChangeSet envelope with a unique id and timestamp. */
export function makeChangeSet(
  operations: ChangeSetOperation[],
  rationale?: string,
  author = "mcp-agent",
): ChangeSet {
  const suffix = Math.random().toString(36).slice(2, 8);
  return {
    id: `mcp-${Date.now()}-${suffix}`,
    author,
    operations,
    rationale: rationale ?? null,
    created_at: new Date().toISOString(),
  };
}

// The catalog display name can differ from the saved symbol key. Validate the
// actual project-scoped lookup (including imported definitions) before any write.
async function checkAddedPartIds(projectId: string, changeset: ChangeSet) {
  const checked = new Set<string>();
  for (const operation of changeset.operations) {
    if (operation.op !== "add_component" && operation.op !== "add_module_component") continue;
    const ref = operation.component?.symbol_ref;
    const id = typeof ref === "string" ? ref.replace(/#[0-9]+$/, "") : "";
    const hint = "Pass search_library.items[].id as symbol_ref (for example device_r), or use an exact project library key.";
    if (!id.trim() || id === "." || id === "..") throw new Error(hint);
    if (checked.has(id)) continue;
    try {
      await get(`/api/v1/projects/${encodeURIComponent(projectId)}/library/components/${encodeURIComponent(id)}`);
    } catch (error) {
      if (!(error instanceof ApiError) || error.status !== 404) throw error;
      throw new Error(`Unknown project or library part ID ${JSON.stringify(id)}. ${hint}`);
    }
    checked.add(id);
  }
}

export async function previewProjectChangeSet(projectId: string, changeset: ChangeSet) {
  await checkAddedPartIds(projectId, changeset);
  return post(`/api/v1/projects/${encodeURIComponent(projectId)}/changeset-preview`, changeset);
}

/** Apply a ChangeSet to a project and return the updated project + validation. */
export async function applyChangeSet(projectId: string, changeset: ChangeSet) {
  await checkAddedPartIds(projectId, changeset);
  return post(`/api/v1/projects/${encodeURIComponent(projectId)}/changesets`, changeset);
}

/** Preview manual copper on a server-side clone. Required before applying; state is unchanged. */
export async function previewBoardChangeSet(projectId: string, changeset: ChangeSet) {
  return post(`/api/v1/projects/${encodeURIComponent(projectId)}/board/changeset-preview`, changeset);
}

/** Dry-run the exact atomic differential-pair route without changing project state. */
export async function previewDiffPairRoute(
  projectId: string,
  constraintId: string,
  request: unknown,
) {
  return post(
    `/api/v1/projects/${encodeURIComponent(projectId)}/board/diff-pairs/${encodeURIComponent(constraintId)}/route-preview`,
    request,
  );
}

/** JSON requests and binary exports both use the local API directly. */
export function apiFetch(url: string, init?: RequestInit): Promise<Response> {
  return fetch(url, { ...init, redirect: 'error' });
}
