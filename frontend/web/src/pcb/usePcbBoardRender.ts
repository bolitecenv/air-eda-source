import { useCallback, useMemo, useRef, useState } from 'react';
import type { PcbPart, RenderMask, RenderPour, RenderSilk } from './types';
import type { RenderPourEntry } from './pourEntries';
import { renderGeometryFollowingParts, type RenderCopperGraphic, type RenderPartTransform } from './partRenderTransform';

/**
 * Owns backend-rendered geometry and its exact source placements.
 * Connectivity and DRC stay backend-authoritative while part-owned
 * artwork follows live moves, rotations and side changes.
 */
export function usePcbBoardRender({
  projectId,
  parts,
}: {
  projectId: string;
  parts: readonly PcbPart[];
}) {
  // Artwork and its source placements are one frame: rebasing either one
  // before its matching response would rotate a saved stroke a second time.
  const [frame, setFrame] = useState<{ silk: RenderSilk[]; copper: RenderCopperGraphic[]; placements: RenderPartTransform[] }>({ silk: [], copper: [], placements: [] });
  const renderRequest = useRef(0);
  const [pourRender, setPourRender] = useState<RenderPour[]>([]);
  const [maskRender, setMaskRender] = useState<RenderMask[]>([]);
  const [pourEntries, setPourEntries] = useState<RenderPourEntry[]>([]);
  const [outlinePath,setOutlinePath]=useState<string|null>(null);
  const [boardOutline, setBoardOutline] = useState<Array<[number, number]>>([]);

  const refreshRender = useCallback(async () => {
    const request = ++renderRequest.current;
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/board/render-model`);
      if (!response.ok) return;
      const data = (await response.json()) as {
        pours: Array<Omit<RenderPour, 'edgeClearance'> & { edge_clearance: number }>;
        silk?: Array<RenderSilk & { part_id?: string }>;
        mask?: RenderMask[];
        copper_graphics?: RenderCopperGraphic[];
        part_transforms?: RenderPartTransform[];
        outline?: Array<[number, number]>;
        outline_path?: string|null;
        pour_entries?: RenderPourEntry[];
      };
      if (request !== renderRequest.current) return;
      setFrame({
        silk: (data.silk ?? []).map((stroke) => ({ ...stroke, partId: stroke.part_id ?? '' })),
        copper: data.copper_graphics ?? [], placements: data.part_transforms ?? [],
      });
      setMaskRender(data.mask ?? []);
      setPourEntries(data.pour_entries ?? []);
      setBoardOutline(data.outline ?? []);
      setOutlinePath(data.outline_path ?? null);
      setPourRender((data.pours ?? []).map((pour) => ({
        id: pour.id,
        net: pour.net,
        layer: pour.layer,
        outline: pour.outline,
        regions: pour.regions,
        fill_stale: pour.fill_stale,
        edgeClearance: pour.edge_clearance,
        knockouts: pour.knockouts,
        spokes: pour.spokes,
      })));
    } catch {
      // Preserve the previous authoritative render while the backend is unavailable.
    }
  }, [projectId]);

  const live = useMemo(() => renderGeometryFollowingParts(frame.silk, frame.copper, frame.placements, parts), [frame, parts]);

  return {
    copperGraphicsLive: live.copper,
    pourRender,
    pourEntries,
    silkRender: frame.silk,
    silkRenderLive: live.silk,
    maskRender,
    boardOutline,
    outlinePath,
    refreshRender,
  };
}
