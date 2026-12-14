import { intersectsTrace } from './rendering/paintWindow';
import { traceChords, traceDistance } from './traceArc';
import { useState } from 'react';
import type { BoardTextDto } from './boardSync';
import { isEditableText, textBounds, textLayerId } from './rendering/pcbText';
import type {
  PcbPart,
  PcbSelected,
  PcbSegment,
  PcbSelectionFilter,
  PcbVia,
} from './types';
import { distancePointToSegment, pointInBox, segmentIntersectsBox } from './pcbGeometry';
import { isBackSidePart } from './pcbHelpers';
import type { SegmentEndpoint } from '../common/routing';

type Point = { x: number; y: number };
type Box = { x1: number; y1: number; x2: number; y2: number };
type SelectedItem = Exclude<PcbSelected, null>;

/// How far outside an item's copper a click still picks it, in screen pixels.
const PICK_SLACK_PX = 4;
/// How far outside an item's copper a click still counts as *on* it. A
/// 0.15 mm track is barely a pixel wide at 1x, and pointer coordinates arrive
/// rounded to whole pixels, so "exactly on the copper" alone would let the
/// footprint underneath win most clicks aimed at the track.
const ON_ITEM_PX = 2;

type DragState = {
  mode: 'move' | 'select' | 'endpoint';
  selected?: SelectedItem;
  /// Snapshot of all items carried by this drag gesture (footprints, tracks, vias, drawings, texts).
  movingItems?: SelectedItem[];
  endpointTarget?: { kind: 'trace' | 'drawing'; id: string; endpoint: SegmentEndpoint };
  lastX?: number;
  lastY?: number;
  startX?: number;
  startY?: number;
  currentX?: number;
  currentY?: number;
  /// Shift held at the press: the marquee adds to what was already selected.
  additive?: boolean;
  historyToken?: string;
  changed?: boolean;
  lockNotified?: boolean;
};

const sameItem = (a: SelectedItem, b: SelectedItem) => a.kind === b.kind && a.id === b.id;

/** Selection, marquee and drag interaction over the current board snapshot. */
export function usePcbSelectionInteraction({
  parts,
  traces,
  drawings,
  texts,
  vias,
  visibleLayers,
  activeLayer,
  copperVisible,
  selectionFilter,
  partBounds,
  isPartShown,
  markDirty,
  finishBoardGesture,
  translateSelectedItem,
  moveSegmentEndpoint,
  onLockedPartDrag,
}: {
  parts: readonly PcbPart[];
  traces: readonly PcbSegment[];
  drawings: readonly PcbSegment[];
  texts: readonly BoardTextDto[];
  vias: readonly PcbVia[];
  visibleLayers: ReadonlySet<string>;
  /// Preferred when tracks on two layers are both under the pointer.
  activeLayer: string;
  copperVisible: boolean;
  selectionFilter: PcbSelectionFilter;
  partBounds: (part: PcbPart) => Box;
  /// Whether the part's side is shown: a hidden side's parts cannot be picked.
  isPartShown: (part: PcbPart) => boolean;
  markDirty: (gestureToken?: string) => void;
  finishBoardGesture: () => void;
  translateSelectedItem: (selected: SelectedItem, selectedItems: readonly SelectedItem[], dx: number, dy: number) => void;
  moveSegmentEndpoint: (target: { kind: 'trace' | 'drawing'; id: string; endpoint: SegmentEndpoint }, point: Point) => void;
  onLockedPartDrag?: (lockedParts: PcbPart[]) => void;
}) {
  const [selected, setSelected] = useState<PcbSelected>(null);
  const [selectedPartIds, setSelectedPartIds] = useState<string[]>([]);
  const [selectedItems, setSelectedItems] = useState<SelectedItem[]>([]);
  const [dragState, setDragState] = useState<DragState | null>(null);
  const [selectionBox, setSelectionBox] = useState<Box | null>(null);

  const clearSelection = () => {
    setSelected(null);
    setSelectedPartIds([]);
    setSelectedItems([]);
  };

  /** Clear the primary target while preserving any existing group selection. */
  const clearPrimarySelection = () => {
    setSelected(null);
  };

  const selectOnly = (item: SelectedItem) => {
    setSelected(item);
    setSelectedPartIds(item.kind === 'part' ? [item.id] : []);
    setSelectedItems([item]);
  };

  /** Replace the selection with a computed set (select connected, etc.). */
  const selectItems = (items: SelectedItem[]) => {
    setSelectedItems(items);
    setSelectedPartIds(items.filter((item) => item.kind === 'part').map((item) => item.id));
    setSelected(items.length === 1 ? items[0] : null);
  };

  const retainSelectedPart = (isStillPresent: (partId: string) => boolean) => {
    setSelected((previous) => (
      !previous || previous.kind !== 'part' || isStillPresent(previous.id) ? previous : null
    ));
  };

  /// What a click at (x, y) means. `unitsPerPixel` is the current zoom, so
  /// the slack around a thin trace is a few screen pixels at any zoom instead
  /// of a fixed 0.8 mm that, between fine-pitch traces, reached the next track
  /// over.
  ///
  /// The rule, in order:
  /// 1. Copper or graphics the pointer is on (within a couple of pixels). A
  ///    via over a trace end wins, then the active layer, then whichever
  ///    centerline is nearest — so of two fine-pitch neighbours, the one the
  ///    pointer is closer to.
  /// 2. A footprint whose box the pointer is inside. Tracks routed across a
  ///    part stay pickable because rule 1 is consulted first.
  /// 3. The nearest item within the slack.
  ///
  /// The old test returned the first item within range in draw order, so the
  /// later-drawn neighbour won over the trace actually under the pointer.
  const hitTest = (x: number, y: number, unitsPerPixel = 1): SelectedItem | null => {
    const slack = PICK_SLACK_PX * unitsPerPixel;
    const onItemSlack = ON_ITEM_PX * unitsPerPixel;
    type Candidate = { item: SelectedItem; gap: number; centre: number; rank: number };
    const candidates: Candidate[] = [];

    if (selectionFilter.vias && copperVisible) {
      for (const via of vias) {
        const radius = Math.max(1.5, (via.diameter || 12) / 2);
        if (Math.abs(x - via.x) > slack + radius || Math.abs(y - via.y) > slack + radius) continue;
        const centre = Math.hypot(x - via.x, y - via.y);
        const gap = centre - radius;
        if (gap <= slack) candidates.push({ item: { kind: 'via', id: via.id }, gap, centre, rank: 0 });
      }
    }
    if (selectionFilter.tracks) {
      const pickBox = { left: x - slack, right: x + slack, top: y - slack, bottom: y + slack };
      for (const trace of traces) {
        if (!intersectsTrace(pickBox, trace) || !visibleLayers.has(trace.layer)) continue;
        const centre = traceDistance(x, y, trace);
        const gap = centre - trace.width / 2;
        if (gap <= slack) {
          candidates.push({ item: { kind: 'trace', id: trace.id }, gap, centre, rank: trace.layer === activeLayer ? 1 : 2 });
        }
      }
    }
    if (selectionFilter.graphics) {
      for (const text of texts) {
        if (!isEditableText(text) || text.hidden || !visibleLayers.has(textLayerId(text.layer))) continue;
        const box = textBounds(text);
        if (x >= box.x1-slack && x <= box.x2+slack && y >= box.y1-slack && y <= box.y2+slack) {
          candidates.push({ item: { kind: 'text', id: text.id }, gap: 0, centre: 0, rank: 3 });
        }
      }
      for (const drawing of drawings) {
        if (!visibleLayers.has(drawing.layer)) continue;
        const centre = distancePointToSegment(x, y, drawing.x1, drawing.y1, drawing.x2, drawing.y2);
        const gap = centre - drawing.width / 2;
        if (gap <= slack) candidates.push({ item: { kind: 'drawing', id: drawing.id }, gap, centre, rank: 3 });
      }
    }

    const onItem = candidates
      .filter((candidate) => candidate.gap <= onItemSlack)
      .sort((a, b) => a.rank - b.rank || a.centre - b.centre);
    if (onItem.length > 0) return onItem[0].item;

    if (selectionFilter.footprints) {
      // Top-side parts are drawn over back-side ones, so they are tried first.
      for (const backSide of [false, true]) {
        for (let index = parts.length - 1; index >= 0; index -= 1) {
          const part = parts[index];
          if (isBackSidePart(part) !== backSide || !isPartShown(part)) continue;
          const bounds = partBounds(part);
          if (visibleLayers.has(part.layer) && x >= bounds.x1 && x <= bounds.x2 && y >= bounds.y1 && y <= bounds.y2) {
            return { kind: 'part', id: part.id };
          }
        }
      }
    }

    const near = candidates.sort((a, b) => a.gap - b.gap || a.rank - b.rank);
    return near.length > 0 ? near[0].item : null;
  };

  /** Start move or marquee using raw hit-test coordinates and snapped movement.
   *  `additive` (Shift held) toggles a clicked item in or out of the selection,
   *  and makes a marquee add to it instead of replacing it. */
  const beginPointerSelection = (rawX: number, rawY: number, point: Point, unitsPerPixel = 1, additive = false) => {
    const hit = hitTest(rawX, rawY, unitsPerPixel);
    if (hit && additive) {
      const wasSelected = selectedItems.some((item) => sameItem(item, hit));
      const items = wasSelected
        ? selectedItems.filter((item) => !sameItem(item, hit))
        : [...selectedItems, hit];
      setSelectedItems(items);
      setSelectedPartIds(items.filter((item) => item.kind === 'part').map((item) => item.id));
      setSelected(items.length === 1 ? items[0] : null);
      // An added item can be dragged straight away, carrying the group with it;
      // a removed one is simply left where it is.
      if (!wasSelected) {
        setDragState({ mode: 'move', selected: hit, movingItems: items, lastX: point.x, lastY: point.y, historyToken: crypto.randomUUID() });
      }
      return;
    }
    if (hit) {
      const alreadyInGroup = selectedItems.some((item) => sameItem(item, hit));
      const movingItems = alreadyInGroup ? selectedItems : [hit];
      if (!alreadyInGroup) {
        setSelectedPartIds(hit.kind === 'part' ? [hit.id] : []);
        setSelectedItems([hit]);
      }
      setSelected(hit);
      setDragState({ mode: 'move', selected: hit, movingItems, lastX: point.x, lastY: point.y, historyToken: crypto.randomUUID() });
      return;
    }
    if (!additive) {
      clearSelection();
    }
    setSelectionBox({ x1: point.x, y1: point.y, x2: point.x, y2: point.y });
    setDragState({ mode: 'select', startX: point.x, startY: point.y, currentX: point.x, currentY: point.y, additive });
  };

  const beginSegmentEndpointDrag = (target: { kind: 'trace' | 'drawing'; id: string; endpoint: SegmentEndpoint }) => {
    const item: SelectedItem = { kind: target.kind, id: target.id };
    selectOnly(item);
    setDragState({ mode: 'endpoint', selected: item, endpointTarget: target, historyToken: crypto.randomUUID() });
  };

  /** Returns true when a drag gesture consumed the pointer movement. */
  const movePointerSelection = (point: Point): boolean => {
    if (!dragState) return false;
    if (dragState.mode === 'endpoint' && dragState.endpointTarget) {
      markDirty(dragState.historyToken);
      moveSegmentEndpoint(dragState.endpointTarget, point);
      setDragState((previous) => previous ? { ...previous, changed: true } : null);
      return true;
    }
    if (dragState.mode === 'select') {
      const startX = dragState.startX ?? point.x;
      const startY = dragState.startY ?? point.y;
      setDragState((previous) => previous ? { ...previous, currentX: point.x, currentY: point.y } : null);
      setSelectionBox({ x1: startX, y1: startY, x2: point.x, y2: point.y });
      return true;
    }
    if (!dragState.selected) return true;
    const dx = point.x - (dragState.lastX ?? point.x);
    const dy = point.y - (dragState.lastY ?? point.y);
    if (dx === 0 && dy === 0) return true;
    const movingGroup = dragState.movingItems ?? selectedItems;
    const inGroup = movingGroup.some((item) => sameItem(item, dragState.selected!));
    const targets = inGroup ? movingGroup : [dragState.selected];
    const lockedParts = targets
      .filter((item) => item.kind === 'part')
      .map((item) => parts.find((part) => part.id === item.id))
      .filter((part): part is PcbPart => Boolean(part?.locked));
    const hasMovable = targets.some((item) => item.kind !== 'part' || !parts.find((part) => part.id === item.id)?.locked);
    if (lockedParts.length > 0 && !dragState.lockNotified) {
      onLockedPartDrag?.(lockedParts);
    }
    if (!hasMovable) {
      if (!dragState.lockNotified) {
        setDragState((previous) => previous ? { ...previous, lockNotified: true } : null);
      }
      return true;
    }
    markDirty(dragState.historyToken);
    translateSelectedItem(dragState.selected, movingGroup, dx, dy);
    setDragState((previous) => previous ? {
      ...previous,
      lastX: point.x,
      lastY: point.y,
      changed: true,
      lockNotified: previous.lockNotified || lockedParts.length > 0,
    } : null);
    return true;
  };

  const finishPointerSelection = () => {
    if (dragState?.changed) finishBoardGesture();
    if (dragState?.mode === 'select') {
      const x1 = Math.min(dragState.startX ?? 0, dragState.currentX ?? dragState.startX ?? 0);
      const y1 = Math.min(dragState.startY ?? 0, dragState.currentY ?? dragState.startY ?? 0);
      const x2 = Math.max(dragState.startX ?? 0, dragState.currentX ?? dragState.startX ?? 0);
      const y2 = Math.max(dragState.startY ?? 0, dragState.currentY ?? dragState.startY ?? 0);
      const partIds = selectionFilter.footprints
        ? parts.filter((part) => {
            if (!isPartShown(part)) return false;
            const bounds = partBounds(part);
            return bounds.x1 <= x2 && bounds.x2 >= x1 && bounds.y1 <= y2 && bounds.y2 >= y1;
          }).map((part) => part.id)
        : [];
      const traceIds = selectionFilter.tracks
        ? traces.filter((trace) => visibleLayers.has(trace.layer) && traceChords(trace).some(t => segmentIntersectsBox(t.x1, t.y1, t.x2, t.y2, x1, y1, x2, y2))).map((trace) => trace.id)
        : [];
      const drawingIds = selectionFilter.graphics
        ? drawings.filter((drawing) => visibleLayers.has(drawing.layer) && segmentIntersectsBox(drawing.x1, drawing.y1, drawing.x2, drawing.y2, x1, y1, x2, y2)).map((drawing) => drawing.id)
        : [];
      const viaIds = selectionFilter.vias && copperVisible
        ? vias.filter((via) => pointInBox(via.x, via.y, x1, y1, x2, y2)).map((via) => via.id)
        : [];
      const textIds = selectionFilter.graphics ? texts.filter((text) => {
        if (!isEditableText(text) || text.hidden || !visibleLayers.has(textLayerId(text.layer))) return false;
        const b = textBounds(text);
        return b.x1 <= x2 && b.x2 >= x1 && b.y1 <= y2 && b.y2 >= y1;
      }).map((t) => t.id) : [];
      const boxed: SelectedItem[] = [
        ...textIds.map((id) => ({kind: 'text' as const, id})),
        ...partIds.map((id) => ({ kind: 'part' as const, id })),
        ...traceIds.map((id) => ({ kind: 'trace' as const, id })),
        ...drawingIds.map((id) => ({ kind: 'drawing' as const, id })),
        ...viaIds.map((id) => ({ kind: 'via' as const, id })),
      ];
      const items = dragState.additive
        ? [...selectedItems, ...boxed.filter((item) => !selectedItems.some((kept) => sameItem(kept, item)))]
        : boxed;
      setSelectedPartIds(items.filter((item) => item.kind === 'part').map((item) => item.id));
      setSelectedItems(items);
      setSelected(items.length === 1 ? items[0] : null);
      setSelectionBox(null);
    }
    setDragState(null);
  };

  const cancelPointerSelection = () => {
    setSelectionBox(null);
    setDragState(null);
  };

  return {
    selected,
    selectedPartIds,
    selectedItems,
    selectionBox,
    clearSelection,
    clearPrimarySelection,
    selectOnly,
    selectItems,
    retainSelectedPart,
    hitTest,
    beginPointerSelection,
    beginSegmentEndpointDrag,
    movePointerSelection,
    finishPointerSelection,
    cancelPointerSelection,
  };
}
