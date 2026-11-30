// Mapping between the server's domain Board (core-rs) and the PCB editor's
// client state. Lets the editor pull a board built via the API/MCP server and
// push its own edits back, so both views stay in sync.
//
// Coordinate systems already match (canvas units, 10 px per mm).

import type { PcbLayerId, PcbNetSettings, PcbPart, PcbSegment, PcbVia, PcbZone } from './types';

// ── Domain (server) shapes ──────────────────────────────────────────

export type BoardPartDto = {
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
  /** Present while the part is locked. Never sent back: the board write keeps
   *  whatever lock the server holds, and only set_part_lock changes it. */
  lock?: { reason?: string | null } | null;
};

export type BoardKeepoutDto = {
  id: string;
  outline: Array<[number, number]>;
  layers: string[];
  forbid_parts?: boolean;
  forbid_traces?: boolean;
  forbid_vias?: boolean;
  forbid_pours?: boolean;
  reason?: string | null;
};

export type BoardTerritoryDto = {
  path: string;
  name: string;
  refdes_chain?: string[];
  member_component_paths?: string[];
  bounds?: { x: number; y: number; width: number; height: number } | null;
};

export type BoardTraceDto = {
  id: string;
  layer: string; // "front_copper" | "back_copper" | "board_outline" | ...
  width: number;
  net_name?: string | null;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
};

/** Layer span and padstack of a blind/buried/micro (or treated) via. Absent
 *  on a plain through via. The editor does not change it, only carries it. */
export type BoardViaStackDto = {
  kind: 'through' | 'blind' | 'buried' | 'micro';
  start_layer: string;
  end_layer: string;
  layer_diameters?: Record<string, number>;
  filling?: boolean | null;
  capping?: boolean | null;
};

export type BoardViaDto = {
  id: string;
  x: number;
  y: number;
  diameter: number;
  drill: number;
  net_name?: string | null;
  stack?: BoardViaStackDto | null;
};

export type BoardNetSettingDto = {
  net_name: string;
  trace_width?: number | null;
  via_diameter?: number | null;
  via_drill?: number | null;
};

export type BoardZoneDto = {
  id: string;
  layer: string;
  net_name: string;
  outline: Array<[number, number]>;
  clearance?: number;
  edge_clearance?: number;
  thermal_relief?: boolean;
  spoke_width?: number;
};

export type BoardTextDto = {
  id: string; text: string; shown_text: string; layer: string; owner_part_id?: string | null;
  position: [number, number]; rotation: number; size: [number, number]; thickness: number;
  horizontal_justify?: number; vertical_justify?: number;
  mirrored: boolean; bold: boolean; italic: boolean; hidden: boolean; role: string;
  geometry_engine: string; strokes: Array<{ width: number; points: Array<[number, number]> }>;
};
export type BoardMaskGraphicDto = { id: string; side: string; owner_part_id?: string | null; points: Array<[number, number]>; filled: boolean; width: number };
export type BoardDto = {
  /** Canonical profile; edited through the guarded outline API. */
  outline?: import('./boardOutline').BoardOutline | null;
  imported_zone_fills?: {
    engine: string; source_sha256: string; board_fingerprint: string; geometry_sha256: string;
    zones: Array<{ zone_id: string; priority: number; thermal_gap: number; spoke_width: number; min_thickness: number; pad_connection: string; fill_mode: string; filled: boolean; regions: Array<{ outline: Array<[number,number]>; holes: Array<Array<[number,number]>> }> }>;
  } | null;
  texts?: BoardTextDto[];
  mask_graphics?: BoardMaskGraphicDto[];
  footprints?: string[];
  parts?: BoardPartDto[];
  traces?: BoardTraceDto[];
  vias?: BoardViaDto[];
  net_settings?: BoardNetSettingDto[];
  zones?: BoardZoneDto[];
  /** Server-owned: zones placed as outlines only, pouring no copper. */
  unfilled_zones?: BoardZoneDto[];
  /** Server-owned: zone outlines as drawn, before being cut to the board. */
  zone_drawn_outlines?: Array<{ zone_id: string; outline: Array<[number, number]> }>;
  /** Design-intent keep-outs. Read-only here: edited through ChangeSets, and
   *  the editor's board write never sends them, so it cannot drop one. */
  keepouts?: BoardKeepoutDto[];
  territories?: BoardTerritoryDto[];
  /** Copper layers in the stackup (2..20). */
  layer_count?: number;
  /** Server-managed via set_board_silkscreen_policy; ordinary board saves preserve it. */
  silkscreen_policy?: { min_line_width: number; mask_clearance: number; edge_clearance: number } | null;
  /** Server-managed mask growth in canvas units; null keeps the 0.05 mm default. */
  soldermask_expansion?: number | null;
  part_soldermask_expansions?: Record<string, { expansion: number; footprint_ref: string }>;
};

export type PcbEditorState = {
  texts: BoardTextDto[];
  parts: PcbPart[];
  traces: PcbSegment[];
  drawings: PcbSegment[];
  vias: PcbVia[];
  netSettings: PcbNetSettings;
  zones: PcbZone[];
  /// Zones whose outline is kept but which pour no copper. Server-owned:
  /// never written back with the board.
  unfilledZones: PcbZone[];
};

/** Any copper layer (outer or inner) — these carry net-bearing tracks/vias. */
function isCopperLayerId(value: string): boolean {
  return value === 'front_copper' || value === 'back_copper' || /^in\d+_copper$/.test(value);
}

function isPcbLayerId(value: string): value is PcbLayerId {
  return (
    isCopperLayerId(value) ||
    value === 'board_outline' ||
    value === 'silkscreen' ||
    value === 'silkscreen_back' ||
    value === 'solder_mask' ||
    value === 'solder_mask_back' ||
    value === 'parts_name'
  );
}

// ── domain → editor ─────────────────────────────────────────────────

/** Convert a server Board into the editor's parts/traces/drawings/vias/netSettings. */
export function boardToPcbState(board: BoardDto | null | undefined): PcbEditorState {
  const parts: PcbPart[] = (board?.parts ?? []).map((part) => {
    const back = part.layer === 'back' || part.flipped;
    return {
      id: part.id,
      // Match syncPartsFromSchematic's sourceKey so schematic reconciliation
      // keeps these positions instead of regenerating them. The backend's
      // `source_key` (`{component_id}@{occurrence}`) is the canonical identity;
      // fall back to the hierarchical path / a top-level `@0` key for parts
      // placed before source_key existed.
      sourceKey: part.source_key ?? part.component_path ?? `${part.component_id}@0`,
      componentId: part.component_id,
      componentPath: part.component_path ?? undefined,
      refdes: part.refdes,
      footprint: part.footprint_ref,
      x: part.x,
      y: part.y,
      layer: 'parts_name' as PcbLayerId,
      rotation: part.rotation ?? 0,
      flipped: back,
      ...(part.lock ? { locked: true, lockReason: part.lock.reason ?? undefined } : {}),
    };
  });

  const traces: PcbSegment[] = [];
  const drawings: PcbSegment[] = [];
  for (const trace of board?.traces ?? []) {
    const normalized = trace.layer === 'front_silkscreen' ? 'silkscreen' : trace.layer === 'back_silkscreen' ? 'silkscreen_back' : trace.layer;
    const layer: PcbLayerId = isPcbLayerId(normalized) ? normalized : 'front_copper';
    const segment: PcbSegment = {
      id: trace.id,
      layer,
      width: trace.width,
      netName: trace.net_name ?? undefined,
      x1: trace.x1,
      y1: trace.y1,
      x2: trace.x2,
      y2: trace.y2,
    };
    if (isCopperLayerId(layer)) {
      traces.push(segment);
    } else {
      drawings.push(segment);
    }
  }

  const vias: PcbVia[] = (board?.vias ?? []).map((via) => ({
    id: via.id,
    x: via.x,
    y: via.y,
    diameter: via.diameter || undefined,
    drill: via.drill || undefined,
    netName: via.net_name ?? undefined,
    ...(via.stack ? { stack: via.stack } : {}),
  }));

  const netSettings: PcbNetSettings = {};
  for (const setting of board?.net_settings ?? []) {
    const entry: PcbNetSettings[string] = {};
    if (setting.trace_width) entry.traceWidth = setting.trace_width;
    if (setting.via_diameter) entry.viaDiameter = setting.via_diameter;
    if (setting.via_drill) entry.viaDrill = setting.via_drill;
    if (Object.keys(entry).length > 0) netSettings[setting.net_name] = entry;
  }

  const toZone = (zone: BoardZoneDto, unfilled: boolean): PcbZone => ({
    id: zone.id,
    layer: isPcbLayerId(zone.layer) ? zone.layer : 'back_copper',
    netName: zone.net_name,
    outline: zone.outline ?? [],
    clearance: zone.clearance ?? 2.5,
    edgeClearance: zone.edge_clearance ?? zone.clearance ?? 2.5,
    thermalRelief: zone.thermal_relief ?? true,
    spokeWidth: zone.spoke_width ?? 2.5,
    drawnOutline: board?.zone_drawn_outlines?.find((drawn) => drawn.zone_id === zone.id)?.outline,
    ...(unfilled ? { unfilled: true } : {}),
  });
  const zones = (board?.zones ?? []).map((zone) => toZone(zone, false));
  const unfilledZones = (board?.unfilled_zones ?? []).map((zone) => toZone(zone, true));

  return { parts, traces, drawings, vias, netSettings, zones, unfilledZones, texts: board?.texts ?? [] };
}

// ── editor → domain ─────────────────────────────────────────────────

/** Convert the editor state into a server Board payload for POST /projects/:id/board. */
export function pcbStateToBoard(state: {
  texts?: BoardTextDto[];
  parts: PcbPart[];
  traces: PcbSegment[];
  drawings: PcbSegment[];
  vias: PcbVia[];
  netSettings: PcbNetSettings;
  zones?: PcbZone[];
  layerCount?: number;
}): BoardDto {
  const parts: BoardPartDto[] = state.parts.map((part) => ({
    id: part.id,
    component_id: part.componentId,
    component_path: part.componentPath ?? null,
    // Send the source key back. It identifies which schematic occurrence this
    // placement realizes, and it is what reconciles a placed part against the
    // schematic on the next sync. Omitting it stored the part with no key, so
    // reloading fell back to `{component_id}@0` — right by luck for a
    // single-occurrence top-level part, wrong for the second occurrence of a
    // component or anything inside a module, which then reset to the schematic
    // layout instead of keeping where it was put.
    source_key: part.sourceKey ?? null,
    refdes: part.refdes,
    footprint_ref: part.footprint,
    x: part.x,
    y: part.y,
    layer: part.flipped ? 'back' : 'front',
    rotation: part.rotation ?? 0,
    flipped: part.flipped ?? false,
  }));

  const toTrace = (segment: PcbSegment): BoardTraceDto => ({
    id: segment.id,
    layer: segment.layer === 'silkscreen' ? 'front_silkscreen' : segment.layer === 'silkscreen_back' ? 'back_silkscreen' : segment.layer,
    width: segment.width,
    net_name: segment.netName ?? null,
    x1: segment.x1,
    y1: segment.y1,
    x2: segment.x2,
    y2: segment.y2,
  });
  const traces: BoardTraceDto[] = [...state.traces.map(toTrace), ...state.drawings.map(toTrace)];

  const vias: BoardViaDto[] = state.vias.map((via) => ({
    id: via.id,
    x: via.x,
    y: via.y,
    diameter: via.diameter ?? 0,
    drill: via.drill ?? 0,
    net_name: via.netName ?? null,
    // A blind/buried/micro via must stay one; dropping this would save it as
    // a through via.
    ...(via.stack ? { stack: via.stack } : {}),
  }));

  const net_settings: BoardNetSettingDto[] = Object.entries(state.netSettings).map(
    ([net_name, setting]) => ({
      net_name,
      trace_width: setting.traceWidth ?? null,
      via_diameter: setting.viaDiameter ?? null,
      via_drill: setting.viaDrill ?? null,
    }),
  );

  const zones: BoardZoneDto[] = (state.zones ?? []).map((zone) => ({
    id: zone.id,
    layer: zone.layer,
    net_name: zone.netName,
    outline: zone.outline,
    clearance: zone.clearance,
    edge_clearance: zone.edgeClearance ?? zone.clearance,
    thermal_relief: zone.thermalRelief ?? true,
    spoke_width: zone.spokeWidth ?? 2.5,
  }));

  return {
    ...(state.texts ? { texts: state.texts } : {}),
    footprints: [],
    parts,
    traces,
    vias,
    net_settings,
    zones,
    layer_count: state.layerCount ?? 2,
  };
}
