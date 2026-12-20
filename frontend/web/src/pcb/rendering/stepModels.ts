import { officialBytes, type OfficialStep } from './officialStep';
import * as THREE from 'three';
import type { ImportedModel3d } from '../footprints';
import { tessellateStep, type OcctMesh, type OcctResult } from './stepWorkerClient';

export type { OcctMesh, OcctResult };

export type LoadedModel = {
  object: THREE.Object3D;
  offset: [number, number, number];
  scale: [number, number, number];
  rotate: [number, number, number];
};

type ModelMeta = {
  model_id?: string;
  format: string;
  offset: [number, number, number];
  scale: [number, number, number];
  rotate: [number, number, number];
};

const cache = new Map<string, Promise<LoadedModel | null>>();
const metadata = new Map<string, Promise<ModelMeta | null>>();
const objects = new Map<string, Promise<THREE.Object3D | null>>();

async function fetchObject(url: string): Promise<THREE.Object3D | null> {
  const fileResponse = await fetch(url);
  if (!fileResponse.ok) throw new Error(`STEP HTTP ${fileResponse.status}`);
  const result = await tessellateStep(await fileResponse.arrayBuffer());
  if (!result?.success || !result.meshes?.length) return null;
  return modelObject(result);
}

async function fetchModel(footprintRef: string, imported?: ImportedModel3d): Promise<LoadedModel | null> {
  const query = imported
    ? `source_path=${encodeURIComponent(imported.source_path)}`
    : `ref=${encodeURIComponent(footprintRef)}`;
  let metaPromise = metadata.get(query);
  if (!metaPromise) {
    metaPromise = fetch(`/api/v1/library/footprint-model?${query}`).then(async response => {
      if (response.status === 404) return null;
      if (!response.ok) throw new Error(`Model HTTP ${response.status}`);
      return response.json() as Promise<ModelMeta>;
    });
    metadata.set(query, metaPromise);
    void metaPromise.catch(() => metadata.delete(query));
  }
  const meta = await metaPromise;
  if (!meta || (meta.format !== 'step' && meta.format !== 'stp')) return null;
  const url = meta.model_id
    ? `/api/v1/models3d/${encodeURIComponent(meta.model_id)}`
    : `/api/v1/kicad/footprint-model/file?${query}`;
  let objectPromise = objects.get(url);
  if (!objectPromise) {
    objectPromise = fetchObject(url); objects.set(url, objectPromise);
    void objectPromise.catch(() => objects.delete(url));
  }
  const object = await objectPromise;
  if (!object) return null;
  return { object, offset: imported?.offset ?? meta.offset, scale: imported?.scale ?? meta.scale, rotate: imported?.rotate ?? meta.rotate };
}

let cachedEpoxyGrain: THREE.DataTexture | null = null;

function getEpoxyGrainTexture(): THREE.DataTexture {
  if (cachedEpoxyGrain) return cachedEpoxyGrain;
  const size = 128;
  const data = new Uint8Array(size * size * 4);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      // Deterministic tileable micro-grain for molded IC epoxy packages.
      const n1 = Math.sin(x * 12.9898 + y * 78.233) * 43758.5453;
      const n2 = Math.sin((x + 17) * 39.3468 + (y + 31) * 11.135) * 24634.6345;
      const v = Math.round((((n1 - Math.floor(n1)) + (n2 - Math.floor(n2))) * 0.5) * 255);
      const o = (y * size + x) * 4;
      data[o] = v;
      data[o + 1] = v;
      data[o + 2] = v;
      data[o + 3] = 255;
    }
  }
  cachedEpoxyGrain = new THREE.DataTexture(data, size, size, THREE.RGBAFormat);
  cachedEpoxyGrain.wrapS = THREE.RepeatWrapping;
  cachedEpoxyGrain.wrapT = THREE.RepeatWrapping;
  cachedEpoxyGrain.minFilter = THREE.LinearMipmapLinearFilter;
  cachedEpoxyGrain.magFilter = THREE.LinearFilter;
  cachedEpoxyGrain.generateMipmaps = true;
  cachedEpoxyGrain.repeat.set(3, 3);
  cachedEpoxyGrain.userData.shared = true;
  cachedEpoxyGrain.needsUpdate = true;
  return cachedEpoxyGrain;
}

/** Derive PBR metalness/roughness from STEP linear surface colour. */
export function stepMaterialParams(color: THREE.Color): { metalness: number; roughness: number } {
  const hsl = color.getHSL({ h: 0, s: 0, l: 0 });
  // Desaturated light surfaces (silver/steel/tin leads, cans, shields).
  // Keep upper l bound at 0.74 so white ceramic / resistor tops remain non-metallic.
  if (hsl.s < 0.22 && hsl.l >= 0.42 && hsl.l <= 0.74) {
    return { metalness: 0.9, roughness: 0.22 };
  }
  // Warm gold/brass contacts (distinctly darker/warmer than saturated yellow LEDs).
  if (hsl.h >= 0.08 && hsl.h <= 0.14 && hsl.s >= 0.5 && hsl.l >= 0.34 && hsl.l <= 0.45) {
    return { metalness: 0.9, roughness: 0.24 };
  }
  // Dark molded epoxy IC / connector housings.
  if (hsl.l < 0.18 && hsl.s < 0.25) {
    return { metalness: 0.04, roughness: 0.56 };
  }
  // Warm brown MLCC ceramic bodies.
  if (hsl.h >= 0.04 && hsl.h <= 0.12 && hsl.s >= 0.25 && hsl.l >= 0.18 && hsl.l <= 0.55) {
    return { metalness: 0.05, roughness: 0.28 };
  }
  return { metalness: 0.06, roughness: 0.42 };
}

// Group triangles by colour, not by STEP face (each face used to cost a draw call).
export function modelObject(result: OcctResult): THREE.Group {
  const object = new THREE.Group();
  const grain = getEpoxyGrainTexture();
  for (const mesh of result.meshes) {
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position', new THREE.Float32BufferAttribute(mesh.attributes.position.array, 3));
    if (mesh.attributes.normal) {
      geometry.setAttribute('normal', new THREE.Float32BufferAttribute(mesh.attributes.normal.array, 3));
    }
    geometry.setIndex(mesh.index.array);
    if (!mesh.attributes.normal) {
      geometry.computeVertexNormals();
    }
    const baseColor = mesh.color
      ? new THREE.Color(mesh.color[0], mesh.color[1], mesh.color[2])
      : new THREE.Color(0x9aa6b2);
    const makeMaterial = (color: THREE.Color): THREE.MeshStandardMaterial => {
      const params = stepMaterialParams(color);
      const hsl = color.getHSL({ h: 0, s: 0, l: 0 });
      const isDarkEpoxy = hsl.l < 0.18 && hsl.s < 0.25;
      if (isDarkEpoxy) {
        return new THREE.MeshPhysicalMaterial({
          color,
          ...params,
          clearcoat: 0.08,
          clearcoatRoughness: 0.58,
          bumpMap: grain,
          bumpScale: 0.012,
        });
      }
      return new THREE.MeshStandardMaterial({
        color,
        ...params,
      });
    };

    const faces = (mesh.brep_faces ?? []).filter((face) => face.color);
    let created: THREE.Mesh;
    if (faces.length > 0) {
      const materials: THREE.Material[] = [makeMaterial(baseColor)];
      const byColor = new Map<string, number>();
      const slots = new Uint16Array(Math.floor(mesh.index.array.length / 3));
      for (const face of faces) {
        const [r, g, bl] = face.color!;
        const key = `${r},${g},${bl}`;
        let slot = byColor.get(key);
        if (slot === undefined) {
          slot = materials.length; byColor.set(key, slot);
          materials.push(makeMaterial(new THREE.Color(r, g, bl)));
        }
        slots.fill(slot, Math.max(0, face.first), Math.min(slots.length, face.last + 1));
      }
      const buckets: number[][] = materials.map(() => []);
      for (let triangle = 0; triangle < slots.length; triangle++) {
        const i = triangle * 3;
        buckets[slots[triangle]].push(mesh.index.array[i], mesh.index.array[i + 1], mesh.index.array[i + 2]);
      }
      const indices: number[] = [];
      for (let slot = 0; slot < buckets.length; slot++) {
        if (!buckets[slot].length) continue;
        geometry.addGroup(indices.length, buckets[slot].length, slot);
        for (const index of buckets[slot]) indices.push(index);
      }
      geometry.setIndex(indices);
      created = new THREE.Mesh(geometry, materials);
    } else {
      created = new THREE.Mesh(geometry, makeMaterial(baseColor));
    }
    created.castShadow = true;
    created.receiveShadow = true;
    object.add(created);
  }

  return object;
}

/// A footprint's model as the server chooses it for this board (the same
/// choice the STEP export and the board check make): bundled, or a shared
/// contribution registered onto this footprint's pads.
export type RegistryStep = {
  sha256: string;
  pack: string;
  bytes: number;
  license: string;
  offset: [number, number, number];
  scale: [number, number, number];
  rotate: [number, number, number];
};

export type BoardModel = {
  official_3d?: OfficialStep;
  registry_3d?: RegistryStep;
  model_id: string | null;
  format?: string;
  offset?: [number, number, number];
  scale?: [number, number, number];
  rotate?: [number, number, number];
  source_rotation?: number;
  source_back?: boolean;
  source?: 'bundled' | 'contributed' | 'official' | null;
  geometry?: 'model' | 'parametric' | 'none' | 'box';
  parametric_available?: boolean;
  parametric_family?: string | null;
};

/// Every footprint's model on a project's board, keyed by footprint ref, or
/// null when the server cannot say (the caller falls back to per-footprint
/// lookups).
export async function fetchBoardModels(projectId: string): Promise<Record<string, BoardModel> | null> {
  try {
    const response = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/board/models`);
    if (!response.ok) return null;
    const body = await response.json() as { models?: Record<string, BoardModel> };
    return body.models ?? null;
  } catch {
    return null;
  }
}

/// The model a board-model entry names, with its placement transform.
export async function loadBoardModel(meta: BoardModel): Promise<LoadedModel | null> {
  if (!meta.model_id) return null;
  const url = `/api/v1/models3d/${encodeURIComponent(meta.model_id)}`;
  let objectPromise = objects.get(url);
  if (!objectPromise) {
    objectPromise = fetchObject(url); objects.set(url, objectPromise);
    void objectPromise.catch(() => objects.delete(url));
  }
  const object = await objectPromise.catch(() => null);
  if (!object) return null;
  return { object, offset: meta.offset ?? [0, 0, 0], scale: meta.scale ?? [1, 1, 1], rotate: meta.rotate ?? [0, 0, 0] };
}

/// Fetch a redistributable STEP model from `bolitecenv/air-eda-3d-models` via
/// the backend's SHA-256-verified cache, then load and tessellate it.
export async function loadRegistryModel(meta: RegistryStep): Promise<LoadedModel | null> {
  const key = 'registry:' + meta.sha256;
  let promise = objects.get(key);
  if (!promise) {
    promise = (async () => {
      const fetchRes = await fetch(`/api/v1/local-library/models3d-registry/fetch/${encodeURIComponent(meta.sha256)}`, {
        method: 'POST',
      });
      if (!fetchRes.ok) return null;
      return fetchObject(`/api/v1/models3d/${encodeURIComponent(meta.sha256)}`);
    })().catch(() => null);
    objects.set(key, promise);
    void promise.then((value) => {
      if (!value && objects.get(key) === promise) objects.delete(key);
    });
  }
  const object = await promise;
  if (!object) return null;
  return { object, offset: meta.offset, scale: meta.scale, rotate: meta.rotate };
}

/// Pure-Rust parametric STEP generated on the server for a standard footprint
/// (identical geometry & colours to `export_board_3d`).
export async function loadParametricModel(projectId: string, footprintRef: string): Promise<LoadedModel | null> {
  const url = `/api/v1/projects/${encodeURIComponent(projectId)}/board/parametric-model?footprint=${encodeURIComponent(footprintRef)}`;
  let objectPromise = objects.get(url);
  if (!objectPromise) {
    objectPromise = fetchObject(url); objects.set(url, objectPromise);
    void objectPromise.catch(() => objects.delete(url));
  }
  const object = await objectPromise.catch(() => null);
  if (!object) return null;
  return { object, offset: [0, 0, 0], scale: [1, 1, 1], rotate: [0, 0, 0] };
}

/// Tessellated 3D model for a footprint, or null when the library has none.
/// Results are cached per footprint ref, so a board with many identical parts
/// only parses each STEP file once.
export function loadFootprintModel(footprintRef: string, imported?: ImportedModel3d): Promise<LoadedModel | null> {
  const key = imported ? JSON.stringify(imported) : footprintRef;
  const hit = cache.get(key);
  if (hit) {
    return hit;
  }
  const promise = fetchModel(footprintRef, imported).catch(() => { cache.delete(key); return null; });
  cache.set(key, promise);
  return promise;
}

export async function loadOfficialModel(pin: OfficialStep, allowDownload: boolean): Promise<LoadedModel | null> {
  const key = 'official:' + pin.sha256;
  let model = objects.get(key);
  if (!model) {
    model = (async () => {
      const bytes = await officialBytes(pin, allowDownload);
      if (!bytes) return null;
      const result = await tessellateStep(bytes);
      if (!result?.success || !result.meshes?.length) throw new Error('公式STEPを変換できません');
      return modelObject(result);
    })();
    objects.set(key, model);
    const clear = () => { if (objects.get(key) === model) objects.delete(key); };
    void model.then(value => { if (!value) clear(); }, clear);
  }
  const object = await model;
  return object ? { object, offset: pin.offset, scale: pin.scale, rotate: pin.rotate } : null;
}
