import { expect, it } from 'vitest';
import * as THREE from 'three';
import { mergeBoardMeshes, disposeBoard } from './mergeBoardMeshes';
import { modelObject } from './stepModels';

it('batches thousands of primitives without changing world bounds or materials', () => {
  const root = new THREE.Group();
  const materials = [new THREE.MeshStandardMaterial(), new THREE.MeshBasicMaterial()];
  for (let i = 0; i < 3000; i++) {
    const group = new THREE.Group(); group.position.set(i % 100, Math.floor(i / 100), i % 2);
    group.rotation.z = i * .01;
    const mesh = new THREE.Mesh(new THREE.PlaneGeometry(2, 1), materials[i % 2]);
    mesh.position.x = .4; group.add(mesh); root.add(group);
  }
  const before = new THREE.Box3().setFromObject(root, true);
  mergeBoardMeshes(root);
  const after = new THREE.Box3().setFromObject(root, true);
  expect(root.children).toHaveLength(2);
  expect(before.min.distanceTo(after.min)).toBeLessThan(.00001);
  expect(before.max.distanceTo(after.max)).toBeLessThan(.00001);
  expect(root.children.map(child => (child as THREE.Mesh).material)).toEqual(materials);
  disposeBoard(root);
});

it('groups STEP faces by colour, retaining triangles without a face colour', () => {
  const object = modelObject({success: true, meshes: [{ attributes: { position: {array: [0,0,0, 1,0,0, 0,1,0]} },
    index: {array: [0,1,2, 2,1,0, 1,2,0, 2,0,1]},
    brep_faces: [{first: 0, last: 0, color: [1,0,0]}, {first: 2, last: 2, color: [1,0,0]}],
  }]});
  const geometry = (object.children[0] as THREE.Mesh).geometry;
  expect(geometry.groups).toHaveLength(2);
  expect(geometry.index!.count).toBe(12);
  expect(Array.from(geometry.index!.array)).toEqual([2,1,0, 2,0,1, 0,1,2, 1,2,0]);
  disposeBoard(object);
});
