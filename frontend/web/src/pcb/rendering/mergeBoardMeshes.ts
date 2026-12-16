import * as THREE from 'three';
import { mergeGeometries } from 'three/examples/jsm/utils/BufferGeometryUtils.js';

/** Bake board primitives into one draw per material. Board geometry is owned by
 * this view; shared cached component models must never be passed here. */
export function mergeBoardMeshes(root: THREE.Group) {
  root.updateMatrixWorld(true);
  const byMaterial = new Map<THREE.Material, THREE.BufferGeometry[]>();
  const inverse = root.matrixWorld.clone().invert();
  const originals = new Set<THREE.BufferGeometry>();
  root.traverse(object => {
    if (!(object instanceof THREE.Mesh) || Array.isArray(object.material)) return;
    const geometry = object.geometry.index ? object.geometry.toNonIndexed() : object.geometry.clone();
    geometry.applyMatrix4(inverse.clone().multiply(object.matrixWorld));
    // Printed artwork also needs texture coordinates.
    for (const name of Object.keys(geometry.attributes)) if (name !== 'position' && name !== 'normal' && !(name==='uv' && object.material.map)) geometry.deleteAttribute(name);
    if (!geometry.getAttribute('normal')) geometry.computeVertexNormals();
    const geometries = byMaterial.get(object.material) ?? [];
    geometries.push(geometry); byMaterial.set(object.material, geometries);
    originals.add(object.geometry);
  });
  root.clear();
  for (const [material, geometries] of byMaterial) {
    const merged = mergeGeometries(geometries, false);
    if (!merged) throw new Error('Board geometry merge failed');
    merged.computeBoundingSphere();
    root.add(new THREE.Mesh(merged, material));
    for (const geometry of geometries) geometry.dispose();
  }
  for (const geometry of originals) geometry.dispose();
}

export function disposeBoard(root: THREE.Object3D) {
  const materials = new Set<THREE.Material>();
  root.traverse(object => {
    if (!(object instanceof THREE.Mesh)) return;
    object.geometry.dispose();
    for (const material of Array.isArray(object.material) ? object.material : [object.material]) materials.add(material);
  });
  for (const material of materials) {
    if(material instanceof THREE.MeshBasicMaterial) material.map?.dispose();
    material.dispose();
  }
}
