import { useCallback, useMemo } from 'react';
import type { OpenConnectionDto } from './useBoardConnectivity';
import type { BoardPadDto } from './useBoardPads';
import type { PcbPart } from './types';
import { partTransformIndex, remapRenderPoint, type RenderPartTransform } from './partRenderTransform';
import { isBackSidePart } from './pcbHelpers';

type Point = { x: number; y: number };

export type NetAnchor = {
  key: string;
  netName: string;
  componentId: string;
  componentPath?: string;
  pinNumber: string;
  x: number;
  y: number;
  padW: number;
  padH: number;
  /// "front" | "back": the side of the board the pad's part is on.
  side?: string;
  /// Plated through-hole: copper on every layer, so any layer can start here.
  plated?: boolean;
  angle?: number;
};

/** Server-resolved pad geometry following the live footprint pose. */
export type LiveBoardPad = BoardPadDto;

export type RatsnestLine = {
  key: string;
  netName: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
};

export type RatsnestLabel = { key: string; netName: string; x: number; y: number };

export function resolveLiveBoardPads(
  pads: readonly BoardPadDto[],
  parts: readonly PcbPart[],
  savedTransforms: readonly RenderPartTransform[],
): LiveBoardPad[] {
  const transforms = partTransformIndex(savedTransforms, parts);
  return pads.map((pad) => {
    const transform = transforms.get(pad.component_path ?? pad.component_id);
    if (!transform?.live || transform.live.footprint !== transform.saved.footprint_ref) return pad;
    const [x, y] = remapRenderPoint(transform.saved, transform.live, [pad.x, pad.y]);
    return { ...pad, x, y, side: isBackSidePart(transform.live) ? 'back' : 'front' };
  });
}

/** Preserve the server's open pad pairs; transform each endpoint from its own
 * response's pose. Pads and connectivity may arrive in either order after save. */
export function ratsnestFollowingParts(
  openConnections: readonly OpenConnectionDto[],
  parts: readonly PcbPart[],
  savedTransforms: readonly RenderPartTransform[],
): RatsnestLine[] {
  const transforms = partTransformIndex(savedTransforms, parts);
  const follow = (token: string, x: number, y: number): Point => {
    const owner = token.slice(0, token.lastIndexOf(':'));
    const transform = transforms.get(owner);
    if (!transform?.live || transform.live.footprint !== transform.saved.footprint_ref) return {x, y};
    const [liveX, liveY] = remapRenderPoint(transform.saved, transform.live, [x, y]);
    return {x: liveX, y: liveY};
  };
  return openConnections.map((connection, index) => {
    const from = follow(connection.from, connection.from_x, connection.from_y);
    const to = follow(connection.to, connection.to_x, connection.to_y);
    return {
      key: `${connection.net_name}-${index}`,
      netName: connection.net_name,
      x1: from.x, y1: from.y, x2: to.x, y2: to.y,
    };
  });
}

/** Convert only persisted, server-resolved pads into routing targets. */
export function boardPadsToNetAnchors(pads: readonly BoardPadDto[]): NetAnchor[] {
  return pads.flatMap((pad) => {
    if (!pad.net) return [];
    return [{
      key: `${pad.component_path ?? pad.component_id}:${pad.pin.trim()}`,
      netName: pad.net,
      componentId: pad.component_id,
      componentPath: pad.component_path ?? undefined,
      pinNumber: pad.pin.trim(),
      x: pad.x,
      y: pad.y,
      padW: pad.w,
      side: pad.side,
      plated: pad.plated,
      padH: pad.h,
      angle: pad.angle,
    }];
  });
}

/**
 * Projects server-authoritative pads and open connections into the editor.
 * Drag-adjusted pads are presentation-only; routing targets always use the
 * persisted pad geometry so an unsaved footprint move cannot affect a route.
 */
export function usePcbConnectivityGeometry({
  pads,
  parts,
  padTransforms,
  connectionTransforms,
  openConnections,
  pendingStart,
  pendingRouteNetName,
}: {
  pads: readonly BoardPadDto[];
  parts: readonly PcbPart[];
  padTransforms: readonly RenderPartTransform[];
  connectionTransforms: readonly RenderPartTransform[];
  openConnections: readonly OpenConnectionDto[];
  pendingStart: Point | null;
  pendingRouteNetName: string | null;
}) {
  const livePads = useMemo(
    () => resolveLiveBoardPads(pads, parts, padTransforms),
    [pads, parts, padTransforms],
  );
  const netAnchors = useMemo(() => boardPadsToNetAnchors(pads), [pads]);

  const routingNetName = pendingStart ? pendingRouteNetName : null;
  const routingAnchors = useMemo(
    () => (routingNetName ? netAnchors.filter((anchor) => anchor.netName === routingNetName) : []),
    [netAnchors, routingNetName],
  );
  // Keep topology server-owned while each response independently follows the
  // current footprint pose, including rotation and flip during a drag.
  const ratsnestLines = useMemo(
    () => ratsnestFollowingParts(openConnections, parts, connectionTransforms),
    [openConnections, parts, connectionTransforms],
  );
  const ratsnestLabels = useMemo<RatsnestLabel[]>(() => {
    const anchorsByNet = new Map<string, NetAnchor[]>();
    for (const anchor of netAnchors) {
      const anchors = anchorsByNet.get(anchor.netName) ?? [];
      anchors.push(anchor);
      anchorsByNet.set(anchor.netName, anchors);
    }
    return Array.from(anchorsByNet, ([netName, anchors]) => ({
      key: `label-${netName}`,
      netName,
      x: anchors.reduce((sum, anchor) => sum + anchor.x, 0) / anchors.length + 6,
      y: anchors.reduce((sum, anchor) => sum + anchor.y, 0) / anchors.length - 6,
    })).sort((left, right) => left.netName.localeCompare(right.netName));
  }, [netAnchors]);
  const nearestAnchor = useCallback((x: number, y: number, radius = 14): NetAnchor | null => {
    let closest: NetAnchor | null = null;
    let closestDistance = radius;
    for (const anchor of netAnchors) {
      const distance = Math.hypot(anchor.x - x, anchor.y - y);
      if (distance <= closestDistance) {
        closest = anchor;
        closestDistance = distance;
      }
    }
    return closest;
  }, [netAnchors]);

  return { livePads, netAnchors, routingNetName, routingAnchors, ratsnestLines, ratsnestLabels, nearestAnchor };
}
