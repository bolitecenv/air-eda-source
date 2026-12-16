import { describeFailure } from '../common/messages';
import { useRef, useState } from 'react';
import { useText } from '../common/language';
import type { BoardDto } from './boardSync';
import type { PcbLayerId, PcbZone } from './types';

type Point = [number, number];

export type ZoneShape = 'rectangle' | 'polygon';

/// What a drawn zone is poured with. The server owns the fill itself.
export type ZoneSettings = {
  net: string;
  layer: PcbLayerId;
  clearance: number;
  edgeClearance: number;
  thermalRelief: boolean;
  /// Place the outline only: the zone pours no copper until it is filled.
  outlineOnly?: boolean;
};

/// A zone outline being drawn: the corners clicked so far.
export type ZoneDraft = { shape: ZoneShape; points: Point[] };

/// Clicking the first corner again (within this many board units) closes a
/// polygon, as KiCad does.
export const ZONE_CLOSE_RADIUS = 10;

/**
 * One click of the zone tool. A rectangle takes two opposite corners; a
 * polygon takes corners until the first one is clicked again or a corner is
 * double-clicked. Returns the outline once it is complete.
 */
export function zoneDraftClick(
  draft: ZoneDraft,
  point: Point,
  clickCount = 1,
): { draft: ZoneDraft; outline: Point[] | null } {
  const [x, y] = point;
  if (draft.shape === 'rectangle') {
    const first = draft.points[0];
    if (!first) return { draft: { ...draft, points: [point] }, outline: null };
    if (Math.abs(first[0] - x) < 1e-6 || Math.abs(first[1] - y) < 1e-6) {
      // A zero-width rectangle has no area; wait for a real second corner.
      return { draft, outline: null };
    }
    const outline: Point[] = [
      [first[0], first[1]],
      [x, first[1]],
      [x, y],
      [first[0], y],
    ];
    return { draft: { ...draft, points: [] }, outline };
  }
  const first = draft.points[0];
  if (draft.points.length >= 3 && first && Math.hypot(first[0] - x, first[1] - y) < ZONE_CLOSE_RADIUS) {
    return { draft: { ...draft, points: [] }, outline: draft.points };
  }
  const last = draft.points[draft.points.length - 1];
  const points = !last || Math.hypot(last[0] - x, last[1] - y) > 0.01 ? [...draft.points, point] : draft.points;
  // The second click of a double-click lands on the corner the first one
  // just added, so it closes the polygon without adding a duplicate.
  if (clickCount >= 2 && points.length >= 3) {
    return { draft: { ...draft, points: [] }, outline: points };
  }
  return { draft: { ...draft, points }, outline: null };
}

/// The outline drawn while a zone is in progress, rubber-banded to the cursor.
export function zoneDraftPreview(draft: ZoneDraft | null, cursor: { x: number; y: number } | null): Point[] {
  if (!draft || draft.points.length === 0) return [];
  if (!cursor) return draft.points;
  if (draft.shape === 'rectangle') {
    const [first] = draft.points;
    return [first, [cursor.x, first[1]], [cursor.x, cursor.y], [first[0], cursor.y]];
  }
  return [...draft.points, [cursor.x, cursor.y]];
}

/// The outline with one corner moved, for dragging an edited zone's vertex.
export function moveZoneVertex(outline: readonly Point[], index: number, point: Point): Point[] {
  return outline.map((vertex, i) => (i === index ? point : vertex));
}

/// The corners an operator edits: the outline as drawn when there is one
/// (it may reach past the board edge), otherwise the copper outline.
export function zoneEditOutline(zone: Pick<PcbZone, 'outline' | 'drawnOutline'>): Point[] {
  return (zone.drawnOutline ?? zone.outline).map(([x, y]) => [x, y] as Point);
}

function segmentDistance(p: Point, a: Point, b: Point): number {
  const dx = b[0] - a[0];
  const dy = b[1] - a[1];
  const length2 = dx * dx + dy * dy;
  const t = length2 > 0 ? Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length2)) : 0;
  return Math.hypot(p[0] - (a[0] + dx * t), p[1] - (a[1] + dy * t));
}

function insidePolygon(p: Point, polygon: readonly Point[]): boolean {
  let inside = false;
  for (let i = 0, j = polygon.length - 1; i < polygon.length; j = i++) {
    const [xi, yi] = polygon[i];
    const [xj, yj] = polygon[j];
    if ((yi > p[1]) !== (yj > p[1]) && p[0] < ((xj - xi) * (p[1] - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}

function polygonArea(polygon: readonly Point[]): number {
  let twice = 0;
  for (let i = 0, j = polygon.length - 1; i < polygon.length; j = i++) {
    twice += polygon[j][0] * polygon[i][1] - polygon[i][0] * polygon[j][1];
  }
  return Math.abs(twice) / 2;
}

/**
 * The zone a click picks, KiCad-style. A click on a zone's outline (as drawn,
 * or its copper edge) picks it; `inside` (a double-click) also picks the
 * smallest zone whose outline contains the point. A fill under the pointer is
 * not enough on its own: on a fully poured board every empty click would
 * select the pour and no marquee could start. Zones on the active layer win.
 */
export function pickZone({
  zones,
  point,
  visibleLayers,
  activeLayer,
  slack,
  inside = false,
}: {
  zones: readonly PcbZone[];
  point: { x: number; y: number };
  visibleLayers: ReadonlySet<PcbLayerId>;
  activeLayer: PcbLayerId;
  slack: number;
  inside?: boolean;
}): string | null {
  const p: Point = [point.x, point.y];
  let best: { id: string; rank: number; score: number } | null = null;
  for (const zone of zones) {
    if (!visibleLayers.has(zone.layer)) continue;
    const layerRank = zone.layer === activeLayer ? 0 : 1;
    for (const ring of [zone.drawnOutline, zone.outline]) {
      if (!ring || ring.length < 2) continue;
      let edge = Infinity;
      for (let i = 0; i < ring.length; i += 1) {
        edge = Math.min(edge, segmentDistance(p, ring[i], ring[(i + 1) % ring.length]));
      }
      if (edge <= slack) {
        const candidate = { id: zone.id, rank: layerRank, score: edge };
        if (!best || candidate.rank < best.rank || (candidate.rank === best.rank && candidate.score < best.score)) best = candidate;
      }
    }
    if (inside) {
      const ring = zone.drawnOutline ?? zone.outline;
      if (ring.length >= 3 && insidePolygon(p, ring)) {
        // Edge hits score by distance (≤ slack); containment ranks after them
        // and prefers the smallest zone, so a zone drawn inside a full pour is
        // still reachable.
        const candidate = { id: zone.id, rank: layerRank + 2, score: polygonArea(ring) };
        if (!best || candidate.rank < best.rank || (candidate.rank === best.rank && candidate.score < best.score)) best = candidate;
      }
    }
  }
  return best?.id ?? null;
}

/**
 * KiCad-style copper zones: draw a rectangle or polygon (it may reach past the
 * board edge; the server cuts it to the board), edit an existing zone's
 * corners or properties, and refill on demand. Pours are never reflowed by a
 * routing edit; the editor draws each zone's last fill until it is refilled.
 */
export function usePcbZoneTool({
  projectId,
  zones,
  applyServerBoard,
  setStatus,
  onDrawingFinished,
}: {
  projectId: string;
  zones: readonly PcbZone[];
  applyServerBoard: (board: BoardDto, status: string, recordHistory?: boolean) => void;
  setStatus: (status: string) => void;
  /** The tool hands control back (to Move) once an outline is committed. */
  onDrawingFinished: () => void;
}) {
  const uiText = useText();
  const [draft, setDraft] = useState<ZoneDraft | null>(null);
  const [settings, setSettings] = useState<ZoneSettings | null>(null);
  const [busy, setBusy] = useState(false);
  /// The zone whose corners are shown as drag handles.
  const [editingZoneId, setEditingZoneId] = useState<string | null>(null);
  const [vertexDrag, setVertexDrag] = useState<{ index: number; outline: Point[] } | null>(null);
  /// The drag as of the latest pointer event. Mouse-up can arrive before the
  /// last move has rendered, so it must not read the outline from state.
  const vertexDragRef = useRef<{ index: number; outline: Point[] } | null>(null);
  const setDrag = (next: { index: number; outline: Point[] } | null) => {
    vertexDragRef.current = next;
    setVertexDrag(next);
  };
  const base = `/api/v1/projects/${projectId}/board/pour`;

  async function post<T>(path: string, body: unknown): Promise<T> {
    const response = await fetch(`${base}${path}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
    if (!response.ok) {
      const text = await response.text();
      let message = text;
      try { message = (JSON.parse(text) as { error?: string }).error ?? text; } catch { /* plain text */ }
      throw new Error(message || `${response.status}`);
    }
    return response.json() as Promise<T>;
  }

  async function reloadBoard(status: string) {
    const response = await fetch(`/api/v1/projects/${projectId}`);
    if (!response.ok) throw new Error(`project reload ${response.status}`);
    const project = await response.json() as { board?: BoardDto };
    if (!project.board) throw new Error('server returned no board');
    applyServerBoard(project.board, status);
  }

  function begin(shape: ZoneShape, next: ZoneSettings) {
    setSettings(next);
    setDraft({ shape, points: [] });
    setEditingZoneId(null);
    setStatus(shape === 'rectangle'
      ? uiText(
        `${next.net} のベタ: 対角の2点をクリック（基板全体を囲んでも構いません）。Esc で中止`,
        `${next.net} zone: click two opposite corners (around the whole board is fine). Esc to cancel`,
      )
      : uiText(
        `${next.net} のベタ: 角を順にクリック。最初の角をクリックするかダブルクリックで閉じます。Esc で中止`,
        `${next.net} zone: click corners in order. Click first corner or double-click to close. Esc to cancel`,
      ));
  }

  /// Change the shape or pour settings of the zone being drawn. A new shape
  /// starts the outline over; new settings keep the corners clicked so far.
  function configure(patch: { shape?: ZoneShape; settings?: Partial<ZoneSettings> }) {
    if (patch.settings) setSettings((current) => (current ? { ...current, ...patch.settings } : current));
    if (patch.shape) {
      const shape = patch.shape;
      setDraft((current) => (current && current.shape !== shape ? { shape, points: [] } : current));
    }
  }

  function cancel() {
    setDraft(null);
    setDrag(null);
  }

  async function commit(outline: Point[]) {
    if (!settings) return;
    setBusy(true);
    try {
      const result = await post<{ zone_id: string }>('', {
        net: settings.net,
        layer: settings.layer,
        clearance: settings.clearance,
        edge_clearance: settings.edgeClearance,
        thermal_relief: settings.thermalRelief,
        outline,
        keep_existing: true,
        unfilled: settings.outlineOnly ?? false,
      });
      await reloadBoard(settings.outlineOnly
        ? uiText(
          `${settings.net} のベタ外形を置きました（銅はまだ入っていません。配線後に充填してください）`,
          `Placed ${settings.net} zone outline (unfilled — fill after routing)`,
        )
        : uiText(
          `${settings.net} のベタを追加して充填しました`,
          `Added and filled ${settings.net} zone`,
        ));
      setDraft(null);
      setEditingZoneId(result.zone_id);
      onDrawingFinished();
    } catch (error) {
      const reason = (error as Error).message;
      // The server names its own API call here; say which tool that is.
      setStatus(/no board outline/i.test(reason)
        ? uiText(
          'ベタを作成できません: 基板外形がありません。先に左の「Board Outline」ツールで外形を作成してください',
          'Cannot create zone: no board outline. Use the Board Outline tool on the left first',
        )
        : uiText(`ベタを作成できませんでした: ${reason}`, `Failed to create zone: ${reason}`));
      setDraft((current) => (current ? { ...current, points: [] } : current));
    } finally {
      setBusy(false);
    }
  }

  function point(x: number, y: number, clickCount = 1) {
    if (!draft || busy) return;
    const result = zoneDraftClick(draft, [x, y], clickCount);
    setDraft(result.draft);
    if (result.outline) void commit(result.outline);
  }

  /// Fill (or refill) zones. Without IDs this is B: the zones that have
  /// copper; `includeUnfilled` also fills every outline-only zone. A named
  /// outline-only zone is filled.
  async function refill(zoneIds?: string[], includeUnfilled = false) {
    setBusy(true);
    try {
      const result = await post<{ filled: number; board: BoardDto }>('/fill', {
        ...(zoneIds ? { zone_ids: zoneIds } : {}),
        include_unfilled: includeUnfilled,
      });
      applyServerBoard(result.board, uiText(`ベタを ${result.filled} 個充填しました`, `Filled ${result.filled} zone(s)`));
    } catch (error) {
      setStatus(uiText(`ベタを充填できませんでした: ${describeFailure('ja', error)}`, `Failed to fill zones: ${describeFailure('en', error)}`));
    } finally {
      setBusy(false);
    }
  }

  /// Take zones' copper out, keeping their outlines (KiCad's Unfill). Every
  /// zone when no IDs are given.
  async function unfill(zoneIds?: string[]) {
    setBusy(true);
    try {
      const result = await post<{ unfilled: number; board: BoardDto }>('/unfill', zoneIds ? { zone_ids: zoneIds } : {});
      applyServerBoard(result.board, uiText(`ベタを ${result.unfilled} 個外しました（外形は残っています）`, `Unfilled ${result.unfilled} zone(s) (outlines kept)`));
    } catch (error) {
      setStatus(uiText(`ベタを外せませんでした: ${describeFailure('ja', error)}`, `Failed to unfill zones: ${describeFailure('en', error)}`));
    } finally {
      setBusy(false);
    }
  }

  async function update(zoneId: string, patch: Partial<ZoneSettings> & { outline?: Point[] }) {
    setBusy(true);
    try {
      const result = await post<{ board: BoardDto }>('/update', {
        zone_id: zoneId,
        outline: patch.outline,
        net: patch.net,
        layer: patch.layer,
        clearance: patch.clearance,
        edge_clearance: patch.edgeClearance,
        thermal_relief: patch.thermalRelief,
      });
      applyServerBoard(result.board, uiText('ベタを更新して再充填しました', 'Updated and refilled zone'));
      return true;
    } catch (error) {
      setStatus(uiText(`ベタを変更できませんでした: ${describeFailure('ja', error)}`, `Failed to update zone: ${describeFailure('en', error)}`));
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function remove(zoneId: string) {
    try {
      await post('/remove', { zone_id: zoneId });
      if (editingZoneId === zoneId) setEditingZoneId(null);
      await reloadBoard(uiText('ベタを削除しました', 'Removed zone'));
    } catch (error) {
      setStatus(uiText(`ベタを削除できませんでした: ${describeFailure('ja', error)}`, `Failed to remove zone: ${describeFailure('en', error)}`));
    }
  }

  const editingZone = zones.find((zone) => zone.id === editingZoneId) ?? null;

  function beginVertexDrag(index: number) {
    if (!editingZone || busy) return;
    setDrag({ index, outline: zoneEditOutline(editingZone) });
  }

  function dragVertex(x: number, y: number) {
    const current = vertexDragRef.current;
    if (current) setDrag({ ...current, outline: moveZoneVertex(current.outline, current.index, [x, y]) });
  }

  async function endVertexDrag() {
    const drag = vertexDragRef.current;
    setDrag(null);
    if (!drag || !editingZone) return;
    const moved = drag.outline[drag.index];
    const original = zoneEditOutline(editingZone)[drag.index];
    if (!moved || !original || Math.hypot(moved[0] - original[0], moved[1] - original[1]) < 1e-6) return;
    await update(editingZone.id, { outline: drag.outline });
  }

  /// The edited zone's corners as currently shown (mid-drag included).
  const editingOutline: Point[] = vertexDrag?.outline
    ?? (editingZone ? zoneEditOutline(editingZone) : []);

  return {
    draft,
    settings,
    busy,
    begin,
    configure,
    cancel,
    point,
    refill,
    unfill,
    update,
    remove,
    editingZoneId,
    setEditingZoneId,
    editingOutline,
    vertexDragging: vertexDrag !== null,
    /// Read at pointer time, ahead of the render that `vertexDragging` waits for.
    isVertexDragging: () => vertexDragRef.current !== null,
    beginVertexDrag,
    dragVertex,
    endVertexDrag,
  };
}
