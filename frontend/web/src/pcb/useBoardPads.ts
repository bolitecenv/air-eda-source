import { useCallback, useEffect, useRef, useState } from 'react';
import type { RenderPartTransform } from './partRenderTransform';

export type BoardPadDto = {
  refdes: string;
  component_id: string;
  component_path: string | null;
  pin: string;
  net: string | null;
  x: number;
  y: number;
  w: number;
  h: number;
  side: string;
  plated: boolean;
  angle?: number;
};

type BoardPadsResponse = {
  pads: BoardPadDto[];
  part_transforms: RenderPartTransform[];
};

/// The placed pads, as the backend resolves them: world coordinates, sizes and
/// the net each belongs to (the same resolution the DRC and connectivity
/// endpoints use). The editor derives its routing/ratsnest anchors from these
/// so the screen can never disagree with the design check about where a pad is.
///
/// `revision` is any value that changes when the stored board changes — the
/// answer is refreshed, debounced, whenever it does.
export function useBoardPads(projectId: string | null, revision: unknown) {
  const [frame, setFrame] = useState<BoardPadsResponse>({pads: [], part_transforms: []});
  const requestRef = useRef(0);

  const refresh = useCallback(async () => {
    if (!projectId) {
      return;
    }
    const request = requestRef.current + 1;
    requestRef.current = request;
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/board/pads`);
      if (!response.ok) {
        throw new Error(`${response.status}`);
      }
      const data = (await response.json()) as BoardPadsResponse;
      // A slower earlier request must not overwrite a newer answer.
      if (requestRef.current !== request) {
        return;
      }
      setFrame({...data, part_transforms: data.part_transforms ?? []});
    } catch {
      // Leave the last known answer in place: a failed refresh should not make
      // the board look anchor-less.
    }
  }, [projectId]);

  useEffect(() => {
    const timer = setTimeout(() => {
      void refresh();
    }, 300);
    return () => clearTimeout(timer);
  }, [refresh, revision]);

  return { pads: frame.pads, partTransforms: frame.part_transforms, refresh };
}
