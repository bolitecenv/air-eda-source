import type { OfficialStep } from './rendering/officialStep';
export type FootprintPad = {
  pin: string;
  x: number;
  y: number;
  w: number;
  h: number;
  round: boolean;
  shape?: string;
  angle?: number;
  roundrectRatio?: number;
  platedThrough?: boolean;
  holeDiameter?: number;
  holeShape?: string;
  holeWidth?: number;
  holeHeight?: number;
};

/// A non-plated (NPTH) hole: the library stores it as a pad that is not
/// plated through but has a drill. It is drilled and carries no copper.
export function isNonPlatedHole(pad: Pick<FootprintPad, 'platedThrough' | 'holeWidth' | 'holeHeight'>): boolean {
  return !pad.platedThrough && (pad.holeWidth ?? 0) > 0 && (pad.holeHeight ?? 0) > 0;
}

export type FootprintGeometry = {
  width: number;
  height: number;
  /// Where the .kicad_mod's own origin lies inside this box. 3D models are
  /// authored around it, so the viewer needs it to align a model with the part.
  originX?: number;
  originY?: number;
  model3d?: ImportedModel3d;
  official3d?: OfficialStep;
  bodyX: number;
  bodyY: number;
  bodyW: number;
  bodyH: number;
  bodyRound: number;
  pads: FootprintPad[];
};

export type ImportedModel3d = {
  source_path: string;
  offset: [number, number, number];
  scale: [number, number, number];
  rotate: [number, number, number];
  source_rotation: number;
  source_back: boolean;
};

export type FootprintModelInput = {
  width: number;
  height: number;
  origin?: [number, number];
  model_3d?: ImportedModel3d;
  official_3d?: OfficialStep;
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

function toGeometry(model: FootprintModelInput): FootprintGeometry {
  return {
    width: model.width,
    height: model.height,
    originX: model.origin?.[0],
    originY: model.origin?.[1],
    official3d: model.official_3d,
    model3d: model.model_3d?.source_path ? model.model_3d : undefined,
    bodyX: model.body.x,
    bodyY: model.body.y,
    bodyW: model.body.width,
    bodyH: model.body.height,
    bodyRound: model.body.round ?? 0,
    pads: model.pads.map((pad) => ({
      pin: pad.pin,
      x: pad.x,
      y: pad.y,
      w: pad.width,
      h: pad.height,
      round: !!pad.round,
      shape: pad.shape,
      angle: pad.angle,
      roundrectRatio: pad.roundrect_rratio,
      platedThrough: pad.plated_through,
      holeDiameter: pad.hole_diameter,
      holeShape: pad.hole_shape,
      holeWidth: pad.hole_width,
      holeHeight: pad.hole_height,
    })),
  };
}

export function buildFootprintModelMap(
  libraryParts: Array<{ footprint_ref?: string; footprint_model?: FootprintModelInput }> | undefined,
): Record<string, FootprintGeometry> {
  const map: Record<string, FootprintGeometry> = {};
  for (const part of libraryParts ?? []) {
    if (!part.footprint_ref || !part.footprint_model) {
      continue;
    }
    map[part.footprint_ref] = toGeometry(part.footprint_model);
  }
  return map;
}

// Resolve real footprint geometry. Returns null when the geometry has not been
// loaded from the backend yet (or the backend is unreachable). Callers must
// treat null as "geometry unavailable — wait / show a placeholder" rather than
// substituting an approximate shape.
export function getFootprintGeometry(
  footprintName: string,
  modelMap?: Record<string, FootprintGeometry>,
): FootprintGeometry | null {
  return modelMap?.[footprintName] ?? null;
}

export function getFootprintBounds(
  footprintName: string,
  modelMap?: Record<string, FootprintGeometry>,
): { width: number; height: number } | null {
  const geometry = getFootprintGeometry(footprintName, modelMap);
  return geometry ? { width: geometry.width, height: geometry.height } : null;
}

export type PartTransform = { rotation?: number; flipped?: boolean };

// Map a footprint-local point (in the geometry's own coordinate system) to the
// part-local coordinate system after applying flip (mirror left-right) and
// rotation about the footprint centre. Matches the SVG transform used to draw
// the part: `rotate(r cx cy) translate(2cx 0) scale(-1 1)`.
export function transformFootprintPoint(
  geometry: FootprintGeometry,
  transform: PartTransform,
  lx: number,
  ly: number,
): { x: number; y: number } {
  const cx = geometry.width / 2;
  const cy = geometry.height / 2;
  const mx = transform.flipped ? geometry.width - lx : lx;
  const dx = mx - cx;
  const dy = ly - cy;
  const rad = ((transform.rotation ?? 0) * Math.PI) / 180;
  const cos = Math.cos(rad);
  const sin = Math.sin(rad);
  return { x: cx + dx * cos - dy * sin, y: cy + dx * sin + dy * cos };
}

// Axis-aligned bounding box of the footprint after flip/rotation, still in the
// part-local coordinate system (offset by the part position at the call site).
export function transformedFootprintAabb(
  geometry: FootprintGeometry,
  transform: PartTransform,
): { minX: number; minY: number; maxX: number; maxY: number } {
  const corners: Array<[number, number]> = [
    [0, 0],
    [geometry.width, 0],
    [geometry.width, geometry.height],
    [0, geometry.height],
  ];
  let minX = Number.POSITIVE_INFINITY;
  let minY = Number.POSITIVE_INFINITY;
  let maxX = Number.NEGATIVE_INFINITY;
  let maxY = Number.NEGATIVE_INFINITY;
  for (const [lx, ly] of corners) {
    const point = transformFootprintPoint(geometry, transform, lx, ly);
    minX = Math.min(minX, point.x);
    minY = Math.min(minY, point.y);
    maxX = Math.max(maxX, point.x);
    maxY = Math.max(maxY, point.y);
  }
  return { minX, minY, maxX, maxY };
}
