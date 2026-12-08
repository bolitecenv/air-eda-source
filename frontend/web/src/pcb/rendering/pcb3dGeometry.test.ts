import * as THREE from 'three';
import { describe, expect, it } from 'vitest';
import { createFallbackBody, fallbackInstanceMatrix } from './pcb3dGeometry';
import { transformFootprintPoint, type FootprintGeometry } from '../footprints';

// Deliberately asymmetric body and model origin: a centred square hides both
// cancelled rotations and applying a transformed offset a second time.
const geometry: FootprintGeometry = {
  width: 100, height: 60, originX: 10, originY: 50,
  bodyX: 20, bodyY: 5, bodyW: 60, bodyH: 20, bodyRound: 0, pads: [],
};

describe('3D fallback body alignment', () => {
  for (const flipped of [false, true]) {
    for (const rotation of [0, 45, 90, 180, 270]) {
      it(`matches the 2D body corners at ${rotation} degrees, flipped=${flipped}`, () => {
        const part = { x: 200, y: 300, rotation, flipped };
        const origin = transformFootprintPoint(geometry, part, geometry.originX!, geometry.originY!);
        const holder = new THREE.Group();
        holder.position.set((part.x + origin.x) * 0.1, -(part.y + origin.y) * 0.1, flipped ? -1.6 : 0);
        holder.rotation.z = -rotation * Math.PI / 180;
        if (flipped) holder.scale.set(-1, 1, -1);
        const material = new THREE.MeshBasicMaterial();
        const box = createFallbackBody(geometry, material, 0.1);
        holder.add(box);
        holder.updateMatrixWorld(true);

        const unit = new THREE.BoxGeometry(1, 1, 1);
        const matrix = fallbackInstanceMatrix(geometry, holder.matrixWorld, 0.1);
        const instances = Array.from({ length: unit.getAttribute('position').count }, (_, i) => new THREE.Vector3().fromBufferAttribute(unit.getAttribute('position'), i).applyMatrix4(matrix));
        const vertices = box.geometry.getAttribute('position');
        const actual = Array.from({ length: vertices.count }, (_, i) =>
          new THREE.Vector3().fromBufferAttribute(vertices, i).applyMatrix4(box.matrixWorld));
        for (const x of [20, 80]) {
          for (const y of [5, 25]) {
            const corner = transformFootprintPoint(geometry, part, x, y);
            for (const z of flipped ? [-1.6, -2.6] : [0, 1]) {
              const expected = new THREE.Vector3((part.x + corner.x) * 0.1, -(part.y + corner.y) * 0.1, z);
              expect(actual.some(v => v.distanceTo(expected) < 1e-6)).toBe(true);
              expect(instances.some(v => v.distanceTo(expected) < 1e-6)).toBe(true);
            }
          }
        }
        unit.dispose();
        box.geometry.dispose();
        material.dispose();
      });
    }
  }

  it('uses the same footprint-centre origin as the holder for older library geometry', () => {
    const material = new THREE.MeshBasicMaterial();
    const box = createFallbackBody({ ...geometry, originX: undefined, originY: undefined }, material, 0.1);
    expect(box.position.toArray()).toEqual([0, 1.5, 0.5]);
    box.geometry.dispose();
    material.dispose();
  });
});
