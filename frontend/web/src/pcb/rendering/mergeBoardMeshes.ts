import * as THREE from 'three';
import { mergeGeometries } from 'three/examples/jsm/utils/BufferGeometryUtils.js';

function materialUsesUv(material: THREE.Material): boolean {
  const m = material as THREE.MeshPhysicalMaterial;
  return Boolean(m.map || m.normalMap || m.roughnessMap || m.metalnessMap || m.clearcoatMap || m.bumpMap);
}

function disposeMaterialTextures(material: THREE.Material): void {
  const m = material as THREE.MeshPhysicalMaterial;
  const textures = [m.map, m.normalMap, m.roughnessMap, m.metalnessMap, m.clearcoatMap, m.bumpMap];
  const seen = new Set<THREE.Texture>();
  for (const texture of textures) {
    if (!texture || seen.has(texture)) continue;
    seen.add(texture);
    if (texture.userData?.shared === true) continue;
    texture.dispose();
  }
}

/** Bake board primitives into one draw per material. Board geometry is owned by
 * this view; shared cached component models must never be passed here. */
export function mergeBoardMeshes(root: THREE.Group) {
  root.updateMatrixWorld(true);
  const byMaterial = new Map<
    THREE.Material,
    { geometries: THREE.BufferGeometry[]; castShadow: boolean; receiveShadow: boolean }
  >();
  const inverse = root.matrixWorld.clone().invert();
  const originals = new Set<THREE.BufferGeometry>();
  root.traverse(object => {
    if (!(object instanceof THREE.Mesh) || Array.isArray(object.material)) return;
    const geometry = object.geometry.index ? object.geometry.toNonIndexed() : object.geometry.clone();
    geometry.applyMatrix4(inverse.clone().multiply(object.matrixWorld));
    const keepUv = materialUsesUv(object.material);
    for (const name of Object.keys(geometry.attributes)) {
      if (name !== 'position' && name !== 'normal' && !(name === 'uv' && keepUv)) geometry.deleteAttribute(name);
    }
    if (!geometry.getAttribute('normal')) geometry.computeVertexNormals();
    let entry = byMaterial.get(object.material);
    if (!entry) {
      entry = { geometries: [], castShadow: false, receiveShadow: false };
      byMaterial.set(object.material, entry);
    }
    entry.geometries.push(geometry);
    entry.castShadow = entry.castShadow || object.castShadow;
    entry.receiveShadow = entry.receiveShadow || object.receiveShadow;
    originals.add(object.geometry);
  });
  root.clear();
  for (const [material, entry] of byMaterial) {
    const merged = mergeGeometries(entry.geometries, false);
    if (!merged) throw new Error('Board geometry merge failed');
    merged.computeBoundingSphere();
    const mesh = new THREE.Mesh(merged, material);
    mesh.castShadow = entry.castShadow;
    mesh.receiveShadow = entry.receiveShadow;
    root.add(mesh);
    for (const geometry of entry.geometries) geometry.dispose();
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
    disposeMaterialTextures(material);
    material.dispose();
  }
}
