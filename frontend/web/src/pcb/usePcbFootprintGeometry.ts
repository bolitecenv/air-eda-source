import type { OfficialStep } from './rendering/officialStep';
import { useEffect, useMemo, useState } from 'react';
import {
  buildFootprintModelMap,
  getFootprintGeometry,
  isFootprintUnassigned,
  type FootprintGeometry,
  type ImportedModel3d,
} from './footprints';
import type { PcbControllerParams, PcbPart } from './types';

export type FootprintGeometryResponse = {
  width: number;
  height: number;
  origin?: [number, number];
  model_3d?: ImportedModel3d;
  official_3d?: OfficialStep;
  body: { x: number; y: number; width: number; height: number };
  pads: Array<{
    pin: string;
    x: number;
    y: number;
    width: number;
    height: number;
    round: boolean;
    shape?: string;
    angle?: number;
    roundrect_rratio?: number;
    plated_through: boolean;
    opposite_side?: boolean;
    hole_diameter: number;
    hole_shape?: string;
    hole_width?: number;
    hole_height?: number;
  }>;
};

function fromApiGeometry(data: FootprintGeometryResponse): FootprintGeometry {
  return {
    width: data.width,
    height: data.height,
    originX: data.origin?.[0],
    originY: data.origin?.[1],
    official3d: data.official_3d,
    model3d: data.model_3d?.source_path ? data.model_3d : undefined,
    bodyX: data.body.x,
    bodyY: data.body.y,
    bodyW: data.body.width,
    bodyH: data.body.height,
    bodyRound: 0,
    pads: data.pads.map((pad) => ({
      pin: pad.pin,
      x: pad.x,
      y: pad.y,
      w: pad.width,
      h: pad.height,
      round: pad.round,
      shape: pad.shape,
      angle: pad.angle,
      roundrectRatio: pad.roundrect_rratio,
      platedThrough: pad.plated_through,
      oppositeSide: pad.opposite_side,
      holeDiameter: pad.hole_diameter,
      holeShape: pad.hole_shape,
      holeWidth: pad.hole_width,
      holeHeight: pad.hole_height,
    })),
  };
}

/**
 * Resolves library models immediately and fetches real KiCad geometry for
 * library-qualified footprints. Failed geometry stays explicit: callers can
 * show a retry state instead of silently substituting an approximate package.
 */
export function usePcbFootprintGeometry(
  parts: readonly PcbPart[],
  libraryParts: PcbControllerParams['libraryParts'],
  projectId: string | null,
  embedded?: Record<string, FootprintGeometryResponse>,
) {
  const libraryModelMap = useMemo(() => buildFootprintModelMap(libraryParts), [libraryParts]);
  const embeddedGeometry = useMemo(() => Object.fromEntries(Object.entries(embedded ?? {})
    .filter(([, value]) => value?.pads && value.body)
    .map(([ref, value]) => [ref, fromApiGeometry(value)])), [embedded]);
  const [fetched, setFetched] = useState<{ owner: string | null; geometry: Record<string, FootprintGeometry>; errors: string[] }>({ owner: projectId, geometry: {}, errors: [] });
  const [retry, setRetry] = useState(0);
  const unassignedRefdes = useMemo(() => parts.filter(part => isFootprintUnassigned(part.footprint)).map(part => part.refdes), [parts]);
  const refsKey = JSON.stringify([...new Set(parts.map(part => part.footprint).filter(ref => !isFootprintUnassigned(ref)))].sort());
  useEffect(() => {
    const controller = new AbortController();
    const refs = (JSON.parse(refsKey) as string[]).filter(ref => !embeddedGeometry[ref]);
    if (!refs.length) return;
    const results: Record<string, FootprintGeometry> = {};
    const errors: string[] = [];
    let next = 0;
    // Bound concurrent requests and publish one geometry frame. Previously every
    // individual response rebuilt the entire board (459 times for A64).
    const worker = async () => {
      while (next < refs.length && !controller.signal.aborted) {
        const ref = refs[next++];
        try {
          const response = await fetch(projectId
            ? `/api/v1/projects/${encodeURIComponent(projectId)}/library/footprint?ref=${encodeURIComponent(ref)}`
            : `/api/v1/footprints/geometry?ref=${encodeURIComponent(ref)}`, { signal: controller.signal });
          if (!response.ok) throw new Error(`HTTP ${response.status}`);
          const data = await response.json() as FootprintGeometryResponse;
          if (!data?.pads || !data.body) throw new Error('no geometry');
          results[ref] = fromApiGeometry(data);
        } catch { if (!controller.signal.aborted) errors.push(ref); }
      }
    };
    void Promise.all(Array.from({ length: Math.min(8, refs.length) }, worker)).then(() => {
      if (!controller.signal.aborted) setFetched({ owner: projectId, geometry: results, errors });
    });
    return () => controller.abort();
  }, [refsKey, projectId, embeddedGeometry, retry]);

  const retryGeometry = () => setRetry(value => value + 1);
  const footprintModelMap = useMemo(() => ({
    ...(!projectId ? libraryModelMap : {}),
    ...(fetched.owner === projectId ? fetched.geometry : {}),
    ...embeddedGeometry,
  }), [libraryModelMap, fetched, projectId, embeddedGeometry]);
  const missingGeometryRefs = useMemo(() => {
    const missing = new Set<string>();
    for (const part of parts) {
      if (!isFootprintUnassigned(part.footprint) && !getFootprintGeometry(part.footprint, footprintModelMap)) missing.add(part.footprint);
    }
    return Array.from(missing);
  }, [parts, footprintModelMap]);

  const geometryErrors = useMemo(() => fetched.owner === projectId
    ? fetched.errors.filter(ref => missingGeometryRefs.includes(ref))
    : [], [fetched, projectId, missingGeometryRefs]);
  return { footprintModelMap, unassignedRefdes, missingGeometryRefs, geometryErrors, retryGeometry };
}
