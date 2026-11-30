/// Where the sheet's labels sit, when the operator has moved one off the spot
/// the drawing would give it.
///
/// The sheet is drawn by the backend, and it decides where a net name goes: at
/// the middle of the wire it names, at the end of a stub out of the pin it
/// names, at the edge for a module terminal. This is the exception map — the
/// placements the operator chose, keyed by label, posted to `layout.labels` and
/// honoured by the backend on its next resolve. A key with no entry is a label
/// that has never been moved.
///
/// Every write funnels through `write`. The nine hand-rolled
/// `ref.current = next; setState(next)` pairs this replaces were nine chances
/// to update one and forget the other — and the ref is what the gesture
/// handlers read, so forgetting it loses the placement silently.
///
/// **When a write goes straight out rather than through the debounce.** Naming
/// a pin, creating a port, drawing a label: each is a project edit, and the
/// project echo re-seeds these placements from the server. A placement sitting
/// only in local state is wiped by the echo of its own edit before a debounce
/// could send it. So those callers `place()` first, and the echo already
/// carries it. Filing a placement under a name or id that exists a moment later
/// is harmless: the map is keyed by name, and the key matches as soon as the
/// edit lands.

import { useRef, useState, type MouseEvent } from 'react';
import { mergeDirtyRecord } from './dirtyRecord';
import type { SchematicPoint } from './types';

export type LabelDrag = { key: string; offsetX: number; offsetY: number };

type Params = {
  layoutEndpoint: string | null;
  gridStepPx: number;
  rawCanvasPoint: (event: MouseEvent<SVGElement>) => SchematicPoint | null;
  /// Where the sheet would draw this label if it had never been moved. A drag
  /// that ends near it is a drag back to the default, and drops the exception
  /// rather than recording one that says the same thing.
  defaultPlacementOf: (key: string) => SchematicPoint | null;
};

/// A drag that ends this close to the label's own default is taken as putting
/// it back rather than as a placement a hair away from it.
const SNAP_BACK_DISTANCE = 18;

export function useSheetLabelPlacements(params: Params) {
  const [labelPositions, setLabelPositions] = useState<Record<string, SchematicPoint>>({});
  const labelPositionsRef = useRef(labelPositions);
  const baselineRef = useRef<Record<string, SchematicPoint>>({});
  const [labelDrag, setLabelDrag] = useState<LabelDrag | null>(null);

  // Assigned during render, never in an effect — see `useSheetAnnotations` for
  // what writing this as an effect costs.
  labelPositionsRef.current = labelPositions;

  /// Set the placements. The ref moves with the state, so a gesture that reads
  /// it a moment later sees what was just written.
  function write(next: Record<string, SchematicPoint>) {
    labelPositionsRef.current = next;
    setLabelPositions(next);
  }

  function post(labels: Record<string, SchematicPoint>): Promise<void> {
    if (!params.layoutEndpoint) {
      return Promise.resolve();
    }
    return fetch(params.layoutEndpoint, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ labels }),
    })
      .then(() => undefined)
      .catch(() => {
        /* surfaced by the controller's own layout write-back */
      });
  }

  /// Adopt what the project says the placements are, keeping any the operator
  /// is in the middle of changing. `switchedScope` means a different sheet is
  /// being opened, so there is nothing local worth keeping.
  function hydrate(incoming: Record<string, SchematicPoint>, switchedScope: boolean) {
    const restored = switchedScope
      ? incoming
      : mergeDirtyRecord(incoming, labelPositionsRef.current, baselineRef.current);
    baselineRef.current = incoming;
    write(restored);
    if (switchedScope) {
      setLabelDrag(null);
    }
  }

  /// Take a set of placements as given, without sending them — undo and redo
  /// restore a whole snapshot, and the caller posts it as one.
  function adopt(next: Record<string, SchematicPoint>) {
    write(next);
  }

  /// Record a placement in local state and hand back the map, for a caller with
  /// more than labels to send in the same request.
  function staged(key: string, at: SchematicPoint): Record<string, SchematicPoint> {
    const next = { ...labelPositionsRef.current, [key]: at };
    write(next);
    return next;
  }

  /// Drop a placement from local state and hand back the map, same as `staged`.
  function dropped(key: string): Record<string, SchematicPoint> {
    const next = { ...labelPositionsRef.current };
    delete next[key];
    write(next);
    return next;
  }

  /// File where a label sits and send it now — see the note above on why these
  /// do not wait for the debounce.
  function place(key: string, at: SchematicPoint): Promise<void> {
    return post(staged(key, at));
  }

  /// File a placement only if the label has never been given one.
  function placeIfUnplaced(key: string, at: SchematicPoint): Promise<void> {
    if (labelPositionsRef.current[key]) {
      return Promise.resolve();
    }
    return place(key, at);
  }

  /// Remove a label's stored position, putting it back where the sheet draws it
  /// by default.
  function clearLabelPlacement(key: string): Promise<void> {
    if (!(key in labelPositionsRef.current)) {
      return Promise.resolve();
    }
    return post(dropped(key));
  }

  function beginLabelDrag(key: string, at: SchematicPoint, grabbedAt: SchematicPoint) {
    setLabelDrag({ key, offsetX: grabbedAt.x - at.x, offsetY: grabbedAt.y - at.y });
  }

  /// Dragging updates state alone. The debounced layout write-back sends it —
  /// unlike the straight-through writes above, a drag has nothing racing it.
  function moveDraggedLabel(event: MouseEvent<SVGSVGElement>) {
    if (!labelDrag) return;
    const point = params.rawCanvasPoint(event);
    if (!point) return;
    const next = {
      x: Math.round((point.x - labelDrag.offsetX) / params.gridStepPx) * params.gridStepPx,
      y: Math.round((point.y - labelDrag.offsetY) / params.gridStepPx) * params.gridStepPx,
    };
    write({ ...labelPositionsRef.current, [labelDrag.key]: next });
  }

  function finishDraggedLabel() {
    if (!labelDrag) return;
    const home = params.defaultPlacementOf(labelDrag.key);
    const current = labelPositionsRef.current[labelDrag.key];
    if (home && current && Math.hypot(current.x - home.x, current.y - home.y) <= SNAP_BACK_DISTANCE) {
      dropped(labelDrag.key);
    }
    setLabelDrag(null);
  }

  return {
    labelPositions,
    labelPositionsRef,
    labelDrag,
    hydrate,
    adopt,
    staged,
    dropped,
    place,
    placeIfUnplaced,
    clearLabelPlacement,
    beginLabelDrag,
    moveDraggedLabel,
    finishDraggedLabel,
  };
}
