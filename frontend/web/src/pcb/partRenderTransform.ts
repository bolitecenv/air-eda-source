import type { PcbPart, PcbSegment, RenderSilk } from './types';
import { isBackSidePart } from './pcbHelpers';

/** Authoritative transform and footprint dimensions from the same render frame. */
export type RenderPartTransform = {
  id: string;
  component_id: string;
  component_path: string | null;
  footprint_ref: string;
  x: number;
  y: number;
  rotation: number;
  flipped: boolean;
  side: 'front' | 'back';
  width: number;
  height: number;
};
export type RenderCopperGraphic = PcbSegment & { part_id: string };

// World point → inverse saved placement → footprint local → live placement.
// Both transforms mirror first, then rotate about the resolved footprint centre.
export function remapRenderPoint(saved: RenderPartTransform, live: PcbPart, [x, y]: [number, number]): [number, number] {
  const cx = saved.width / 2;
  const cy = saved.height / 2;
  const oldAngle = saved.rotation * Math.PI / 180;
  const dx = x - saved.x - cx;
  const dy = y - saved.y - cy;
  let lx = dx * Math.cos(oldAngle) + dy * Math.sin(oldAngle);
  const ly = -dx * Math.sin(oldAngle) + dy * Math.cos(oldAngle);
  if (saved.flipped !== !!live.flipped) lx = -lx;
  const angle = (live.rotation ?? 0) * Math.PI / 180;
  return [live.x + cx + lx * Math.cos(angle) - ly * Math.sin(angle), live.y + cy + lx * Math.sin(angle) + ly * Math.cos(angle)];
}

/** Resolve physical ownership without conflating repeated module-local IDs. */
export function partTransformIndex(savedParts: readonly RenderPartTransform[], parts: readonly PcbPart[]) {
  const liveById = new Map(parts.map((part) => [part.id, part]));
  const transforms = new Map<string, { saved: RenderPartTransform; live?: PcbPart }>();
  const componentCounts = new Map<string, number>();
  for (const saved of savedParts) componentCounts.set(saved.component_id, (componentCounts.get(saved.component_id) ?? 0) + 1);
  for (const saved of savedParts) {
    const value = { saved, live: liveById.get(saved.id) };
    transforms.set(saved.id, value);
    if (saved.component_path) transforms.set(saved.component_path, value);
    if (componentCounts.get(saved.component_id) === 1) transforms.set(saved.component_id, value);
  }
  return transforms;
}

export function renderGeometryFollowingParts(
  silk: RenderSilk[], copper: RenderCopperGraphic[], savedParts: RenderPartTransform[], parts: readonly PcbPart[],
): { silk: RenderSilk[]; copper: RenderCopperGraphic[] } {
  const transforms = partTransformIndex(savedParts, parts);
  const changed = (saved: RenderPartTransform, live: PcbPart) => saved.x !== live.x || saved.y !== live.y || saved.rotation !== (live.rotation ?? 0) || saved.flipped !== !!live.flipped;
  const back = isBackSidePart;
  const swapSide = (side: 'front' | 'back'): 'front' | 'back' => side === 'front' ? 'back' : 'front';
  const swapLayer = (layer: PcbSegment['layer']): PcbSegment['layer'] => layer === 'front_copper' ? 'back_copper' : layer === 'back_copper' ? 'front_copper' : layer;
  return {
    silk: silk.flatMap((stroke) => {
      const transform = transforms.get(stroke.partId);
      if (!transform) return [stroke]; // unowned/authored board artwork
      const { saved, live } = transform;
      if (!live || live.footprint !== saved.footprint_ref) return []; // wait for replacement geometry
      if (!changed(saved, live)) return [stroke];
      return [{ ...stroke, side: (saved.side === 'back') !== back(live) ? swapSide(stroke.side) : stroke.side, points: stroke.points.map((p) => remapRenderPoint(saved, live, p)) }];
    }),
    copper: copper.flatMap((line) => {
      const transform = transforms.get(line.part_id);
      if (!transform) return [line];
      const { saved, live } = transform;
      if (!live || live.footprint !== saved.footprint_ref) return [];
      if (!changed(saved, live)) return [line];
      const [x1,y1] = remapRenderPoint(saved, live, [line.x1,line.y1]);
      const [x2,y2] = remapRenderPoint(saved, live, [line.x2,line.y2]);
      return [{ ...line, x1,y1,x2,y2, layer: (saved.side === 'back') !== back(live) ? swapLayer(line.layer) : line.layer }];
    }),
  };
}
