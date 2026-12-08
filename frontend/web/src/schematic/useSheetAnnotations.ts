/// The sheet's annotation layer: rectangles, notes, and lines that join nothing.
///
/// An annotation is on the drawing and out of the netlist. Nothing here can
/// change what the circuit is — which is why it is a layer of its own, and why
/// it writes to the backend by itself rather than through the controller.
///
/// Two rules the layer lives or dies by, both learned the hard way:
///
/// 1. **Writes go straight through, not through a debounce.** Any project update
///    re-seeds this state from the server, so a rectangle sitting only in local
///    state is wiped by the next unrelated edit before a debounce could send it.
///    One write per gesture is cheap: a drag updates state alone and posts on
///    release.
/// 2. **The write must not announce itself.** The backend does not draw
///    annotations, so the sheet it resolves is unchanged and refetching it buys
///    nothing — `onLayoutPersisted` is deliberately not called.

import { useRef, useState, type MouseEvent } from 'react';
import { mergeDirtyRecord } from './dirtyRecord';
import type { SchematicAnnotationDto, SchematicPoint } from './types';
import type { ToolMode } from './schematicInteractionHelpers';

/// A rectangle or note being moved, or a rectangle corner being pulled. Resize
/// keeps the opposite corner pinned, so the box follows the cursor the way it
/// was dragged out in the first place.
export type AnnotationDrag =
  | { id: string; mode: 'move'; offsetX: number; offsetY: number }
  | { id: string; mode: 'resize'; anchorX: number; anchorY: number };

/// The note being written: `id` set means an existing one is being edited, `at`
/// is where a new one will land.
export type AnnotationTextTarget = { id: string | null; at: SchematicPoint };

type Params = {
  canEditLayout: boolean;
  layoutEndpoint: string | null;
  /// Which tool is showing. A press means different things under the wire and
  /// label tools, so only the pointer tools pick an annotation up.
  toolMode: ToolMode;
  gridStepPx: number;
  /// Sheet coordinates of a press, unsnapped — the layer snaps for itself.
  rawCanvasPoint: (event: MouseEvent<SVGElement>) => SchematicPoint | null;
  /// Size the next note is written at, from the tool settings.
  textFontSize: number;
  /// Open an undo step. Called once per gesture, and only once the gesture has
  /// turned out to be an edit rather than a selection.
  onBeginLayoutChange: () => void;
  /// Picking an annotation up takes the selection off everything else on the
  /// sheet. What "everything else" is belongs to the canvas, not here.
  onTakeSelection: () => void;
};

export function useSheetAnnotations(params: Params) {
  const [annotations, setAnnotations] = useState<Record<string, SchematicAnnotationDto>>({});
  const annotationsRef = useRef(annotations);
  const writeGeneration = useRef(0);
  const baselineRef = useRef<Record<string, SchematicAnnotationDto>>({});
  const [selectedAnnotationId, setSelectedAnnotationId] = useState<string | null>(null);
  const [annotationDrag, setAnnotationDrag] = useState<AnnotationDrag | null>(null);
  const [textTarget, setTextTarget] = useState<AnnotationTextTarget | null>(null);
  const [textDraft, setTextDraft] = useState('');

  // Assigned during render, never in an effect. Written the obvious way as
  // `useEffect(() => { ref.current = state })` the mirror fires *after* the
  // hydration that seeded the same state, and writes the render's own stale
  // value back over it — the next hydration then reads an empty ref, concludes
  // the operator deleted everything, and posts `{}` over what the server had.
  // See `useSchematicController`'s baseline refs for the same rule.
  annotationsRef.current = annotations;

  /// Adopt what the project says the annotations are. `switchedScope` means a
  /// different sheet is being opened, so there is nothing local worth keeping.
  function hydrate(incoming: Record<string, SchematicAnnotationDto>, switchedScope: boolean) {
    const restored = switchedScope
      ? incoming
      : mergeDirtyRecord(incoming, annotationsRef.current, baselineRef.current);
    baselineRef.current = incoming;
    annotationsRef.current = restored;
    setAnnotations(restored);
    if (switchedScope) {
      writeGeneration.current++;
      setSelectedAnnotationId(null);
      setAnnotationDrag(null);
    }
  }

  /// Take a set of annotations as given, without writing them back — undo and
  /// redo restore a whole snapshot, and the caller posts it as one.
  function adopt(next: Record<string, SchematicAnnotationDto>) {
    writeGeneration.current++;
    baselineRef.current = next;
    annotationsRef.current = next;
    setAnnotations(next);
    setSelectedAnnotationId(null);
  }

  /// Record the sheet's annotations and send them. See the two rules above.
  function writeAnnotations(next: Record<string, SchematicAnnotationDto>) {
    annotationsRef.current = next;
    setAnnotations(next);
    if (!params.canEditLayout || !params.layoutEndpoint) {
      return;
    }
    const generation = ++writeGeneration.current;
    void fetch(params.layoutEndpoint, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ annotations: next }),
    }).then(response => {
      // A subsequent label command can consume a saved loose wire. Keeping it
      // dirty past acknowledgement would resurrect it on the next hydration.
      if (response.ok && generation === writeGeneration.current) baselineRef.current = next;
    }).catch(() => {
      /* the drawing stays on screen; the next annotation write retries */
    });
  }

  /// Ids are timestamp-prefixed so they sort in the order they were drawn, which
  /// is the order they are painted in — a box drawn over another stays over it.
  function nextAnnotationId(): string {
    return `annot-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
  }

  function addAnnotation(annotation: SchematicAnnotationDto): string {
    const id = nextAnnotationId();
    params.onBeginLayoutChange();
    writeAnnotations({ ...annotationsRef.current, [id]: annotation });
    setSelectedAnnotationId(id);
    return id;
  }

  function deleteAnnotation(id: string) {
    if (!(id in annotationsRef.current)) {
      return;
    }
    params.onBeginLayoutChange();
    const next = { ...annotationsRef.current };
    delete next[id];
    writeAnnotations(next);
    if (selectedAnnotationId === id) {
      setSelectedAnnotationId(null);
    }
  }

  /// Select an annotation, taking the selection off everything else. The delete
  /// tool removes it instead — a click is that tool's whole gesture.
  function pickAnnotation(id: string, event: MouseEvent<SVGElement>) {
    event.stopPropagation();
    if (params.toolMode === 'delete') {
      deleteAnnotation(id);
      return;
    }
    setSelectedAnnotationId(id);
    params.onTakeSelection();
  }

  /// Pick an annotation up. Rectangles are grabbed by their outline and notes by
  /// their text, both only with the pointer tools — the wire and label tools have
  /// their own meaning for a press on the sheet.
  function beginAnnotationDrag(id: string, drag: AnnotationDrag, event: MouseEvent<SVGElement>) {
    if (event.button !== 0) return;
    if (!params.canEditLayout || (params.toolMode !== 'select' && params.toolMode !== 'move')) return;
    event.preventDefault();
    event.stopPropagation();
    setSelectedAnnotationId(id);
    params.onTakeSelection();
    setAnnotationDrag(drag);
  }

  /// Set once a drag has actually changed the annotation. A press that moved
  /// nothing is a selection, and must not cost a write or an undo step.
  const annotationMovedRef = useRef(false);

  function moveDraggedAnnotation(event: MouseEvent<SVGSVGElement>) {
    if (!annotationDrag) return;
    const point = params.rawCanvasPoint(event);
    if (!point) return;
    const current = annotationsRef.current[annotationDrag.id];
    if (!current) return;
    const snap = (value: number) => Math.round(value / params.gridStepPx) * params.gridStepPx;

    let next: SchematicAnnotationDto;
    if (annotationDrag.mode === 'move') {
      // A wire is a polyline, not a corner: it moves by carrying every point the
      // same distance, measured from the first one the drag was offset against.
      if (current.kind === 'wire') {
        const [first] = current.points;
        if (!first) return;
        const dx = snap(point.x - annotationDrag.offsetX) - first.x;
        const dy = snap(point.y - annotationDrag.offsetY) - first.y;
        if (dx === 0 && dy === 0) return;
        next = { ...current, points: current.points.map((p) => ({ x: p.x + dx, y: p.y + dy })) };
      } else {
        next = {
          ...current,
          x: snap(point.x - annotationDrag.offsetX),
          y: snap(point.y - annotationDrag.offsetY),
        };
      }
    } else {
      if (current.kind !== 'rect') return;
      const x = snap(point.x);
      const y = snap(point.y);
      next = {
        ...current,
        x: Math.min(annotationDrag.anchorX, x),
        y: Math.min(annotationDrag.anchorY, y),
        width: Math.abs(x - annotationDrag.anchorX),
        height: Math.abs(y - annotationDrag.anchorY),
      };
    }
    if (next.kind !== 'wire' && current.kind !== 'wire'
      && next.x === current.x && next.y === current.y
      && (next.kind !== 'rect' || current.kind !== 'rect'
        || (next.width === current.width && next.height === current.height))) {
      return;
    }
    if (!annotationMovedRef.current) {
      // Snapshot the sheet as it was, now that the gesture has turned out to be
      // an edit rather than a selection — and before the first change lands.
      params.onBeginLayoutChange();
      annotationMovedRef.current = true;
    }
    annotationsRef.current = { ...annotationsRef.current, [annotationDrag.id]: next };
    setAnnotations((previous) => ({ ...previous, [annotationDrag.id]: next }));
  }

  function finishDraggedAnnotation() {
    if (!annotationDrag) return;
    setAnnotationDrag(null);
    if (!annotationMovedRef.current) {
      return;
    }
    annotationMovedRef.current = false;
    // A resize dragged past the opposite corner can collapse the box; a
    // rectangle with no area cannot be seen or grabbed again, so drop it.
    const current = annotationsRef.current[annotationDrag.id];
    if (current?.kind === 'rect' && (current.width < 1 || current.height < 1)) {
      const next = { ...annotationsRef.current };
      delete next[annotationDrag.id];
      writeAnnotations(next);
      setSelectedAnnotationId(null);
      return;
    }
    writeAnnotations(annotationsRef.current);
  }

  /// Restyle the selected rectangle, if a rectangle is what is selected. The
  /// style itself is a view preference and lives with the others; this is only
  /// the part that changes the drawing.
  function applyRectStyleToSelection(style: { stroke: 'solid' | 'dashed'; strokeWidth: number }) {
    const id = selectedAnnotationId;
    const current = id ? annotationsRef.current[id] : null;
    if (!id || current?.kind !== 'rect' || !params.canEditLayout) {
      return;
    }
    params.onBeginLayoutChange();
    writeAnnotations({
      ...annotationsRef.current,
      [id]: { ...current, stroke: style.stroke, stroke_width: style.strokeWidth },
    });
  }

  function applyTextStyleToSelection(style: { fontSize: number }) {
    const id = selectedAnnotationId;
    const current = id ? annotationsRef.current[id] : null;
    if (!id || current?.kind !== 'text' || !params.canEditLayout) {
      return;
    }
    params.onBeginLayoutChange();
    writeAnnotations({ ...annotationsRef.current, [id]: { ...current, font_size: style.fontSize } });
  }

  /// Open the editor on an existing note, keeping its position.
  function editTextAnnotation(id: string) {
    const annotation = annotationsRef.current[id];
    if (annotation?.kind !== 'text') return;
    setSelectedAnnotationId(id);
    setTextTarget({ id, at: { x: annotation.x, y: annotation.y } });
    setTextDraft(annotation.text);
  }

  /// Place the note being written, or update the one being edited. An empty body
  /// is not a note: applying it deletes the annotation rather than leaving
  /// something invisible on the sheet.
  function applyTextAnnotation() {
    const target = textTarget;
    if (!target) return;
    const text = textDraft.trim();
    if (!text) {
      if (target.id) {
        deleteAnnotation(target.id);
      }
      setTextTarget(null);
      return;
    }

    if (target.id) {
      const current = annotationsRef.current[target.id];
      if (current?.kind === 'text') {
        params.onBeginLayoutChange();
        writeAnnotations({ ...annotationsRef.current, [target.id]: { ...current, text } });
      }
    } else {
      addAnnotation({
        kind: 'text',
        x: target.at.x,
        y: target.at.y,
        text,
        font_size: params.textFontSize,
      });
    }
    setTextTarget(null);
  }

  /// Delete what is selected, if an annotation is what is selected. A rectangle
  /// or note is an object of its own, unlike a net label, so Delete removes it
  /// outright. Returns whether it acted.
  function deleteSelectedAnnotation(): boolean {
    if (!selectedAnnotationId || !(selectedAnnotationId in annotationsRef.current)) {
      return false;
    }
    if (!params.canEditLayout) {
      return false;
    }
    deleteAnnotation(selectedAnnotationId);
    return true;
  }

  return {
    annotations,
    annotationsRef,
    selectedAnnotationId,
    setSelectedAnnotationId,
    textTarget,
    setTextTarget,
    textDraft,
    setTextDraft,
    hydrate,
    adopt,
    addAnnotation,
    deleteAnnotation,
    deleteSelectedAnnotation,
    pickAnnotation,
    beginAnnotationDrag,
    moveDraggedAnnotation,
    finishDraggedAnnotation,
    applyRectStyleToSelection,
    applyTextStyleToSelection,
    editTextAnnotation,
    applyTextAnnotation,
  };
}
