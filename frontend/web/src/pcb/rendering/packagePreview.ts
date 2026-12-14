import * as THREE from 'three';
import type { FootprintGeometry } from '../footprints';
import { isNonPopulatedFootprint } from './pcb3dGeometry';

type Block = { x: number; y: number; z: number; w: number; h: number; depth: number; color: number };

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
    const strip = (offset: number, size: number, color: number): Block => ({
      x: x + (horizontal ? offset : 0), y: y + (horizontal ? 0 : offset), z: 0.055 + depth / 2,
      w: horizontal ? size : breadth, h: horizontal ? breadth : size, depth, color,
    });
    return [strip(0, length * 0.64, /^C/i.test(ref) ? 0xc09963 : /^L/i.test(ref) ? 0x6c7781 : 0x353944),
      ...[-1, 1].map(sign => strip(sign * length * 0.41, length * 0.18, 0xd2d7de))];
  }
  if (pads.length >= 24 && pads.every(p => !p.platedThrough && (p.round || p.shape === 'circle'))) {
    const blocks = [
      { x, y, z: 0.23, w, h, depth: 0.18, color: 0x285d51 },
      { x, y, z: 0.68, w: w * 0.95, h: h * 0.95, depth: 0.72, color: 0x38414c },
    ];
    const pin = pads.find(p => /^(A1|1)$/i.test(p.pin));
    if (pin) blocks.push({ x: x + Math.sign(pin.x + pin.w / 2 - g.bodyX - g.bodyW / 2) * w * 0.4,
      y: y - Math.sign(pin.y + pin.h / 2 - g.bodyY - g.bodyH / 2) * h * 0.4,
      z: 1.045, w: 0.32, h: 0.32, depth: 0.01, color: 0xbec7c8 });
    return blocks;
  }
  return [{ x, y, z: 0.5, w, h, depth: 1, color: /^Y\d/i.test(ref) ? 0xbac4cc : 0x596578 }];
}

export function packagePreview(count: number) {
  const material = new THREE.MeshStandardMaterial({ roughness: 0.68 });
  const geometry = new THREE.BoxGeometry(1, 1, 1);
  const mesh = new THREE.InstancedMesh(geometry, material, count * 3);
  mesh.frustumCulled = false;
  mesh.count = 0;
  const hidden = new THREE.Matrix4().makeScale(0, 0, 0);
  const ranges: [number, number][] = [];
  const add = (index: number, blocks: Block[], holder: THREE.Matrix4) => {
    ranges[index] = [mesh.count, blocks.length];
    for (const b of blocks) {
      const local = new THREE.Matrix4().makeScale(b.w, b.h, b.depth).setPosition(b.x, b.y, b.z);
      mesh.setMatrixAt(mesh.count, local.premultiply(holder));
      mesh.setColorAt(mesh.count++, new THREE.Color(b.color));
    }
  };
  const hide = (index: number) => {
    const [first, length] = ranges[index];
    for (let i = first; i < first + length; ++i) mesh.setMatrixAt(i, hidden);
    mesh.instanceMatrix.needsUpdate = true;
  };
  return { mesh, add, hide, dispose() { mesh.dispose(); geometry.dispose(); material.dispose(); } };
}
