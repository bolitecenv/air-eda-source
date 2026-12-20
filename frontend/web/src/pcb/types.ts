import type { BoardDto, BoardViaStackDto, FootprintGeometryResponse } from './boardDtos';

export type PcbFootprintModel = {
  width: number;
  height: number;
  body: {
    x: number;
    y: number;
    width: number;
    height: number;
    round?: number;
  };
  pads: Array<{
    pin: string;
    x: number;
    y: number;
    width: number;
    height: number;
    round?: boolean;
    shape?: string;
    angle?: number;
    roundrect_rratio?: number;
    plated_through?: boolean;
    hole_diameter?: number;
    hole_shape?: string;
    hole_width?: number;
    hole_height?: number;
  }>;
};

export type PcbLayerId =
  | 'front_copper'
  | 'back_copper'
  | `in${number}_copper`
  | 'board_outline'
  | 'silkscreen'
  | 'silkscreen_back'
  | 'solder_mask'
  | 'solder_mask_back'
  | 'parts_name'
  | 'front_fab' | 'back_fab' | 'user_comments' | 'user_drawings';

/// Categories used to group the layer list in the right nav so a 20-layer board
/// stays readable (a "Copper" tab, a "Silk/Mask" tab, a "Board" tab).
export type PcbLayerGroup = 'copper' | 'silk' | 'mask' | 'board';

/** Which group a layer belongs to. */
export function layerGroup(layer: PcbLayerId): PcbLayerGroup {
  switch (layer) {
    case 'front_copper':
    case 'back_copper':
      return 'copper';
    case 'silkscreen':
    case 'silkscreen_back':
      return 'silk';
    case 'solder_mask':
    case 'solder_mask_back':
      return 'mask';
    case 'board_outline':
    case 'parts_name':
    case 'front_fab': case 'back_fab': case 'user_comments': case 'user_drawings':
      return 'board';
    default:
      // Inner copper layers (inN_copper).
      return 'copper';
  }
}

/** True for any copper layer (outer or inner), used by routing/rendering. */
export function isCopperLayer(layer: PcbLayerId): boolean {
  return layerGroup(layer) === 'copper';
}

/** True when a pad carries copper on `layer` (matching backend `endpoints::supports_layer`). */
export function padSupportsCopperLayer(
  pad: { plated?: boolean; side?: string },
  layer: PcbLayerId,
): boolean {
  if (layer === 'front_copper') return !!pad.plated || pad.side === 'front';
  if (layer === 'back_copper') return !!pad.plated || pad.side === 'back';
  return !!pad.plated;
}

/// KiCad-style short label (F.Cu / In1.Cu / B.Cu / F.SilkS / Edge.Cuts / …).
export function layerLabel(layer: PcbLayerId): string {
  switch (layer) {
    case 'front_copper':
      return 'F.Cu';
    case 'back_copper':
      return 'B.Cu';
    case 'board_outline':
      return 'Edge.Cuts';
    case 'silkscreen':
      return 'F.SilkS';
    case 'silkscreen_back':
      return 'B.SilkS';
    case 'solder_mask':
      return 'F.Mask';
    case 'solder_mask_back':
      return 'B.Mask';
    case 'parts_name':
      return 'Parts';
    case 'front_fab': return 'F.Fab';
    case 'back_fab': return 'B.Fab';
    case 'user_comments': return 'Cmts.User';
    case 'user_drawings': return 'Dwgs.User';
    default:
      // inN_copper → "InN.Cu"
      return layer.replace(/^in(\d+)_copper$/, 'In$1.Cu');
  }
}

/** Long human label for tooltips / status lines. */
export function layerLongLabel(layer: PcbLayerId): string {
  switch (layer) {
    case 'front_copper':
      return 'Front Copper';
    case 'back_copper':
      return 'Back Copper';
    case 'board_outline':
      return 'Board Outline';
    case 'silkscreen':
      return 'Front Silk';
    case 'silkscreen_back':
      return 'Back Silk';
    case 'solder_mask':
      return 'Front Mask';
    case 'solder_mask_back':
      return 'Back Mask';
    case 'parts_name':
      return 'Parts Name';
    default:
      return layerLabel(layer);
  }
}

/** Build the ordered copper stackup for `count` copper layers (2..20). */
export function copperStackup(count: number): PcbLayerId[] {
  const n = Math.max(2, Math.min(20, Math.round(count)));
  const ids: PcbLayerId[] = ['front_copper'];
  for (let i = 1; i <= n - 2; i += 1) {
    ids.push(`in${i}_copper`);
  }
  ids.push('back_copper');
  return ids;
}

export type PcbTool = 'move' | 'route' | 'draw_line' | 'via_place' | 'autoroute' | 'length_match' | 'text' | 'outline' | 'zone';

/** A detected differential pair: two same-base nets with +/- style suffixes. */
export type DiffPair = {
  /** Common base name, e.g. "USB_D" for USB_D_P / USB_D_N. */
  base: string;
  plus: string;
  minus: string;
  /** Current routed copper length of each net (canvas units, 10 = 1 mm). */
  lenPlus: number;
  lenMinus: number;
};

/** Result of equalizing one differential pair (mirrors the match-lengths response). */
export type DiffPairMatchResult = {
  base: string;
  plus: string;
  minus: string;
  beforePlus: number;
  afterPlus: number;
  beforeMinus: number;
  afterMinus: number;
  tracesAdded: number;
};

export type PcbRouteMode = 'free' | 'angle45' | 'orthogonal';

/** Live auto-route status from GET /autoroute/progress (mirrors backend). */
export type AutoRouteProgress = {
  running: boolean;
  status: 'starting' | 'routing' | 'done' | 'cancelled' | 'error' | 'idle' | string;
  step: number;
  total_steps: number;
  routed: number;
  total_conns: number;
  threads: number;
  elapsed_ms: number;
  current_net: string;
  /** Optimiser: which pattern trial is running / how many in total. */
  trial: number;
  trials: number;
  message: string;
  /** Live copper committed so far (rendered while routing is running). */
  partial_traces: Array<{
    id: string;
    x1: number;
    y1: number;
    x2: number;
    y2: number;
    layer: string;
    width: number;
    net_name?: string | null;
  }>;
  partial_vias: Array<{
    id: string;
    x: number;
    y: number;
    diameter: number;
    drill: number;
    net_name?: string | null;
  }>;
};

export type PcbLayer = {
  id: PcbLayerId;
  label: string;
  visible: boolean;
};

export type PcbPart = {
  id: string;
  sourceKey: string;
  componentId: string;
  componentPath?: string;
  refdes: string;
  footprint: string;
  x: number;
  y: number;
  layer: PcbLayerId;
  // Orientation, KiCad-style: rotation in degrees (0/90/180/270) and whether the
  // footprint is flipped to the back side (mirrored left-right).
  rotation?: number;
  flipped?: boolean;
  // A fixed mechanical position (mounting hole, connector). The server refuses
  // to move, flip or remove it until the lock is released; the editor mirrors
  // that so a drag does not silently snap back.
  locked?: boolean;
  lockReason?: string;
};

export type PcbSegment = {
  bulge?: number;
  id: string;
  layer: PcbLayerId;
  width: number;
  netName?: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
};

export type PcbVia = {
  id: string;
  x: number;
  y: number;
  // Copper annular ring outer diameter and drill (hole) diameter, in canvas units.
  diameter?: number;
  drill?: number;
  // Net this via belongs to (shown as a label when zoomed in, KiCad-style).
  netName?: string;
  // Layer span of a blind/buried/micro via, carried unchanged to the server.
  stack?: BoardViaStackDto;
};

// A copper pour (filled plane) tied to a net, e.g. a GND plane. `outline` is the
// polygon boundary (canvas units); foreign copper is cleared by `clearance`.
export type PcbZone = {
  id: string;
  layer: PcbLayerId; // 'front_copper' | 'back_copper'
  netName: string;
  outline: Array<[number, number]>;
  clearance: number;
  edgeClearance?: number;
  thermalRelief?: boolean;
  spokeWidth?: number;
  /// The outline as drawn, which may reach past the board edge (KiCad-style).
  /// `outline` is this cut to the board: the copper area.
  drawnOutline?: Array<[number, number]>;
  /// Placed as an outline only: it pours no copper until filled.
  unfilled?: boolean;
};

// Per-net routing overrides (KiCad "net class" style). Missing fields fall back
// to the board-wide defaults.
export type PcbNetSetting = {
  traceWidth?: number;
  viaDiameter?: number;
  viaDrill?: number;
};

export type PcbNetSettings = Record<string, PcbNetSetting>;

/// One board design-check finding, as the backend reports it. The rules and
/// the locating are its job; the editor only lists and selects.
export type DrcIssue = {
  detail?: {
    collision?: { other?: { pad?: string; net_name?: string }; subject?: { net_name?: string } };
    requirements?: Array<{field: string; actual_value?: string | null; required_value: string}>;
  } | null;
  code: string;
  severity: 'error' | 'warning' | 'info';
  message: string;
  hint?: string | null;
  location?: {
    net_name?: string;
    part_id?: string;
    trace_id?: string;
    via_id?: string;
    x?: number;
    y?: number;
  };
};

export type PcbSelectionFilterKind = 'footprints' | 'tracks' | 'vias' | 'graphics';

export type PcbSelectionFilter = Record<PcbSelectionFilterKind, boolean>;

export type PcbSelected =
  | { kind: 'part'; id: string }
  | { kind: 'trace'; id: string }
  | { kind: 'drawing'; id: string }
  | { kind: 'via'; id: string }
  | { kind: 'text'; id: string }
  | null;

export type PcbProjectInput = {
  name?:string;
  info?: import('../project/ProjectSettings').ProjectInfo;
  library?: { footprints?: Record<string, FootprintGeometryResponse> };
  schematic: {
    components: Array<{ id: string; refdes: string; value?: string; footprint_ref: string | null; symbol_ref?: string | null }>;
    nets: Array<{ name: string; pins: string[] }>;
  };
  // Server-side PCB layout (core-rs Board). Present when loaded from the API;
  // the editor can pull it in and push edits back. See boardSync.ts.
  board?: BoardDto;
} | null;

export type PcbControllerParams = {
  autoSyncEnabled?: boolean;
  projectId: string;
  project: PcbProjectInput;
  /// Adopt a fresh project after a server-side undo/redo, so the server-owned
  /// board and the editor agree again.
  setProject?: (project: PcbProjectInput) => void;
  libraryParts?: Array<{
    symbol_ref?: string;
    footprint_ref?: string;
    pins?: Array<{
      pin_number: string;
      pin_name: string;
      pin_type?: string;
    }>;
    footprint_model?: PcbFootprintModel;
  }>;
};
// Backend-computed pour render geometry (fill + clearance knock-outs + thermal
// spokes). The editor draws these 1:1 so it matches the SVG/Gerber output.
export type PourKnockout =
  | { kind: 'track'; x1: number; y1: number; x2: number; y2: number; width: number }
  | { kind: 'rect'; x: number; y: number; w: number; h: number }
  | { kind: 'disc'; x: number; y: number; r: number };

export type PourSpoke = { x: number; y: number; w: number; h: number };

/// A silkscreen stroke placed on the board, computed by the backend from the
/// footprints' F.SilkS / B.SilkS graphics and clipped off pads.
export type RenderSilk = {
  /// Identity of the placed part this stroke belongs to ("component_path",
  /// falling back to "component_id"), so the editor can transform it live while
  /// that part is being moved, rotated or flipped.
  partId: string;
  side: 'front' | 'back';
  width: number;
  points: Array<[number, number]>;
};

/// A window in the solder mask (already grown by the mask expansion).
export type MaskOpening =
  | { kind: 'rect'; x: number; y: number; w: number; h: number }
  | { kind: 'disc'; x: number; y: number; r: number }
  | { kind: 'polygon'; points: Array<[number, number]> };

export type RenderMask = {
  side: 'front' | 'back';
  openings: MaskOpening[];
  regions?: Array<{ outline: Array<[number, number]>; holes: Array<Array<[number, number]>> }>;
};

export type RenderPour = {
  regions?: Array<{ outline: Array<[number, number]>; holes: Array<Array<[number, number]>> }>;
  fill_stale?: boolean;
  id: string;
  net: string;
  layer: PcbLayerId;
  outline: Array<[number, number]>;
  edgeClearance: number;
  knockouts: PourKnockout[];
  spokes: PourSpoke[];
};

export function copperRegionPath(regions: NonNullable<RenderPour['regions']>): string {
  return regions.flatMap((region) => [region.outline, ...region.holes])
    .filter((ring) => ring.length >= 3)
    .map((ring) => `M${ring.map(([x,y]) => `${x},${y}`).join('L')}Z`).join('');
}
