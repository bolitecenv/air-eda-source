import * as THREE from 'three';
import type { FootprintGeometry, FootprintPad } from '../footprints';
import { isNonPlatedHole, transformFootprintPoint } from '../footprints';
import { resolvePadShape, type RenderPad } from '../pcbHelpers';
import { traceChords } from '../traceArc';
import { ink as inkColor, type ColorSilk } from '../colorSilk';
import type { PcbLayerId, PcbPart, PcbSegment, PcbVia, RenderMask, RenderPour, RenderSilk } from '../types';
import type { Artwork } from '../Artwork';
import { clipKnockout, edgeStripKnockouts } from './pourClip';
import { surfaceVias } from './surfaceVias';
import type { BoardDrillHole } from './pcb3dGeometry';

export type SurfaceBounds = {
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
  width: number;
  height: number;
  texW: number;
  texH: number;
  pxPerMm: number;
};

export type BakeBoardFaceParams = {
  side: 'front' | 'back';
  bounds: SurfaceBounds;
  outline: THREE.Vector2[];
  parts: PcbPart[];
  traces: PcbSegment[];
  vias: PcbVia[];
  pours: RenderPour[];
  mask?: RenderMask;
  silkStrokes: RenderSilk[];
  artworks?: Artwork[];
  boardHoles: BoardDrillHole[];
  visibleLayers: Set<PcbLayerId>;
  getPartFootprintGeometry: (footprintRef: string) => FootprintGeometry | null;
  colors?: ColorSilk | null;
  mm: number;
  maxAnisotropy?: number;
};

export type BakedFaceMaterial = {
  material: THREE.MeshPhysicalMaterial;
  dispose: () => void;
};

const DEFAULT_MASK_OVER_SUB: [number, number, number] = [0x09, 0x2e, 0x19];
const DEFAULT_MASK_OVER_CU: [number, number, number] = [0x18, 0x55, 0x2d];
const DEFAULT_ENIG_GOLD: [number, number, number] = [0xc9, 0xa2, 0x4c];
const DEFAULT_EXPOSED_FR4: [number, number, number] = [0x6a, 0x52, 0x2d];
const DEFAULT_SILK_HEX = '#cfd8d4';

function clampByte(v: number): number {
  return v <= 0 ? 0 : v >= 255 ? 255 : Math.round(v);
}

function parseHexRgb(hex: string): [number, number, number] {
  const clean = hex.trim().replace(/^#/, '');
  if (/^[0-9a-f]{6}$/i.test(clean)) {
    return [
      parseInt(clean.slice(0, 2), 16),
      parseInt(clean.slice(2, 4), 16),
      parseInt(clean.slice(4, 6), 16),
    ];
  }
  if (/^[0-9a-f]{3}$/i.test(clean)) {
    return [
      parseInt(clean[0] + clean[0], 16),
      parseInt(clean[1] + clean[1], 16),
      parseInt(clean[2] + clean[2], 16),
    ];
  }
  return DEFAULT_MASK_OVER_CU;
}

/** Compute padded mm bounds and optimal power-of-4 texture resolution for a board outline. */
export function computeSurfaceBounds(
  outline: THREE.Vector2[],
  maxGpuSize = 2048,
): SurfaceBounds {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const pt of outline) {
    if (pt.x < minX) minX = pt.x;
    if (pt.y < minY) minY = pt.y;
    if (pt.x > maxX) maxX = pt.x;
    if (pt.y > maxY) maxY = pt.y;
  }
  if (!Number.isFinite(minX)) {
    minX = 0;
    minY = 0;
    maxX = 40;
    maxY = 30;
  }
  const pad = 0.2;
  minX -= pad;
  minY -= pad;
  maxX += pad;
  maxY += pad;
  const width = Math.max(1, maxX - minX);
  const height = Math.max(1, maxY - minY);
  const longest = Math.max(width, height);
  const maxTex = maxGpuSize >= 4096 && longest > 110 ? 3072 : Math.min(2048, maxGpuSize);
  const targetPxPerMm = 24;
  const scale = Math.min(maxTex / longest, Math.max(512 / longest, targetPxPerMm));
  const round4 = (n: number) => Math.max(64, Math.min(maxTex, Math.round(n / 4) * 4));
  const texW = round4(width * scale);
  const texH = round4(height * scale);
  return {
    minX,
    minY,
    maxX,
    maxY,
    width,
    height,
    texW,
    texH,
    pxPerMm: Math.min(texW / width, texH / height),
  };
}

/** Fast 2-pass separable box blur on a normalized float buffer [0, 1]. */
function boxBlurFloat(src: Float32Array, w: number, h: number, radius: number): Float32Array {
  if (radius <= 0) return src;
  const tmp = new Float32Array(w * h);
  const dst = new Float32Array(w * h);
  const r = Math.min(radius, 8);
  const diam = r * 2 + 1;

  for (let y = 0; y < h; y++) {
    const row = y * w;
    let sum = src[row] * (r + 1);
    for (let x = 1; x <= r; x++) sum += src[row + Math.min(w - 1, x)];
    for (let x = 0; x < w; x++) {
      tmp[row + x] = sum / diam;
      const outIdx = Math.max(0, x - r);
      const inIdx = Math.min(w - 1, x + r + 1);
      sum += src[row + inIdx] - src[row + outIdx];
    }
  }
  for (let x = 0; x < w; x++) {
    let sum = tmp[x] * (r + 1);
    for (let y = 1; y <= r; y++) sum += tmp[Math.min(h - 1, y) * w + x];
    for (let y = 0; y < h; y++) {
      dst[y * w + x] = sum / diam;
      const outIdx = Math.max(0, y - r);
      const inIdx = Math.min(h - 1, y + r + 1);
      sum += tmp[inIdx * w + x] - tmp[outIdx * w + x];
    }
  }
  return dst;
}

/**
 * Compute tangent-space Sobel normal RGBA bytes from a top-down canvas-ordered heightfield
 * (used with `flipY = true`, where increasing `py` corresponds to decreasing UV `v`).
 */
export function computeNormalFromHeight(
  height: Float32Array,
  w: number,
  h: number,
  strength: number,
): Uint8Array {
  const out = new Uint8Array(w * h * 4);
  for (let y = 0; y < h; y++) {
    const ym = y > 0 ? y - 1 : 0;
    const yp = y < h - 1 ? y + 1 : h - 1;
    const row = y * w;
    const rowM = ym * w;
    const rowP = yp * w;
    for (let x = 0; x < w; x++) {
      const xm = x > 0 ? x - 1 : 0;
      const xp = x < w - 1 ? x + 1 : w - 1;

      const tl = height[rowM + xm];
      const tc = height[rowM + x];
      const tr = height[rowM + xp];
      const ml = height[row + xm];
      const mr = height[row + xp];
      const bl = height[rowP + xm];
      const bc = height[rowP + x];
      const br = height[rowP + xp];

      // dH/du (right minus left)
      const dx = (tr + 2 * mr + br) - (tl + 2 * ml + bl);
      // dH/dv (up minus down; canvas y increases downward) -> negated for normal y
      // so ny = +((bottom) - (top)) * strength
      const dy = (bl + 2 * bc + br) - (tl + 2 * tc + tr);

      let nx = -dx * strength;
      let ny = dy * strength;
      let nz = 1.0;
      const invLen = 1 / Math.hypot(nx, ny, nz);
      nx *= invLen;
      ny *= invLen;
      nz *= invLen;

      const o = (row + x) * 4;
      out[o] = clampByte((nx * 0.5 + 0.5) * 255);
      out[o + 1] = clampByte((ny * 0.5 + 0.5) * 255);
      out[o + 2] = clampByte((nz * 0.5 + 0.5) * 255);
      out[o + 3] = 255;
    }
  }
  return out;
}

function makeCanvas(w: number, h: number): { canvas: HTMLCanvasElement; ctx: CanvasRenderingContext2D } | null {
  if (typeof document === 'undefined') return null;
  const canvas = document.createElement('canvas');
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext('2d', { willReadFrequently: true });
  if (!ctx) return null;
  return { canvas, ctx };
}

function configureBoardFaceTransform(ctx: CanvasRenderingContext2D, bounds: SurfaceBounds, side: 'front' | 'back') {
  const sx = bounds.texW / bounds.width;
  const sy = bounds.texH / bounds.height;
  // Front: u = (x - minX)/w, v = (y - minY)/h => px = (x - minX)*sx, py = (maxY - y)*sy
  // Back (mirrored geometry + rotation.y = PI): u = (maxX - x)/w => px = (maxX - x)*sx, py = (maxY - y)*sy
  if (side === 'front') {
    ctx.setTransform(sx, 0, 0, -sy, -bounds.minX * sx, bounds.maxY * sy);
  } else {
    ctx.setTransform(-sx, 0, 0, -sy, bounds.maxX * sx, bounds.maxY * sy);
  }
}

function tracePadPath(ctx: CanvasRenderingContext2D, pad: FootprintPad, mm: number) {
  const w = pad.w * mm;
  const h = pad.h * mm;
  const hw = w / 2;
  const hh = h / 2;
  const kind = resolvePadShape(pad as RenderPad);
  ctx.beginPath();
  if (kind === 'circle') {
    const r = Math.min(w, h) / 2;
    ctx.arc(0, 0, r, 0, Math.PI * 2);
  } else if (kind === 'oval') {
    const major = Math.max(w, h);
    const minor = Math.min(w, h);
    const r = minor / 2;
    const straight = (major - minor) / 2;
    if (w >= h) {
      ctx.arc(straight, 0, r, -Math.PI / 2, Math.PI / 2);
      ctx.arc(-straight, 0, r, Math.PI / 2, (Math.PI * 3) / 2);
    } else {
      ctx.arc(0, straight, r, 0, Math.PI);
      ctx.arc(0, -straight, r, Math.PI, Math.PI * 2);
    }
    ctx.closePath();
  } else if (kind === 'right_triangle') {
    ctx.moveTo(-hw, hh);
    ctx.lineTo(-hw, -hh);
    ctx.lineTo(hw, hh);
    ctx.closePath();
  } else if (kind === 'roundrect') {
    const r = Math.min(w, h) * Math.max(0, Math.min(0.5, pad.roundrectRatio ?? 0.25));
    if (r <= 1e-4) {
      ctx.rect(-hw, -hh, w, h);
    } else {
      ctx.moveTo(-hw + r, -hh);
      ctx.lineTo(hw - r, -hh);
      ctx.arcTo(hw, -hh, hw, -hh + r, r);
      ctx.lineTo(hw, hh - r);
      ctx.arcTo(hw, hh, hw - r, hh, r);
      ctx.lineTo(-hw + r, hh);
      ctx.arcTo(-hw, hh, -hw, hh - r, r);
      ctx.lineTo(-hw, -hh + r);
      ctx.arcTo(-hw, -hh, -hw + r, -hh, r);
      ctx.closePath();
    }
  } else {
    ctx.rect(-hw, -hh, w, h);
  }
}

function traceHolePath(ctx: CanvasRenderingContext2D, hole: BoardDrillHole) {
  const { cx, cy, width, height, rotZ } = hole;
  ctx.save();
  ctx.translate(cx, cy);
  ctx.rotate(rotZ);
  ctx.beginPath();
  if (Math.abs(width - height) < 0.005) {
    ctx.arc(0, 0, Math.min(width, height) / 2, 0, Math.PI * 2);
  } else {
    const major = Math.max(width, height);
    const minor = Math.min(width, height);
    const r = minor / 2;
    const straight = (major - minor) / 2;
    if (width >= height) {
      ctx.arc(straight, 0, r, -Math.PI / 2, Math.PI / 2);
      ctx.arc(-straight, 0, r, Math.PI / 2, (Math.PI * 3) / 2);
    } else {
      ctx.arc(0, straight, r, 0, Math.PI);
      ctx.arc(0, -straight, r, Math.PI, Math.PI * 2);
    }
    ctx.closePath();
  }
  ctx.restore();
}

function configureLinearDataTexture(tex: THREE.DataTexture, maxAnisotropy: number) {
  tex.flipY = true;
  tex.wrapS = THREE.ClampToEdgeWrapping;
  tex.wrapT = THREE.ClampToEdgeWrapping;
  tex.minFilter = THREE.LinearMipmapLinearFilter;
  tex.magFilter = THREE.LinearFilter;
  tex.generateMipmaps = true;
  tex.anisotropy = maxAnisotropy;
  tex.needsUpdate = true;
  return tex;
}

/** Bake Albedo, Normal (copper relief), Roughness/Metalness, and Clearcoat maps for one PCB face. */
export function bakeBoardFaceMaps(params: BakeBoardFaceParams): BakedFaceMaterial {
  const {
    side,
    bounds,
    parts,
    traces,
    vias,
    pours,
    mask,
    silkStrokes,
    artworks,
    boardHoles,
    visibleLayers,
    getPartFootprintGeometry,
    colors,
    mm,
    maxAnisotropy = 4,
  } = params;

  const isBack = side === 'back';
  const layerId: PcbLayerId = isBack ? 'back_copper' : 'front_copper';

  const maskOverSub = colors
    ? (parseHexRgb(colors[side].base).map((c) => clampByte(c * 0.84)) as [number, number, number])
    : DEFAULT_MASK_OVER_SUB;
  const maskOverCu = colors
    ? (parseHexRgb(colors[side].base).map((c) => clampByte(c * 1.08 + 6)) as [number, number, number])
    : DEFAULT_MASK_OVER_CU;

  const cuSurface = makeCanvas(bounds.texW, bounds.texH);
  const moSurface = makeCanvas(bounds.texW, bounds.texH);
  const skSurface = makeCanvas(bounds.texW, bounds.texH);

  // Graceful fallback for non-canvas environments (e.g. Node/jsdom tests).
  if (!cuSurface || !moSurface || !skSurface) {
    const fallbackColor = colors ? colors[side].base : '#134e2b';
    const material = new THREE.MeshPhysicalMaterial({
      color: fallbackColor,
      roughness: 0.32,
      metalness: 0.06,
      clearcoat: 0.72,
      clearcoatRoughness: 0.2,
    });
    return { material, dispose: () => material.dispose() };
  }

  const { texW: w, texH: h } = bounds;
  const cuCtx = cuSurface.ctx;
  const moCtx = moSurface.ctx;
  const skCtx = skSurface.ctx;

  // --- 1. Copper coverage canvas ---
  cuCtx.fillStyle = '#000';
  cuCtx.fillRect(0, 0, w, h);
  cuCtx.save();
  configureBoardFaceTransform(cuCtx, bounds, side);
  cuCtx.lineCap = 'round';
  cuCtx.lineJoin = 'round';

  for (const pour of pours) {
    if (!visibleLayers.has(pour.layer) || pour.layer !== layerId || pour.outline.length < 3) continue;
    if (pour.regions?.length) {
      cuCtx.fillStyle = '#fff';
      cuCtx.beginPath();
      for (const region of pour.regions) {
        if (region.outline.length >= 3) {
          cuCtx.moveTo(region.outline[0][0] * mm, -region.outline[0][1] * mm);
          for (let i = 1; i < region.outline.length; i++) {
            cuCtx.lineTo(region.outline[i][0] * mm, -region.outline[i][1] * mm);
          }
          cuCtx.closePath();
        }
        for (const hole of region.holes) {
          if (hole.length < 3) continue;
          cuCtx.moveTo(hole[0][0] * mm, -hole[0][1] * mm);
          for (let i = 1; i < hole.length; i++) {
            cuCtx.lineTo(hole[i][0] * mm, -hole[i][1] * mm);
          }
          cuCtx.closePath();
        }
      }
      cuCtx.fill('evenodd');
      continue;
    }

    // Legacy pour outline + knockouts + thermal spokes
    cuCtx.save();
    cuCtx.beginPath();
    cuCtx.moveTo(pour.outline[0][0] * mm, -pour.outline[0][1] * mm);
    for (let i = 1; i < pour.outline.length; i++) {
      cuCtx.lineTo(pour.outline[i][0] * mm, -pour.outline[i][1] * mm);
    }
    cuCtx.closePath();
    cuCtx.fillStyle = '#fff';
    cuCtx.fill();
    cuCtx.clip();

    for (const cut of [...edgeStripKnockouts(pour.outline, pour.edgeClearance), ...pour.knockouts]) {
      const clipped = clipKnockout(pour.outline, cut);
      if (clipped.kind === 'outside') continue;
      if (clipped.kind === 'region') {
        cuCtx.fillStyle = '#000';
        cuCtx.beginPath();
        cuCtx.moveTo(clipped.points[0][0] * mm, -clipped.points[0][1] * mm);
        for (let i = 1; i < clipped.points.length; i++) {
          cuCtx.lineTo(clipped.points[i][0] * mm, -clipped.points[i][1] * mm);
        }
        cuCtx.closePath();
        cuCtx.fill();
      } else if (cut.kind === 'track') {
        cuCtx.strokeStyle = '#000';
        cuCtx.lineWidth = Math.max(cut.width * mm, 0.05);
        cuCtx.beginPath();
        cuCtx.moveTo(cut.x1 * mm, -cut.y1 * mm);
        cuCtx.lineTo(cut.x2 * mm, -cut.y2 * mm);
        cuCtx.stroke();
      } else if (cut.kind === 'disc') {
        cuCtx.fillStyle = '#000';
        cuCtx.beginPath();
        cuCtx.arc(cut.x * mm, -cut.y * mm, cut.r * mm, 0, Math.PI * 2);
        cuCtx.fill();
      } else {
        cuCtx.fillStyle = '#000';
        cuCtx.fillRect(cut.x * mm, -(cut.y + cut.h) * mm, cut.w * mm, cut.h * mm);
      }
    }
    cuCtx.fillStyle = '#fff';
    for (const spoke of pour.spokes) {
      cuCtx.fillRect(spoke.x * mm, -(spoke.y + spoke.h) * mm, spoke.w * mm, spoke.h * mm);
    }
    cuCtx.restore();
  }

  // Traces
  cuCtx.strokeStyle = '#fff';
  for (const trace of traces) {
    if (!visibleLayers.has(trace.layer) || trace.layer !== layerId) continue;
    cuCtx.lineWidth = Math.max(trace.width * mm, 0.05);
    cuCtx.beginPath();
    for (const t of traceChords(trace)) {
      cuCtx.moveTo(t.x1 * mm, -t.y1 * mm);
      cuCtx.lineTo(t.x2 * mm, -t.y2 * mm);
    }
    cuCtx.stroke();
  }

  // Via lands
  const { lands } = surfaceVias(vias);
  cuCtx.fillStyle = '#fff';
  for (const { via, face, diameter, drill } of lands) {
    if (face !== layerId) continue;
    const vx = via.x * mm;
    const vy = -via.y * mm;
    cuCtx.beginPath();
    cuCtx.arc(vx, vy, (diameter * mm) / 2, 0, Math.PI * 2);
    if (drill) {
      cuCtx.arc(vx, vy, (drill * mm) / 2, 0, Math.PI * 2, true);
    }
    cuCtx.fill('evenodd');
  }

  // Pads
  cuCtx.fillStyle = '#fff';
  for (const part of parts) {
    const geometry = getPartFootprintGeometry(part.footprint);
    if (!geometry) continue;
    const partBack = Boolean(part.flipped);
    for (const pad of geometry.pads) {
      if (isNonPlatedHole(pad)) continue;
      const padBack = partBack !== Boolean(pad.oppositeSide);
      if (!pad.platedThrough && padBack !== isBack) continue;
      const local = transformFootprintPoint(geometry, part, pad.x + pad.w / 2, pad.y + pad.h / 2);
      const cx = (part.x + local.x) * mm;
      const cy = -(part.y + local.y) * mm;
      const rot = (((part.rotation ?? 0) + (part.flipped ? -(pad.angle ?? 0) : (pad.angle ?? 0))) * Math.PI) / 180;
      cuCtx.save();
      cuCtx.translate(cx, cy);
      cuCtx.rotate(-rot);
      tracePadPath(cuCtx, pad, mm);
      cuCtx.fill();
      cuCtx.restore();
    }
  }

  // Punch all drill holes clean
  cuCtx.fillStyle = '#000';
  for (const hole of boardHoles) {
    traceHolePath(cuCtx, hole);
    cuCtx.fill();
  }
  cuCtx.restore();

  // --- 2. Solder mask opening canvas (white = open / bare copper or FR4, black = coated) ---
  moCtx.fillStyle = '#000';
  moCtx.fillRect(0, 0, w, h);
  moCtx.save();
  configureBoardFaceTransform(moCtx, bounds, side);
  moCtx.fillStyle = '#fff';
  if (mask?.regions?.length) {
    for (const region of mask.regions) {
      moCtx.beginPath();
      if (region.outline.length >= 3) {
        moCtx.moveTo(region.outline[0][0] * mm, -region.outline[0][1] * mm);
        for (let i = 1; i < region.outline.length; i++) {
          moCtx.lineTo(region.outline[i][0] * mm, -region.outline[i][1] * mm);
        }
        moCtx.closePath();
      }
      for (const island of region.holes) {
        if (island.length < 3) continue;
        moCtx.moveTo(island[0][0] * mm, -island[0][1] * mm);
        for (let i = 1; i < island.length; i++) {
          moCtx.lineTo(island[i][0] * mm, -island[i][1] * mm);
        }
        moCtx.closePath();
      }
      moCtx.fill('evenodd');
    }
  } else if (mask?.openings?.length) {
    for (const opening of mask.openings) {
      if (opening.kind === 'polygon' && opening.points.length >= 3) {
        moCtx.beginPath();
        moCtx.moveTo(opening.points[0][0] * mm, -opening.points[0][1] * mm);
        for (let i = 1; i < opening.points.length; i++) {
          moCtx.lineTo(opening.points[i][0] * mm, -opening.points[i][1] * mm);
        }
        moCtx.closePath();
        moCtx.fill();
      } else if (opening.kind === 'disc') {
        moCtx.beginPath();
        moCtx.arc(opening.x * mm, -opening.y * mm, opening.r * mm, 0, Math.PI * 2);
        moCtx.fill();
      } else if (opening.kind === 'rect') {
        moCtx.fillRect(opening.x * mm, -(opening.y + opening.h) * mm, opening.w * mm, opening.h * mm);
      }
    }
  }
  moCtx.restore();

  // --- 3. Silkscreen canvas ---
  skCtx.clearRect(0, 0, w, h);
  skCtx.save();
  configureBoardFaceTransform(skCtx, bounds, side);
  skCtx.lineCap = 'round';
  skCtx.lineJoin = 'round';

  for (const art of artworks ?? []) {
    if (art.side !== side) continue;
    // Full-color image artworks render as lit MeshStandardMaterial decals on top.
    if (colors && art.original_color && /^data:image\/(svg\+xml|png|jpeg|webp);base64,/.test(art.source)) {
      continue;
    }
    skCtx.fillStyle = colors ? inkColor(colors, side, art.id) : DEFAULT_SILK_HEX;
    skCtx.beginPath();
    for (const [ring, ...holes] of art.regions) {
      if (ring.length >= 3) {
        skCtx.moveTo(ring[0][0] * mm, -ring[0][1] * mm);
        for (let i = 1; i < ring.length; i++) {
          skCtx.lineTo(ring[i][0] * mm, -ring[i][1] * mm);
        }
        skCtx.closePath();
      }
      for (const hole of holes) {
        if (hole.length < 3) continue;
        skCtx.moveTo(hole[0][0] * mm, -hole[0][1] * mm);
        for (let i = 1; i < hole.length; i++) {
          skCtx.lineTo(hole[i][0] * mm, -hole[i][1] * mm);
        }
        skCtx.closePath();
      }
    }
    skCtx.fill('evenodd');
  }

  for (const stroke of silkStrokes) {
    if (stroke.side !== side || stroke.points.length < 2) continue;
    skCtx.strokeStyle = colors ? inkColor(colors, side, stroke.partId) : DEFAULT_SILK_HEX;
    skCtx.lineWidth = Math.max(stroke.width * mm, 0.06);
    skCtx.beginPath();
    skCtx.moveTo(stroke.points[0][0] * mm, -stroke.points[0][1] * mm);
    for (let i = 1; i < stroke.points.length; i++) {
      skCtx.lineTo(stroke.points[i][0] * mm, -stroke.points[i][1] * mm);
    }
    skCtx.stroke();
  }

  // Clip silkscreen off all drill holes
  skCtx.globalCompositeOperation = 'destination-out';
  skCtx.fillStyle = '#000';
  for (const hole of boardHoles) {
    traceHolePath(skCtx, hole);
    skCtx.fill();
  }
  skCtx.restore();

  // --- 4. TypedArray PBR Composition ---
  const total = w * h;
  const cuImg = cuCtx.getImageData(0, 0, w, h).data;
  const moImg = moCtx.getImageData(0, 0, w, h).data;
  const skImg = skCtx.getImageData(0, 0, w, h).data;

  const cuFloat = new Float32Array(total);
  for (let i = 0; i < total; i++) {
    cuFloat[i] = cuImg[i * 4] / 255;
  }

  // Soft copper height simulates liquid solder mask filleting gently over 35μm traces.
  const blurRadius = Math.max(3, Math.min(6, Math.round(bounds.pxPerMm * 0.14)));
  const cuSoft = boxBlurFloat(boxBlurFloat(cuFloat, w, h, blurRadius), w, h, Math.max(2, blurRadius - 1));

  const height = new Float32Array(total);
  const albedoBytes = new Uint8Array(total * 4);
  const ormBytes = new Uint8Array(total * 4);
  const clearcoatBytes = new Uint8Array(total * 4);

  for (let y = 0; y < h; y++) {
    const row = y * w;
    for (let x = 0; x < w; x++) {
      const i = row + x;
      const o = i * 4;
      const cu = cuFloat[i];
      const cuS = cuSoft[i];
      const mo = moImg[o] / 255;
      const covered = 1 - mo;
      // Clip silkscreen off solder mask openings directly (moSurface is opaque RGB).
      const skA = (skImg[o + 3] / 255) * covered;

      // Subtle isotropic FR4 micro-grain (avoids diagonal moiré stripes at oblique camera angles).
      const hash = Math.sin(x * 12.9898 + y * 78.233) * 43758.5453;
      const microGrain = (hash - Math.floor(hash)) - 0.5;

      // Smooth heightfield for normal map (soft rounded liquid mask over copper).
      height[i] = covered * (cuS * 0.9 + skA * 0.18) + mo * (-0.24 + cu * 0.2);

      // Base masked PCB color (deep emerald over FR4, warmer richer green over copper)
      let ar = maskOverSub[0] + (maskOverCu[0] - maskOverSub[0]) * cuS;
      let ag = maskOverSub[1] + (maskOverCu[1] - maskOverSub[1]) * cuS;
      let ab = maskOverSub[2] + (maskOverCu[2] - maskOverSub[2]) * cuS;
      const grainTint = microGrain * 2.2 * (1 - cuS * 0.5);
      ar += grainTint;
      ag += grainTint;
      ab += grainTint * 0.8;

      let rough = 0.36 + microGrain * 0.025;
      let metal = 0.03 + 0.06 * cuS;
      let coat = 0.62;

      // Blend solder mask opening (ENIG gold pad or exposed FR4)
      if (mo > 0.004) {
        const openR = DEFAULT_EXPOSED_FR4[0] + (DEFAULT_ENIG_GOLD[0] - DEFAULT_EXPOSED_FR4[0]) * cu;
        const openG = DEFAULT_EXPOSED_FR4[1] + (DEFAULT_ENIG_GOLD[1] - DEFAULT_EXPOSED_FR4[1]) * cu;
        const openB = DEFAULT_EXPOSED_FR4[2] + (DEFAULT_ENIG_GOLD[2] - DEFAULT_EXPOSED_FR4[2]) * cu;
        const openRough = 0.78 + (0.22 - 0.78) * cu;
        const openMetal = 0.03 + (0.93 - 0.03) * cu;

        ar = ar * covered + openR * mo;
        ag = ag * covered + openG * mo;
        ab = ab * covered + openB * mo;
        rough = rough * covered + openRough * mo;
        metal = metal * covered + openMetal * mo;
        coat *= covered;
      }

      // Blend lit matte silkscreen on top of solder mask
      if (skA > 0.004) {
        const sr = skImg[o];
        const sg = skImg[o + 1];
        const sb = skImg[o + 2];
        ar = ar * (1 - skA) + sr * skA;
        ag = ag * (1 - skA) + sg * skA;
        ab = ab * (1 - skA) + sb * skA;
        rough = rough * (1 - skA) + 0.82 * skA;
        metal *= 1 - skA;
        coat = coat * (1 - skA) + 0.04 * skA;
      }

      albedoBytes[o] = clampByte(ar);
      albedoBytes[o + 1] = clampByte(ag);
      albedoBytes[o + 2] = clampByte(ab);
      albedoBytes[o + 3] = 255;

      // Three.js reads roughness from G and metalness from B.
      ormBytes[o] = 255;
      ormBytes[o + 1] = clampByte(rough * 255);
      ormBytes[o + 2] = clampByte(metal * 255);
      ormBytes[o + 3] = 255;

      // Three.js reads clearcoat from R (G is kept 255).
      const cc = clampByte(coat * 255);
      clearcoatBytes[o] = cc;
      clearcoatBytes[o + 1] = cc;
      clearcoatBytes[o + 2] = cc;
      clearcoatBytes[o + 3] = 255;
    }
  }

  const normalStrength = Math.max(0.65, Math.min(1.25, 0.72 + bounds.pxPerMm * 0.015));
  const normalBytes = computeNormalFromHeight(height, w, h, normalStrength);

  const albedoTex = configureLinearDataTexture(new THREE.DataTexture(albedoBytes, w, h, THREE.RGBAFormat), maxAnisotropy);
  albedoTex.colorSpace = THREE.SRGBColorSpace;
  const normalTex = configureLinearDataTexture(new THREE.DataTexture(normalBytes, w, h, THREE.RGBAFormat), maxAnisotropy);
  const ormTex = configureLinearDataTexture(new THREE.DataTexture(ormBytes, w, h, THREE.RGBAFormat), maxAnisotropy);
  const clearcoatTex = configureLinearDataTexture(new THREE.DataTexture(clearcoatBytes, w, h, THREE.RGBAFormat), maxAnisotropy);

  const material = new THREE.MeshPhysicalMaterial({
    map: albedoTex,
    normalMap: normalTex,
    normalScale: new THREE.Vector2(1.0, 1.0),
    roughnessMap: ormTex,
    roughness: 1.0,
    metalnessMap: ormTex,
    metalness: 1.0,
    clearcoatMap: clearcoatTex,
    clearcoat: 1.0,
    clearcoatRoughness: 0.28,
  });

  const dispose = () => {
    albedoTex.dispose();
    normalTex.dispose();
    ormTex.dispose();
    clearcoatTex.dispose();
    material.dispose();
  };

  return { material, dispose };
}

/** Assign planar UVs matching bakeBoardFaceMaps to a front or back ShapeGeometry. */
export function applySurfaceFaceUvs(
  geometry: THREE.BufferGeometry,
  bounds: SurfaceBounds,
  side: 'front' | 'back',
) {
  const pos = geometry.getAttribute('position');
  const uvs = new Float32Array(pos.count * 2);
  for (let i = 0; i < pos.count; i++) {
    const x = pos.getX(i);
    const y = pos.getY(i);
    const u = side === 'front'
      ? (x - bounds.minX) / bounds.width
      : (x + bounds.maxX) / bounds.width;
    const v = (y - bounds.minY) / bounds.height;
    uvs[i * 2] = u;
    uvs[i * 2 + 1] = v;
  }
  geometry.setAttribute('uv', new THREE.BufferAttribute(uvs, 2));
}

/** Build a chamfered outer perimeter bevel ring along top and bottom edges of the PCB. */
export function createBoardBevelGeometry(
  outline: THREE.Vector2[],
  boardThickness: number,
  bevelWidth = 0.09,
  bevelDepth = 0.09,
): THREE.BufferGeometry | null {
  if (outline.length < 3) return null;
  // Determine winding area to orient outward normals correctly.
  let signedArea = 0;
  for (let i = 0; i < outline.length; i++) {
    const a = outline[i];
    const b = outline[(i + 1) % outline.length];
    signedArea += a.x * b.y - b.x * a.y;
  }
  const ccw = signedArea >= 0;
  const n = outline.length;

  // Compute averaged outward miter normals at each vertex.
  const outNormals: THREE.Vector2[] = [];
  for (let i = 0; i < n; i++) {
    const prev = outline[(i - 1 + n) % n];
    const curr = outline[i];
    const next = outline[(i + 1) % n];
    const e1x = curr.x - prev.x;
    const e1y = curr.y - prev.y;
    const l1 = Math.hypot(e1x, e1y) || 1;
    const e2x = next.x - curr.x;
    const e2y = next.y - curr.y;
    const l2 = Math.hypot(e2x, e2y) || 1;
    // Right-hand outward normal of CCW edge (ex, ey) is (ey, -ex)
    const sign = ccw ? 1 : -1;
    const n1x = (e1y / l1) * sign;
    const n1y = (-e1x / l1) * sign;
    const n2x = (e2y / l2) * sign;
    const n2y = (-e2x / l2) * sign;
    let mx = n1x + n2x;
    let my = n1y + n2y;
    const ml = Math.hypot(mx, my);
    if (ml < 1e-4) {
      mx = n2x;
      my = n2y;
    } else {
      mx /= ml;
      my /= ml;
    }
    outNormals.push(new THREE.Vector2(mx, my));
  }

  const positions: number[] = [];
  const normals: number[] = [];
  const invSqrt2 = Math.SQRT1_2;

  const pushTri = (
    p0: [number, number, number],
    p1: [number, number, number],
    p2: [number, number, number],
    n0: [number, number, number],
    n1: [number, number, number],
    n2: [number, number, number],
  ) => {
    positions.push(...p0, ...p1, ...p2);
    normals.push(...n0, ...n1, ...n2);
  };

  for (let i = 0; i < n; i++) {
    const j = (i + 1) % n;
    const a = outline[i];
    const b = outline[j];
    const na = outNormals[i];
    const nb = outNormals[j];

    // Top chamfer: sits cleanly below front face (z = +0.004) out to outer wall (z = -bevelDepth)
    const tInA: [number, number, number] = [a.x - na.x * bevelWidth, a.y - na.y * bevelWidth, 0.004];
    const tInB: [number, number, number] = [b.x - nb.x * bevelWidth, b.y - nb.y * bevelWidth, 0.004];
    const tOutA: [number, number, number] = [a.x, a.y, -bevelDepth];
    const tOutB: [number, number, number] = [b.x, b.y, -bevelDepth];
    const tnA: [number, number, number] = [na.x * invSqrt2, na.y * invSqrt2, invSqrt2];
    const tnB: [number, number, number] = [nb.x * invSqrt2, nb.y * invSqrt2, invSqrt2];
    if (ccw) {
      pushTri(tInA, tOutA, tOutB, tnA, tnA, tnB);
      pushTri(tInA, tOutB, tInB, tnA, tnB, tnB);
    } else {
      pushTri(tInA, tOutB, tOutA, tnA, tnB, tnA);
      pushTri(tInA, tInB, tOutB, tnA, tnB, tnB);
    }

    // Bottom chamfer: from outer wall (z = -boardThickness + bevelDepth) in to bottom face (z = -boardThickness - 0.004)
    const bOutA: [number, number, number] = [a.x, a.y, -boardThickness + bevelDepth];
    const bOutB: [number, number, number] = [b.x, b.y, -boardThickness + bevelDepth];
    const bInA: [number, number, number] = [a.x - na.x * bevelWidth, a.y - na.y * bevelWidth, -boardThickness - 0.004];
    const bInB: [number, number, number] = [b.x - nb.x * bevelWidth, b.y - nb.y * bevelWidth, -boardThickness - 0.004];
    const bnA: [number, number, number] = [na.x * invSqrt2, na.y * invSqrt2, -invSqrt2];
    const bnB: [number, number, number] = [nb.x * invSqrt2, nb.y * invSqrt2, -invSqrt2];
    if (ccw) {
      pushTri(bOutA, bInA, bInB, bnA, bnA, bnB);
      pushTri(bOutA, bInB, bOutB, bnA, bnB, bnB);
    } else {
      pushTri(bOutA, bInB, bInA, bnA, bnB, bnA);
      pushTri(bOutA, bOutB, bInB, bnA, bnB, bnB);
    }
  }

  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.Float32BufferAttribute(positions, 3));
  geometry.setAttribute('normal', new THREE.Float32BufferAttribute(normals, 3));
  geometry.computeBoundingSphere();
  return geometry;
}

let cachedFr4Texture: THREE.DataTexture | null = null;

/** Cached warm amber-tan FR4 laminate texture (marked shared so disposeBoard skips it). */
export function createFr4EdgeMaterial(): THREE.MeshStandardMaterial {
  if (!cachedFr4Texture) {
    const w = 128;
    const h = 64;
    const data = new Uint8Array(w * h * 4);
    for (let y = 0; y < h; y++) {
      // Subtle laminate resin strata bands along Z
      const strata = Math.sin(y * 0.72) * 8 + Math.sin(y * 1.9 + 0.5) * 4;
      for (let x = 0; x < w; x++) {
        const hash = Math.sin(x * 12.9898 + y * 78.233) * 43758.5453;
        const grain = ((hash - Math.floor(hash)) - 0.5) * 14;
        const weave = Math.sin(x * 0.85) * 4;
        const o = (y * w + x) * 4;
        data[o] = clampByte(0x76 + strata + grain + weave);
        data[o + 1] = clampByte(0x5a + strata * 0.85 + grain * 0.85 + weave * 0.8);
        data[o + 2] = clampByte(0x30 + strata * 0.55 + grain * 0.6);
        data[o + 3] = 255;
      }
    }
    cachedFr4Texture = new THREE.DataTexture(data, w, h, THREE.RGBAFormat);
    cachedFr4Texture.colorSpace = THREE.SRGBColorSpace;
    cachedFr4Texture.wrapS = THREE.RepeatWrapping;
    cachedFr4Texture.wrapT = THREE.RepeatWrapping;
    cachedFr4Texture.minFilter = THREE.LinearMipmapLinearFilter;
    cachedFr4Texture.magFilter = THREE.LinearFilter;
    cachedFr4Texture.generateMipmaps = true;
    cachedFr4Texture.userData.shared = true;
    cachedFr4Texture.needsUpdate = true;
  }
  return new THREE.MeshStandardMaterial({
    map: cachedFr4Texture,
    roughness: 0.76,
    metalness: 0.04,
  });
}
