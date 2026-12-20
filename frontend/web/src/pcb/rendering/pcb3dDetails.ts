import * as THREE from 'three';
import { mergeGeometries } from 'three/examples/jsm/utils/BufferGeometryUtils.js';
import type { FootprintGeometry } from '../footprints';
import { isNonPlatedHole, transformFootprintPoint } from '../footprints';
import type { PcbPart } from '../types';
import { isNonPopulatedFootprint } from './pcb3dGeometry';

const SKIP_FILLET_FP = /testpoint|fiducial|mounting|npth|edge|finger/i;

function isEdgeFingerFootprint(g: FootprintGeometry): boolean {
  return (
    g.pads.length >= 8 &&
    g.bodyW > 5 * g.bodyH &&
    g.pads.every(
      (p) =>
        !p.platedThrough &&
        p.h > 3 * p.w &&
        Math.abs(p.h - g.bodyH) < 0.01 &&
        Math.abs(p.y - g.bodyY) < 0.01,
    )
  );
}

/** Build a tapered meniscus frustum representing a reflowed SMD solder fillet. */
function buildFilletPrism(
  w: number,
  h: number,
  height: number,
  shiftX: number,
  shiftY: number,
): THREE.BufferGeometry {
  const bw = (w * 0.94) / 2;
  const bh = (h * 0.94) / 2;
  const tw = (w * 0.62) / 2;
  const th = (h * 0.62) / 2;

  const b0: [number, number, number] = [-bw, -bh, 0];
  const b1: [number, number, number] = [bw, -bh, 0];
  const b2: [number, number, number] = [bw, bh, 0];
  const b3: [number, number, number] = [-bw, bh, 0];

  const t0: [number, number, number] = [-tw + shiftX, -th + shiftY, height];
  const t1: [number, number, number] = [tw + shiftX, -th + shiftY, height];
  const t2: [number, number, number] = [tw + shiftX, th + shiftY, height];
  const t3: [number, number, number] = [-tw + shiftX, th + shiftY, height];

  const positions: number[] = [];
  const quad = (
    a: [number, number, number],
    b: [number, number, number],
    c: [number, number, number],
    d: [number, number, number],
  ) => {
    positions.push(...a, ...b, ...c, ...a, ...c, ...d);
  };
  // Top face
  quad(t0, t1, t2, t3);
  // 4 sloped fillet walls
  quad(b0, b1, t1, t0);
  quad(b1, b2, t2, t1);
  quad(b2, b3, t3, t2);
  quad(b3, b0, t0, t3);

  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.Float32BufferAttribute(positions, 3));
  geo.computeVertexNormals();
  return geo;
}

/** Generate a single merged mesh of shiny tin-silver solder fillets on populated SMD pads. */
export function createSolderFilletsGroup(
  parts: PcbPart[],
  getPartFootprintGeometry: (footprintRef: string) => FootprintGeometry | null,
  mm: number,
  boardThickness: number,
): THREE.Mesh | null {
  const geometries: THREE.BufferGeometry[] = [];
  const mat4 = new THREE.Matrix4();
  const quat = new THREE.Quaternion();
  const pos = new THREE.Vector3();
  const scale = new THREE.Vector3(1, 1, 1);
  const euler = new THREE.Euler();

  for (const part of parts) {
    if (isNonPopulatedFootprint(part.footprint)) continue;
    if (/^TP\d/i.test(part.refdes) || /^FD\d/i.test(part.refdes) || /^H\d/i.test(part.refdes)) continue;
    if (SKIP_FILLET_FP.test(part.footprint)) continue;

    const geometry = getPartFootprintGeometry(part.footprint);
    if (!geometry || !geometry.pads.length || isEdgeFingerFootprint(geometry)) continue;

    const partBack = Boolean(part.flipped);
    const bodyCx = geometry.bodyX + geometry.bodyW / 2;
    const bodyCy = geometry.bodyY + geometry.bodyH / 2;

    for (const pad of geometry.pads) {
      if (pad.platedThrough || isNonPlatedHole(pad)) continue;
      const w = pad.w * mm;
      const h = pad.h * mm;
      if (w < 0.14 || h < 0.14) continue;

      const padBack = partBack !== Boolean(pad.oppositeSide);
      const local = transformFootprintPoint(geometry, part, pad.x + pad.w / 2, pad.y + pad.h / 2);
      const cx = (part.x + local.x) * mm;
      const cy = -(part.y + local.y) * mm;
      const rot = (((part.rotation ?? 0) + (part.flipped ? -(pad.angle ?? 0) : (pad.angle ?? 0))) * Math.PI) / 180;

      const height = Math.min(0.16, Math.max(0.06, Math.min(w, h) * 0.22));
      // Shift top slightly toward the component body center so meniscus climbs up the lead/end-cap.
      const padLocalDx = (bodyCx - (pad.x + pad.w / 2)) * mm;
      const padLocalDy = -(bodyCy - (pad.y + pad.h / 2)) * mm;
      const dist = Math.hypot(padLocalDx, padLocalDy);
      const shiftAmt = dist > 0.05 ? Math.min(0.12 * Math.min(w, h), 0.08) : 0;
      const shiftX = dist > 0.05 ? (padLocalDx / dist) * shiftAmt : 0;
      const shiftY = dist > 0.05 ? (padLocalDy / dist) * shiftAmt : 0;

      const prism = buildFilletPrism(w, h, height, shiftX, shiftY);
      pos.set(cx, cy, padBack ? -boardThickness - 0.01 : 0.01);
      euler.set(padBack ? Math.PI : 0, 0, -rot);
      quat.setFromEuler(euler);
      mat4.compose(pos, quat, scale);
      prism.applyMatrix4(mat4);
      geometries.push(prism);
    }
  }

  if (!geometries.length) return null;
  const merged = mergeGeometries(geometries, false);
  for (const g of geometries) g.dispose();
  if (!merged) return null;
  merged.computeBoundingSphere();

  const material = new THREE.MeshPhysicalMaterial({
    color: 0xaab3bc,
    metalness: 0.9,
    roughness: 0.24,
  });
  const mesh = new THREE.Mesh(merged, material);
  mesh.name = 'solder-fillets';
  mesh.castShadow = false;
  mesh.receiveShadow = true;
  return mesh;
}

/** Parse component value such as "47uF 16V" into a clean 2-line aluminum can stamp. */
export function parseElectrolyticLabel(valueText: string, refdes: string): [string, string] {
  const cleaned = valueText.trim();
  if (!cleaned) return [refdes || 'C', ''];
  const capMatch = cleaned.match(/^(\d+(?:\.\d+)?)\s*(?:[uµμnmp]F?|UF)?(?:[\s/,-]+(\d+(?:\.\d+)?\s*V))?/i);
  if (capMatch) {
    const val = capMatch[1];
    const volt = capMatch[2] ? capMatch[2].replace(/\s+/g, '').toUpperCase() : '';
    return [val, volt];
  }
  const parts = cleaned.split(/[\s/]+/).filter(Boolean);
  if (parts.length >= 2) return [parts[0].slice(0, 6), parts[1].slice(0, 6)];
  return [cleaned.slice(0, 6), ''];
}

export type TopMarkingKind = 'electrolytic' | 'ic';

export function classifyTopMarking(
  part: PcbPart,
  geometry: FootprintGeometry,
  localBox: THREE.Box3,
  mm: number,
): TopMarkingKind | null {
  if (localBox.isEmpty()) return null;
  const size = localBox.getSize(new THREE.Vector3());
  const minSide = Math.min(size.x, size.y);

  // Electrolytic SMD capacitor can
  if (/^C\d/i.test(part.refdes)) {
    const isNamedElec = /CP_Elec|Electrolytic|Radial|C_Elec|Alu/i.test(part.footprint);
    const isTallCylinder =
      minSide >= 3.2 &&
      Math.abs(size.x - size.y) / Math.max(size.x, size.y, 1e-4) < 0.25 &&
      size.z >= minSide * 0.65;
    if (isNamedElec || isTallCylinder) return 'electrolytic';
  }

  // IC package (QFP / QFN / SOIC / TSSOP / BGA / DFN / etc.)
  const bodyW = geometry.bodyW * mm;
  const bodyH = geometry.bodyH * mm;
  const isNamedIc =
    /^(U|IC)\d/i.test(part.refdes) ||
    /QFP|QFN|SOIC|SOP|TSSOP|BGA|LGA|VQFN|DFN/i.test(part.footprint);
  if (
    isNamedIc &&
    geometry.pads.length >= 6 &&
    Math.min(bodyW, bodyH) >= 2.2 &&
    localBox.max.z >= 0.35
  ) {
    return 'ic';
  }
  return null;
}

function detectPinCorner(geometry: FootprintGeometry): 'tl' | 'tr' | 'bl' | 'br' {
  const pin1 = geometry.pads.find((p) => /^(1|A1)$/i.test(p.pin));
  if (!pin1) return 'bl';
  const cx = geometry.bodyX + geometry.bodyW / 2;
  const cy = geometry.bodyY + geometry.bodyH / 2;
  const px = pin1.x + pin1.w / 2;
  const py = pin1.y + pin1.h / 2;
  const right = px >= cx;
  // Local Y is inverted (-y), so smaller footprint Y is top (+Y).
  const top = py <= cy;
  if (top) return right ? 'tr' : 'tl';
  return right ? 'br' : 'bl';
}

function drawElectrolyticTexture(line1: string, line2: string, cathodeSide: 'left' | 'right'): THREE.CanvasTexture | null {
  if (typeof document === 'undefined') return null;
  const size = 256;
  const canvas = document.createElement('canvas');
  canvas.width = size;
  canvas.height = size;
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  ctx.clearRect(0, 0, size, size);
  const cx = size / 2;
  const cy = size / 2;
  const r = size * 0.48;

  ctx.save();
  ctx.beginPath();
  ctx.arc(cx, cy, r, 0, Math.PI * 2);
  ctx.clip();

  // Dark charcoal polarity crescent band
  ctx.fillStyle = '#1f2329';
  if (cathodeSide === 'left') {
    ctx.fillRect(0, 0, size * 0.28, size);
  } else {
    ctx.fillRect(size * 0.72, 0, size * 0.28, size);
  }

  // Printed dark-ink value stamp
  ctx.fillStyle = '#23282e';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  const shiftX = cathodeSide === 'left' ? size * 0.08 : -size * 0.08;
  if (line2) {
    ctx.font = '600 58px system-ui, -apple-system, sans-serif';
    ctx.fillText(line1, cx + shiftX, cy - 28);
    ctx.font = '600 44px system-ui, -apple-system, sans-serif';
    ctx.fillText(line2, cx + shiftX, cy + 32);
  } else {
    ctx.font = '600 56px system-ui, -apple-system, sans-serif';
    ctx.fillText(line1, cx + shiftX, cy);
  }
  ctx.restore();

  const tex = new THREE.CanvasTexture(canvas);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.anisotropy = 4;
  tex.needsUpdate = true;
  return tex;
}

function drawIcTexture(
  line1: string,
  line2: string,
  pinCorner: 'tl' | 'tr' | 'bl' | 'br',
  large: boolean,
): THREE.CanvasTexture | null {
  if (typeof document === 'undefined') return null;
  const size = 256;
  const canvas = document.createElement('canvas');
  canvas.width = size;
  canvas.height = size;
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  ctx.clearRect(0, 0, size, size);

  // Pin-1 laser-etched dimple ring
  const pad = 34;
  const dx = pinCorner === 'tl' || pinCorner === 'bl' ? pad : size - pad;
  const dy = pinCorner === 'tl' || pinCorner === 'tr' ? pad : size - pad;
  ctx.fillStyle = 'rgba(185, 196, 206, 0.52)';
  ctx.beginPath();
  ctx.arc(dx, dy, 10, 0, Math.PI * 2);
  ctx.fill();

  // Subtle etched laser marking
  ctx.fillStyle = 'rgba(190, 200, 208, 0.48)';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.font = large ? '600 34px "IBM Plex Mono", ui-monospace, monospace' : '600 40px "IBM Plex Mono", ui-monospace, monospace';
  if (large && line2) {
    ctx.fillText(line1.slice(0, 10), size / 2, size / 2 - 22);
    ctx.font = '500 26px "IBM Plex Mono", ui-monospace, monospace';
    ctx.fillStyle = 'rgba(190, 200, 208, 0.45)';
    ctx.fillText(line2.slice(0, 12), size / 2, size / 2 + 22);
  } else {
    ctx.fillText(line1.slice(0, 10), size / 2, size / 2);
  }

  const tex = new THREE.CanvasTexture(canvas);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.anisotropy = 4;
  tex.needsUpdate = true;
  return tex;
}

export type PartMarkingResult = {
  mesh: THREE.Mesh;
  dispose: () => void;
};

/** Create an optional top marking decal (laser-etched IC text or electrolytic capacitor stamp). */
export function createPartTopMarking(
  part: PcbPart,
  geometry: FootprintGeometry,
  localBox: THREE.Box3,
  valueText: string,
  mm: number,
  textureCache?: Map<string, THREE.CanvasTexture>,
): PartMarkingResult | null {
  const kind = classifyTopMarking(part, geometry, localBox, mm);
  if (!kind) return null;

  const size = localBox.getSize(new THREE.Vector3());
  const center = localBox.getCenter(new THREE.Vector3());

  if (kind === 'electrolytic') {
    const [line1, line2] = parseElectrolyticLabel(valueText, part.refdes);
    const pad2 = geometry.pads.find((p) => p.pin === '2');
    const bodyCx = geometry.bodyX + geometry.bodyW / 2;
    const cathodeSide: 'left' | 'right' = pad2 && pad2.x + pad2.w / 2 > bodyCx ? 'right' : 'left';
    const key = `elec|${line1}|${line2}|${cathodeSide}`;
    let tex = textureCache?.get(key) ?? null;
    const owned = !tex;
    if (!tex) {
      tex = drawElectrolyticTexture(line1, line2, cathodeSide);
      if (!tex) return null;
      textureCache?.set(key, tex);
    }
    const radius = Math.min(size.x, size.y) * 0.4;
    const geo = new THREE.CircleGeometry(radius, 32);
    const mat = new THREE.MeshStandardMaterial({
      map: tex,
      transparent: true,
      roughness: 0.45,
      metalness: 0.2,
      depthWrite: false,
      polygonOffset: true,
      polygonOffsetFactor: -1,
      polygonOffsetUnits: -1,
    });
    const mesh = new THREE.Mesh(geo, mat);
    mesh.position.set(center.x, center.y, localBox.max.z + 0.015);
    return {
      mesh,
      dispose: () => {
        geo.dispose();
        mat.dispose();
        if (owned && !textureCache) tex.dispose();
      },
    };
  }

  // IC laser-etched marking
  const bodyW = geometry.bodyW * mm;
  const bodyH = geometry.bodyH * mm;
  const markW = Math.max(0.8, Math.min(size.x, bodyW) * 0.72);
  const markH = Math.max(0.8, Math.min(size.y, bodyH) * 0.72);
  const large = Math.min(markW, markH) >= 3.2;
  const fpShort = (part.footprint.split(':').pop() ?? '').replace(/[-_].*$/, '');
  const line1 = valueText.trim() || fpShort || part.refdes;
  const line2 = valueText.trim() ? part.refdes : '';
  const pinCorner = detectPinCorner(geometry);
  const key = `ic|${line1}|${line2}|${pinCorner}|${large ? 1 : 0}`;
  let tex = textureCache?.get(key) ?? null;
  const owned = !tex;
  if (!tex) {
    tex = drawIcTexture(line1, line2, pinCorner, large);
    if (!tex) return null;
    textureCache?.set(key, tex);
  }
  const geo = new THREE.PlaneGeometry(markW, markH);
  const mat = new THREE.MeshStandardMaterial({
    map: tex,
    transparent: true,
    roughness: 0.72,
    metalness: 0.08,
    depthWrite: false,
    polygonOffset: true,
    polygonOffsetFactor: -1,
    polygonOffsetUnits: -1,
  });
  const mesh = new THREE.Mesh(geo, mat);
  mesh.position.set(center.x, center.y, localBox.max.z + 0.012);
  return {
    mesh,
    dispose: () => {
      geo.dispose();
      mat.dispose();
      if (owned && !textureCache) tex.dispose();
    },
  };
}
