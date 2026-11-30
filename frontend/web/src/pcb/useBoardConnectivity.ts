import { useCallback, useEffect, useRef, useState } from 'react';
import type { RenderPartTransform } from './partRenderTransform';

export type NetProgressDto = {
  net_name: string;
  required_segments: number;
  connected_segments: number;
  completion: number;
};

export type OpenConnectionDto = {
  net_name: string;
  /// "<component_id>:<pin>" of each end.
  from: string;
  to: string;
  from_x: number;
  from_y: number;
  to_x: number;
  to_y: number;
};

type BoardConnectivityDto = {
  nets: NetProgressDto[];
  open_connections: OpenConnectionDto[];
  part_transforms: RenderPartTransform[];
};

/// What the copper connects, as worked out by the backend: per-net progress and
/// the pad pairs still open (the ratsnest topology). The editor draws those
/// pairs; it does not decide them.
///
/// `revision` is any value that changes when the stored board changes — the
/// answer is refreshed, debounced, whenever it does.
export function useBoardConnectivity(projectId: string | null, revision: unknown) {
  const [frame, setFrame] = useState<BoardConnectivityDto>({nets: [], open_connections: [], part_transforms: []});
  const requestRef = useRef(0);

  const refresh = useCallback(async () => {
    if (!projectId) {
      return;
    }
    const request = requestRef.current + 1;
    requestRef.current = request;
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/board/connectivity`);
      if (!response.ok) {
        throw new Error(`${response.status}`);
      }
      const data = (await response.json()) as BoardConnectivityDto;
      // A slower earlier request must not overwrite a newer answer.
      if (requestRef.current !== request) {
        return;
      }
      setFrame({...data, part_transforms: data.part_transforms ?? []});
    } catch {
      // Leave the last known answer in place: a failed refresh should not make
      // the board look fully routed.
    }
  }, [projectId]);

  useEffect(() => {
    const timer = setTimeout(() => {
      void refresh();
    }, 300);
    return () => clearTimeout(timer);
  }, [refresh, revision]);

  return { netProgress: frame.nets, openConnections: frame.open_connections, partTransforms: frame.part_transforms, refresh };
}
