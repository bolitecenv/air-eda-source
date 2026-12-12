import * as THREE from 'three';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { readStep } = vi.hoisted(() => ({ readStep: vi.fn() }));
vi.mock('./stepWorkerClient', () => ({ tessellateStep: readStep }));

describe('portable STEP models', () => {
  beforeEach(() => {
    vi.resetModules();
    readStep.mockReset().mockReturnValue({ success: true, meshes: [{
      attributes: { position: { array: [0, 0, 0, 1, 0, 0, 0, 1, 0] } },
      index: { array: [0, 1, 2] },
    }] });
  });
  afterEach(() => vi.unstubAllGlobals());

  it('uses content-addressed bytes and retains the placement transform', async () => {
    const metadata = { model_id: 'a'.repeat(64), format: 'step', offset: [1, 2, 3], scale: [1, 1, 1], rotate: [0, 0, 90] };
    const fetch = vi.fn().mockResolvedValueOnce(new Response(JSON.stringify(metadata)))
      .mockResolvedValueOnce(new Response(new Uint8Array([1, 2, 3])));
    vi.stubGlobal('fetch', fetch);
    const { loadFootprintModel } = await import('./stepModels');
    const model = await loadFootprintModel('Test:Part');
    expect(fetch.mock.calls.map(([url]) => url)).toEqual([
      '/api/v1/library/footprint-model?ref=Test%3APart', `/api/v1/models3d/${metadata.model_id}`,
    ]);
    expect(model?.object.children).toHaveLength(1);
    expect(model?.offset).toEqual(metadata.offset);
    expect(model?.rotate).toEqual(metadata.rotate);
    await loadFootprintModel('Test:Part');
    expect(readStep).toHaveBeenCalledTimes(1);
  });

  it('keeps models from different imported boards separate even when their generated footprint IDs match', async () => {
    const fetch = vi.fn(async (url: string) => new Response(url.includes('/models3d/')
      ? new Uint8Array([1]) : JSON.stringify({ model_id: 'b'.repeat(64), format: 'step' })));
    vi.stubGlobal('fetch', fetch);
    const { loadFootprintModel } = await import('./stepModels');
    const source = { source_path: '${KICAD10_3DMODEL_DIR}/Test.3dshapes/A.step',
      offset: [1, 2, 0] as [number, number, number], scale: [1, 1, 1] as [number, number, number],
      rotate: [0, 0, 0] as [number, number, number], source_rotation: 90, source_back: false };
    const a = await loadFootprintModel('KiCad:ki-1', source);
    const b = await loadFootprintModel('KiCad:ki-1', { ...source, source_path: 'Test.3dshapes/B.step', offset: [4, 5, 0] });
    expect(a?.offset).toEqual([1, 2, 0]);
    expect(b?.offset).toEqual([4, 5, 0]);
    expect(fetch.mock.calls[0][0]).toContain('source_path=%24%7B');
    expect(readStep).toHaveBeenCalledTimes(1);
    expect(a?.object).toBe(b?.object); // identical content is shared; placement transforms remain separate
  });

  it('loads the model the server chose for the board, with its placement', async () => {
    const id = 'c'.repeat(64);
    const fetch = vi.fn(async (url: string) => new Response(url.includes('/models3d/')
      ? new Uint8Array([1])
      : JSON.stringify({ models: {
        'KiCad:ki-7': { model_id: id, format: 'step', offset: [0, 0, 0.1], scale: [1, 1, 1], rotate: [0, 0, 0], source_rotation: 90, source_back: true, source: 'contributed' },
        'Vendor:NoModel': { model_id: null, note: 'none' },
      } })));
    vi.stubGlobal('fetch', fetch);
    const { fetchBoardModels, loadBoardModel } = await import('./stepModels');
    const models = await fetchBoardModels('my board');
    expect(fetch.mock.calls[0][0]).toBe('/api/v1/projects/my%20board/board/models');
    const loaded = await loadBoardModel(models!['KiCad:ki-7']);
    expect(fetch.mock.calls[1][0]).toBe(`/api/v1/models3d/${id}`);
    expect(loaded?.offset).toEqual([0, 0, 0.1]);
    expect(await loadBoardModel(models!['Vendor:NoModel'])).toBeNull();
  });

  it('reports no board map when the server cannot answer', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response('', { status: 404 })));
    const { fetchBoardModels } = await import('./stepModels');
    expect(await fetchBoardModels('p')).toBeNull();
  });

  it('returns the existing outline fallback for missing models', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response('', { status: 404 })));
    const { loadFootprintModel } = await import('./stepModels');
    expect(await loadFootprintModel('Custom:Unavailable')).toBeNull();
    expect(readStep).not.toHaveBeenCalled();
  });

  it('loads and caches server-generated parametric STEP models', async () => {
    const fetch = vi.fn().mockResolvedValue(new Response(new Uint8Array([1, 2, 3])));
    vi.stubGlobal('fetch', fetch);
    const { loadParametricModel } = await import('./stepModels');
    const a = await loadParametricModel('proj-1', 'Resistor_SMD:R_0603_1608Metric');
    const b = await loadParametricModel('proj-1', 'Resistor_SMD:R_0603_1608Metric');
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(fetch.mock.calls[0][0]).toBe('/api/v1/projects/proj-1/board/parametric-model?footprint=Resistor_SMD%3AR_0603_1608Metric');
    expect(a?.object).toBe(b?.object);
    expect(a?.offset).toEqual([0, 0, 0]);
  });

  it('fetches and caches redistributable air-eda-3d-models entries on demand', async () => {
    const sha = 'd'.repeat(64);
    const fetch = vi.fn(async (url: string) => (
      url.includes('/models3d/')
        ? new Response(new Uint8Array([1, 2, 3]))
        : new Response(JSON.stringify({ sha256: sha, cached: true }))
    ));
    vi.stubGlobal('fetch', fetch);
    const { loadRegistryModel } = await import('./stepModels');
    const meta = {
      sha256: sha,
      pack: 'air-vendor',
      bytes: 1234,
      license: 'CC0-1.0',
      offset: [0, 0, 0] as [number, number, number],
      scale: [1, 1, 1] as [number, number, number],
      rotate: [0, 0, 0] as [number, number, number],
    };
    const a = await loadRegistryModel(meta);
    const b = await loadRegistryModel(meta);
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(fetch.mock.calls[0][0]).toBe(`/api/v1/local-library/models3d-registry/fetch/${sha}`);
    expect(fetch.mock.calls[1][0]).toBe(`/api/v1/models3d/${sha}`);
    expect(a?.object).toBe(b?.object);
  });

  it('classifies metallic leads/gold vs non-metallic ceramics, epoxy, and LEDs and applies mesh colors', async () => {
    const { modelObject, stepMaterialParams } = await import('./stepModels');

    const silverLead = stepMaterialParams(new THREE.Color(0.64, 0.67, 0.71));
    expect(silverLead.metalness).toBeGreaterThan(0.5);

    const goldPin = stepMaterialParams(new THREE.Color(0.75, 0.51, 0.05));
    expect(goldPin.metalness).toBeGreaterThan(0.45);

    for (const nonMetal of [
      new THREE.Color(0.89, 0.66, 0.05), // yellow LED lens
      new THREE.Color(0.79, 0.79, 0.75), // white resistor top / ceramic
      new THREE.Color(0.48, 0.23, 0.07), // tan MLCC
      new THREE.Color(0.02, 0.02, 0.02), // dark epoxy
    ]) {
      expect(stepMaterialParams(nonMetal).metalness).toBeLessThan(0.2);
    }

    const group = modelObject({
      success: true,
      meshes: [
        {
          color: [0.64, 0.67, 0.71],
          attributes: { position: { array: [0, 0, 0, 1, 0, 0, 0, 1, 0] } },
          index: { array: [0, 1, 2] },
        },
        {
          color: [0.48, 0.23, 0.07],
          attributes: { position: { array: [0, 0, 0, 1, 0, 0, 0, 1, 0] } },
          index: { array: [0, 1, 2] },
        },
      ],
    });
    expect(group.children).toHaveLength(2);
    const mat0 = (group.children[0] as THREE.Mesh).material as THREE.MeshStandardMaterial;
    const mat1 = (group.children[1] as THREE.Mesh).material as THREE.MeshStandardMaterial;
    expect(mat0.color.r).toBeCloseTo(0.64, 2);
    expect(mat0.metalness).toBeGreaterThan(0.5);
    expect(mat1.color.r).toBeCloseTo(0.48, 2);
    expect(mat1.metalness).toBeLessThan(0.2);
  });
});
