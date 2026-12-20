import * as THREE from 'three';
import type { FootprintGeometry } from '../footprints';
import { isNonPopulatedFootprint } from './pcb3dGeometry';

type Block = { x: number; y: number; z: number; w: number; h: number; depth: number; color: number; metal?: boolean };

// Visual estimates in local footprint coordinates. Never used for output,
// clearance measurements, or when a real package model is available.
export function packageBlocks(g: FootprintGeometry, footprint: string, ref: string): Block[] {
  const pads = g.pads;
  const name = footprint.split(':').pop() ?? '';
  const fingers = pads.length >= 8 && g.bodyW > 5 * g.bodyH
    && pads.every(p => !p.platedThrough && p.h > 3 * p.w && Math.abs(p.h - g.bodyH) < 0.01 && Math.abs(p.y - g.bodyY) < 0.01);
  if (isNonPopulatedFootprint(footprint) || fingers ||
    (pads.length === 1 && pads[0].holeDiameter && /^(hole|mounting|npth)/i.test(name))) return [];
  const w = g.bodyW / 10, h = g.bodyH / 10;
  const x = (g.bodyX + g.bodyW / 2 - (g.originX ?? g.width / 2)) / 10;
  const y = -(g.bodyY + g.bodyH / 2 - (g.originY ?? g.height / 2)) / 10;
  const chip = /^[RCL]\d/i.test(ref) && pads.length === 2 && pads.every(p => !p.platedThrough);
  if (chip) {
    const horizontal = Math.abs(pads[0].x - pads[1].x) >= Math.abs(pads[0].y - pads[1].y);
    const length = (horizontal ? w : h) * 0.82;
    const breadth = (horizontal ? h : w) * 0.9;
    const depth = Math.min(1.6, breadth * (/^R/i.test(ref) ? 0.48 : 0.85));
    const strip = (offset: number, size: number, color: number, metal = false): Block => ({
      x: x + (horizontal ? offset : 0), y: y + (horizontal ? 0 : offset), z: 0.055 + depth / 2,
      w: horizontal ? size : breadth, h: horizontal ? breadth : size, depth, color, metal,
    });
    return [strip(0, length * 0.64, /^C/i.test(ref) ? 0x9e7143 : /^L/i.test(ref) ? 0x5c646c : 0x262a30, false),
      ...[-1, 1].map(sign => strip(sign * length * 0.41, length * 0.18, 0xd4d9e0, true))];
  }
  if (pads.length >= 24 && pads.every(p => !p.platedThrough && (p.round || p.shape === 'circle'))) {
    const blocks: Block[] = [
      { x, y, z: 0.23, w, h, depth: 0.18, color: 0x1d4b3f },
      { x, y, z: 0.68, w: w * 0.95, h: h * 0.95, depth: 0.72, color: 0x24282e },
    ];
    const pin = pads.find(p => /^(A1|1)$/i.test(p.pin));
    if (pin) blocks.push({ x: x + Math.sign(pin.x + pin.w / 2 - g.bodyX - g.bodyW / 2) * w * 0.4,
      y: y - Math.sign(pin.y + pin.h / 2 - g.bodyY - g.bodyH / 2) * h * 0.4,
      z: 1.045, w: 0.32, h: 0.32, depth: 0.01, color: 0xbec7c8 });
    return blocks;
  }
  const isCrystal = /^Y\d/i.test(ref);
  return [{ x, y, z: 0.5, w, h, depth: 1, color: isCrystal ? 0xcad1d8 : 0x282d34, metal: isCrystal }];
}

export function packagePreview(count: number) {
  const maxInstances = Math.max(1, count * 3);
  const bodyMaterial = new THREE.MeshStandardMaterial({ roughness: 0.52, metalness: 0.06 });
  const metalMaterial = new THREE.MeshStandardMaterial({ roughness: 0.22, metalness: 0.9 });
  const geometry = new THREE.BoxGeometry(1, 1, 1);

  const bodyMesh = new THREE.InstancedMesh(geometry, bodyMaterial, maxInstances);
  const metalMesh = new THREE.InstancedMesh(geometry, metalMaterial, maxInstances);
  bodyMesh.frustumCulled = false;
  metalMesh.frustumCulled = false;
  bodyMesh.castShadow = true;
  bodyMesh.receiveShadow = true;
  metalMesh.castShadow = true;
  metalMesh.receiveShadow = true;
  bodyMesh.count = 0;
  metalMesh.count = 0;

  const group = new THREE.Group() as THREE.Group & {
    getMatrixAt: (slot: number, matrix: THREE.Matrix4) => void;
  };
  group.name = 'fallback-packages';
  group.add(bodyMesh, metalMesh);

  const hidden = new THREE.Matrix4().makeScale(0, 0, 0);
  const refs: Array<Array<[THREE.InstancedMesh, number]>> = [];
  const ordered: Array<[THREE.InstancedMesh, number]> = [];
  group.getMatrixAt = (slot: number, matrix: THREE.Matrix4) => {
    const entry = ordered[slot];
    if (entry) entry[0].getMatrixAt(entry[1], matrix);
  };
  const add = (index: number, blocks: Block[], holder: THREE.Matrix4) => {
    const entries: Array<[THREE.InstancedMesh, number]> = [];
    for (const b of blocks) {
      const target = b.metal ? metalMesh : bodyMesh;
      const slot = target.count;
      const local = new THREE.Matrix4().makeScale(b.w, b.h, b.depth).setPosition(b.x, b.y, b.z);
      target.setMatrixAt(slot, local.premultiply(holder));
      target.setColorAt(slot, new THREE.Color(b.color));
      target.count++;
      const entry: [THREE.InstancedMesh, number] = [target, slot];
      entries.push(entry);
      ordered.push(entry);
    }
    refs[index] = entries;
  };
  const hide = (index: number) => {
    const entries = refs[index];
    if (!entries) return;
    for (const [target, slot] of entries) {
      target.setMatrixAt(slot, hidden);
      target.instanceMatrix.needsUpdate = true;
    }
  };
  return {
    mesh: group,
    add,
    hide,
    dispose() {
      bodyMesh.dispose();
      metalMesh.dispose();
      geometry.dispose();
      bodyMaterial.dispose();
      metalMaterial.dispose();
    },
  };
}
