import { type FootprintGeometry, isNonPlatedHole, transformFootprintPoint } from '../footprints';
import { isBackSidePart, layerColor, resolvePadShape } from '../pcbHelpers';
import type { PcbPart, RenderPour } from '../types';
import { STRIDE, layerOpacity, LAYER_DIM } from './copperInstances';
import { footprintPadArtwork } from './footprintPadArtwork';

// Negative shape.z distinguishes planar geometry from traces (0) and vias
// (positive drill radius). Widths below zero denote CSS-pixel strokes.
export const RECT = -1, ELLIPSE = -2, TRIANGLE = -3, MASK = -4;
const BG = 0x05080f;
export type SurfaceBatch = {
  data: Float32Array;
  pours: { first: number; maskEnd: number; clippedEnd: number; end: number; evenOdd: boolean; outline?: RenderPour['outline']; bounds?: number[] }[];
};

function rect(out: number[], x: number, y: number, w: number, h: number, fill: number, alpha: number) {
  if (w > 0 && h > 0) out.push(x+w/2, y+h/2, w/2, h/2, 0, 0, RECT, 0, fill, 0, 0, alpha);
}

// At a reflex corner SVG uses a miter join inside the copper. Round
// clearance strokes agree only for convex outlines, where joins are clipped.
export function requiresSvgPour(plane: RenderPour) {
  if (plane.fill_stale) return true;
  if (plane.regions || !plane.edgeClearance) return false;
  const ring = plane.outline.filter(([x,y], i, points) => {
    const [u,v] = points[(i+1) % points.length];
    return x !== u || y !== v;
  });
  let direction = 0;
  return ring.some(([x,y], i) => {
    const [u,v] = ring[(i+1) % ring.length];
    const [a,b] = ring[(i+2) % ring.length];
    const turn = Math.sign((u-x)*(b-v) - (v-y)*(a-u));
    if (!direction) direction = turn;
    return turn * direction < 0;
  });
}

// Triangle fans accumulate signed winding in the stencil. This also works
// for concave outlines; saved KiCad regions use parity across all rings.
export function pourInstances(planes: readonly RenderPour[], solidLayer: string | null, focusLayer: string | null = null): SurfaceBatch {
  const out: number[] = [];
  const pours: SurfaceBatch['pours'] = [];
  for (const plane of planes) {
    const first = out.length / STRIDE;
    let left = Infinity, right = -Infinity, top = Infinity, bottom = -Infinity;
    const rings = plane.regions?.flatMap(r => [r.outline, ...r.holes]) ?? [plane.outline];
    for (const ring of rings) {
      if (ring.length < 3) continue;
      for (const [x,y] of ring) {
        left = Math.min(left,x); right = Math.max(right,x);
        top = Math.min(top,y); bottom = Math.max(bottom,y);
      }
      for (let i = 2; i < ring.length; i++) {
        out.push(...ring[0], ...ring[i-1], ...ring[i], MASK, 0, 0, 0, 0, 0);
      }
    }
    const maskEnd = out.length / STRIDE;
    if (maskEnd === first) continue;
    const fill = parseInt(layerColor(plane.layer).slice(1), 16);
    const opacity = layerOpacity(focusLayer, plane.layer);
    const solid = plane.layer === solidLayer || plane.layer === 'silkscreen' || plane.layer === 'silkscreen_back';
    // The stencil provides the exact, binary outline. Do not antialias
    // the bounding rectangle on top of it at adjacent plane seams.
    rect(out, left-1, top-1, right-left+2, bottom-top+2, fill, opacity * (solid ? 1 : 0.3));
    if (!plane.regions) {
      if (plane.edgeClearance > 0) {
        plane.outline.forEach(([x,y],i,ring) => {
          out.push(x, y, ...ring[(i+1)%ring.length], plane.edgeClearance, 0, 0, 0, BG, 0, 0, 1);
        });
      }
      for (const cut of plane.knockouts) {
        if (cut.kind === 'rect') rect(out, cut.x, cut.y, cut.w, cut.h, BG, 1);
        else if (cut.kind === 'disc' && cut.r > 0) out.push(cut.x,cut.y,cut.x,cut.y,cut.r,0,0,0,BG,0,0,1);
        else if (cut.kind === 'track') out.push(cut.x1,cut.y1,cut.x2,cut.y2,cut.width/2,0,0,0,BG,0,0,1);
      }
    }
    const clippedEnd = out.length / STRIDE;
    if (!plane.regions) for (const s of plane.spokes) rect(out, s.x,s.y,s.w,s.h,fill,opacity * (solid ? 1 : 0.9));
    const outline = rings.length === 1 ? rings[0] : undefined;
    const corners = outline?.length === 5 && outline[0][0] === outline[4][0] && outline[0][1] === outline[4][1]
      ? outline.slice(0, 4) : outline;
    // Four alternating, non-zero horizontal/vertical edges form a rectangle.
    const rectangle = corners?.length === 4 && corners.every(([x, y], i) => {
      const [u, v] = corners[(i+1)%4];
      const [a, b] = corners[(i+2)%4];
      return (x === u && y !== v && u !== a && v === b) || (x !== u && y === v && u === a && v !== b);
    });
    pours.push({ first, maskEnd, clippedEnd, end: out.length / STRIDE, evenOdd: !!plane.regions,
      outline, bounds: rectangle ? [left, top, right, bottom] : undefined });
  }
  return { data: new Float32Array(out), pours };
}

export function preparePads(parts: readonly PcbPart[], geometry: (name: string) => FootprintGeometry | null | undefined,
  front: boolean, back: boolean, backOnTop: boolean,
  focus?: { selectedParts: ReadonlySet<string>; hoveredPinNumber: string | null; layer?: string | null }) {
  const offsets = new Map<string, number[]>();
  const out: number[] = [];
  for (const part of parts) {
    const shape = geometry(part.footprint);
    if (!shape) continue;
    const rear = isBackSidePart(part);
    const layer = focus?.layer;
    const selected = focus?.selectedParts.has(part.id);
    const artwork = footprintPadArtwork(shape.pads, rear, front, back, backOnTop);
    const flip = part.flipped ? -1 : 1;
    const place = (x: number, y: number, w: number, h: number, angle: number, radius: number,
      kind: number, stroke: number, fill: number, border: number, alpha = 1, dash = 0, dim = !!layer && layer !== 'parts_name') => {
      if (w <= 0 || h <= 0) return;
      const c = transformFootprintPoint(shape, part, x, y);
      const radians = ((part.rotation ?? 0) + flip * angle) * Math.PI / 180;
      out.push(part.x+c.x, part.y+c.y, flip*w/2, h/2, radius, radians, kind, stroke, fill, border, dim ? -LAYER_DIM : dash, alpha);
    };
    if (part.locked) place(shape.width/2, shape.height/2, shape.width-2, shape.height-2, 0, 8, RECT, -1.2, 0, 0xf59e0b, 0);
    place(shape.bodyX+shape.bodyW/2, shape.bodyY+shape.bodyH/2, shape.bodyW, shape.bodyH,
      0, shape.bodyRound, RECT, selected ? -1.4 : -1, selected ? 0xd6e5f0 : rear ? 0x2563eb : 0x0f172a,
      selected ? 0xe7edf3 : rear ? 0x4d7fc4 : 0xa3b8d9,
      selected ? 0.12 : rear ? 0.18 : 0.55, rear ? 1 : 0);
    for (const pad of artwork.copper) {
      const kind = resolvePadShape(pad);
      const rearPad = !pad.platedThrough && rear !== !!pad.oppositeSide;
      const hovered = selected && String(pad.pin) === focus?.hoveredPinNumber;
      if (pad.w <= 0 || pad.h <= 0) continue;
      // Multiple copper primitives can share a pin. Index the opacity
      // field of each primitive, leaving bodies and holes untouched.
      const key = `${part.componentPath ?? part.componentId}:${String(pad.pin).trim()}`;
      const slot = out.length + 10;
      const group = offsets.get(key);
      if (group) group.push(slot);
      else offsets.set(key, [slot]);
      const fill = hovered ? 0xfef08a : selected ? (rearPad ? 0x8db5f5 : 0xf4d578)
        : pad.platedThrough ? 0xc8942f : rearPad ? 0x4d7fc4 : 0xd4a13a;
      const border = hovered ? 0xf59e0b : selected ? (rearPad ? 0xc4dbff : 0xffe7a3)
        : pad.platedThrough ? 0x7b5515 : rearPad ? 0x2b5491 : 0x8b6218;
      const size = Math.min(pad.w, pad.h);
      const radius = kind === 'roundrect' ? size*Math.max(0, Math.min(0.5, pad.roundrectRatio ?? 0.25))
        : kind === 'circle' || kind === 'oval' ? size/2 : 0;
      place(pad.x+pad.w/2, pad.y+pad.h/2, kind === 'circle' ? size : pad.w, kind === 'circle' ? size : pad.h,
        pad.angle ?? 0, radius, kind === 'right_triangle' ? TRIANGLE : RECT, artwork.compound.has(pad) ? 0 : hovered ? -1.4 : -1,
        fill, border, 1, 0, !!layer && !(pad.platedThrough ? layer.endsWith('_copper') : layer === (rearPad ? 'back_copper' : 'front_copper')));
    }
    for (const pad of shape.pads) {
      if (!pad.platedThrough && !isNonPlatedHole(pad)) continue;
      const w = Math.max(0.8, pad.holeWidth ?? pad.holeDiameter ?? Math.min(pad.w,pad.h)*0.45);
      const h = Math.max(0.8, pad.holeHeight ?? pad.holeDiameter ?? w);
      const oval = pad.holeShape ? pad.holeShape.toLowerCase() === 'oval' : Math.abs(w-h) >= 0.05;
      place(pad.x+pad.w/2, pad.y+pad.h/2, oval ? w : Math.min(w,h), oval ? h : Math.min(w,h),
        pad.angle ?? 0, 0, ELLIPSE, 0.45, BG, 0x0f172a);
    }
  }
  const normal = new Float32Array(out);
  const dimmed = normal.slice();
  for (const group of offsets.values()) for (const slot of group) dimmed[slot] = -0.16;
  return (keys: ReadonlySet<string> | null) => {
    if (!keys) return normal;
    if (!keys.size) return dimmed;
    const data = dimmed.slice();
    for (const key of keys) for (const slot of offsets.get(key) ?? []) data[slot] = normal[slot];
    return data;
  };
}
