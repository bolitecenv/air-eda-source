import type { BoardOutline } from './boardOutline';
import type { ImportedModel3d } from './footprints';
import type { OfficialStep } from './rendering/officialStep';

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
  bulge?: number;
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

export type BoardMaskGraphicDto = {
  id: string;
  side: string;
  owner_part_id?: string | null;
  points: Array<[number, number]>;
  filled: boolean;
  width: number;
};

export type BoardDto = {
  color_silk?: import('./colorSilk').ColorSilk | null;
  artworks?: import('./Artwork').Artwork[];
  /** Canonical profile; edited through the guarded outline API. */
  outline?: BoardOutline | null;
  imported_zone_fills?: {
    engine: string; source_sha256: string; board_fingerprint: string; geometry_sha256: string;
    zones: Array<{ zone_id: string; priority: number; thermal_gap: number; spoke_width: number; min_thickness: number; pad_connection: string; fill_mode: string; filled: boolean; regions: Array<{ outline: Array<[number, number]>; holes: Array<Array<[number, number]>> }> }>;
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

export type FootprintGeometryResponse = {
  width: number;
  height: number;
  origin?: [number, number];
  model_3d?: ImportedModel3d;
  official_3d?: OfficialStep;
  body: { x: number; y: number; width: number; height: number };
  pads: Array<{
    pin: string;
    x: number;
    y: number;
    width: number;
    height: number;
    round: boolean;
    shape?: string;
    angle?: number;
    roundrect_rratio?: number;
    plated_through: boolean;
    opposite_side?: boolean;
    hole_diameter: number;
    hole_shape?: string;
    hole_width?: number;
    hole_height?: number;
  }>;
};
