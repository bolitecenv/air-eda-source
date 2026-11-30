import * as THREE from 'three';
import type { FootprintGeometry } from '../footprints';

/** Body in the model holder's local coordinates; the holder applies side/rotation. */
export function createFallbackBody(
  geometry: FootprintGeometry,
  material: THREE.Material,
  mmPerCanvasUnit: number,
): THREE.Mesh {
  const box = new THREE.Mesh(
    new THREE.BoxGeometry(geometry.bodyW * mmPerCanvasUnit, geometry.bodyH * mmPerCanvasUnit, 1),
    material,
  );
  box.position.set(
    (geometry.bodyX + geometry.bodyW / 2 - (geometry.originX ?? geometry.width / 2)) * mmPerCanvasUnit,
    -(geometry.bodyY + geometry.bodyH / 2 - (geometry.originY ?? geometry.height / 2)) * mmPerCanvasUnit,
    0.5,
  );
  return box;
}

/** World transform of a unit-box fallback instance, including its footprint pose. */
export function fallbackInstanceMatrix(geometry: FootprintGeometry, holder: THREE.Matrix4, mm: number): THREE.Matrix4 {
  const local = new THREE.Matrix4().compose(new THREE.Vector3(
    (geometry.bodyX + geometry.bodyW / 2 - (geometry.originX ?? geometry.width / 2)) * mm,
    -(geometry.bodyY + geometry.bodyH / 2 - (geometry.originY ?? geometry.height / 2)) * mm,
    0.5,
  ), new THREE.Quaternion(), new THREE.Vector3(geometry.bodyW * mm, geometry.bodyH * mm, 1));
  return holder.clone().multiply(local);
}
