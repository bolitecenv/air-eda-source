// Mapping between the server's domain Board (core-rs) and the PCB editor's
// client state. Lets the editor pull a board built via the API/MCP server and
// push its own edits back, so both views stay in sync.
//
// Coordinate systems already match (canvas units, 10 px per mm).

import type {
  BoardDto,
  BoardNetSettingDto,
  BoardPartDto,
  BoardTextDto,
  BoardTraceDto,
  BoardViaDto,
  BoardZoneDto,
} from './boardDtos';
import type { PcbLayerId, PcbNetSettings, PcbPart, PcbSegment, PcbVia, PcbZone } from './types';

export type {
  BoardDto,
  BoardKeepoutDto,
  BoardMaskGraphicDto,
  BoardNetSettingDto,
  BoardPartDto,
  BoardTerritoryDto,
  BoardTextDto,
  BoardTraceDto,
  BoardViaDto,
  BoardViaStackDto,
  BoardZoneDto,
} from './boardDtos';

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
      ...(trace.bulge ? { bulge: trace.bulge } : {}),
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
    ...(segment.bulge ? { bulge: segment.bulge } : {}),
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
