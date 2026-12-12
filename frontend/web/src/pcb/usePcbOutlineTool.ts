import { useEffect, useRef, useState } from 'react';
import { useText } from '../common/language';
import type { BoardOutline, OutlineCorner, OutlineGeometry, OutlineHit, OutlinePoint } from './boardOutline';
import {
  moveOutlineCircleCenter,
  moveOutlineEdge,
  moveOutlineVertex,
  outlineDraftPath,
  outlineRectangle,
  rectangleOutline,
  resizeOutlineCircleRadius,
  sameBoardOutline,
} from './boardOutline';
import type { PcbProjectInput } from './types';

type Review = {
  base_revision: string;
  plan_hash: string;
  geometry: OutlineGeometry;
  preview: {
    safe_to_apply: boolean;
    new_issue_count: number;
    regression_issue_count: number;
    new_issues: Array<{ code: string; message: string }>;
  };
};
type Params = {
  projectId: string;
  enabled: boolean;
  savedOutline?: BoardOutline | null;
  flush: () => Promise<void>;
  onApplied: (project: Exclude<PcbProjectInput, null>) => void;
  setStatus?: (status: string) => void;
};
type OutlineDrag = {
  hit: OutlineHit;
  initial: BoardOutline;
  start: OutlinePoint;
  latest: BoardOutline;
  keepRectangle: boolean;
  moved: boolean;
};

export function usePcbOutlineTool(params: Params) {
  const uiText = useText();
  const [draft, setDraft] = useState<BoardOutline>(rectangleOutline());
  const [mode, setMode] = useState<'rectangle' | 'circle' | 'polygon'>('rectangle');
  const [selectedVertex, setSelectedVertex] = useState(0);
  const [drawing, setDrawing] = useState(false);
  /// Rectangle mode: the corner the first click set. The next click sets the
  /// opposite corner, as the zone tool's rectangle does.
  const [rectAnchor, setRectAnchor] = useState<[number, number] | null>(null);
  const [geometry, setGeometry] = useState<OutlineGeometry | null>(null);
  const [review, setReview] = useState<Review | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [dragging, setDragging] = useState(false);
  const editRevision = useRef(0);
  const dragRef = useRef<OutlineDrag | null>(null);
  const endpoint = `/api/v1/projects/${encodeURIComponent(params.projectId)}/board/outline`;

  function change(next: BoardOutline) {
    editRevision.current += 1;
    setDraft(next);
    setReview(null);
    setError('');
  }
  function adopt(next: BoardOutline) {
    change(next);
    setMode(next.kind === 'circle' ? 'circle' : outlineRectangle(next) ? 'rectangle' : 'polygon');
    setSelectedVertex(0);
    setDrawing(false);
    setRectAnchor(null);
  }

  // Re-observe after undo/redo and when entering the tool. A late read must
  // never overwrite dimensions the user already started editing or dragging.
  const signature = JSON.stringify(params.savedOutline ?? null);
  useEffect(() => {
    if (!params.enabled || dragRef.current) return;
    if (params.savedOutline) {
      adopt(params.savedOutline);
      return;
    }
    const abort = new AbortController();
    const revision = editRevision.current;
    setError('');
    void fetch(endpoint, { signal: abort.signal })
      .then(async response => {
        if (!response.ok) throw new Error(await response.text());
        return response.json();
      })
      .then(data => {
        if (!abort.signal.aborted && revision === editRevision.current && !dragRef.current) {
          adopt(data.geometry?.outline ?? rectangleOutline());
        }
      })
      .catch(e => { if (!abort.signal.aborted) setError(String(e)); });
    return () => abort.abort();
  }, [params.enabled, endpoint, signature]);

  // The server owns the tangent arcs and shared DRC/mesh tessellation.
  useEffect(() => {
    setGeometry(null);
    setReview(null);
    if (!params.enabled || dragging || (draft.kind === 'polygon' && (drawing || draft.vertices.length < 3))) return;
    const abort = new AbortController();
    const timer = window.setTimeout(() => {
      void fetch(`${endpoint}/geometry`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ outline: draft }), signal: abort.signal,
      })
        .then(async response => {
          const data = await response.json();
          if (!response.ok) throw new Error(data.error ?? uiText('外形を生成できませんでした', 'Could not build outline geometry'));
          return data;
        })
        .then(data => {
          if (!abort.signal.aborted) { setGeometry(data); setError(''); }
        })
        .catch(e => { if (!abort.signal.aborted) setError(String(e)); });
    }, 150);
    return () => { window.clearTimeout(timer); abort.abort(); };
  }, [draft, params.enabled, dragging, drawing, endpoint]);

  function shape(next: typeof mode) {
    setMode(next);
    setSelectedVertex(0);
    setRectAnchor(null);
    setDrawing(next === 'polygon');
    if (next === 'rectangle') change(rectangleOutline());
    else if (next === 'circle') change({ kind: 'circle', center: [500, 450], radius: 350 });
    else change({ kind: 'polygon', vertices: [] });
  }
  function point(x: number, y: number, count: number) {
    if (busy) return;
    if (draft.kind === 'circle') { change({ ...draft, center: [x, y] }); return; }
    if (mode === 'rectangle') {
      const rect = outlineRectangle(draft);
      if (!rect) return;
      const corners = draft.vertices.map(v => v.corner);
      if (rectAnchor && Math.abs(rectAnchor[0] - x) > 1 && Math.abs(rectAnchor[1] - y) > 1) {
        // Second click: the rectangle spans the two clicked corners.
        change(rectangleOutline(
          Math.min(rectAnchor[0], x), Math.min(rectAnchor[1], y),
          Math.abs(rectAnchor[0] - x), Math.abs(rectAnchor[1] - y), corners,
        ));
        setRectAnchor(null);
      } else {
        // First click: move the rectangle here, keeping its size for now.
        change(rectangleOutline(x, y, rect[2], rect[3], corners));
        setRectAnchor([x, y]);
      }
      return;
    }
    if (!drawing) return;
    const first = draft.vertices[0]?.point;
    if (draft.vertices.length >= 3 && first && Math.hypot(first[0] - x, first[1] - y) < 10) {
      setDrawing(false);
      return;
    }
    const previous = draft.vertices[draft.vertices.length - 1]?.point;
    if (!previous || Math.hypot(previous[0] - x, previous[1] - y) > 0.01) {
      change({ ...draft, vertices: [...draft.vertices, { point: [x, y], corner: { kind: 'sharp' } }] });
    }
    if (count >= 2 && draft.vertices.length >= 2) setDrawing(false);
  }
  function vertexPoint(point: OutlinePoint) {
    if (draft.kind === 'polygon') {
      change({ ...draft, vertices: draft.vertices.map((v, i) => i === selectedVertex ? { ...v, point } : v) });
    }
  }
  function corner(corner: OutlineCorner, all = false) {
    if (draft.kind === 'polygon') {
      change({ ...draft, vertices: draft.vertices.map((v, i) => all || i === selectedVertex ? { ...v, corner } : v) });
    }
  }

  function beginDrag(hit: OutlineHit, startPoint: OutlinePoint, sourceOutline?: BoardOutline) {
    if (busy) return;
    if (sourceOutline) adopt(sourceOutline);
    const initial = sourceOutline ?? draft;
    const keepRectangle = sourceOutline ? outlineRectangle(sourceOutline) !== null : mode === 'rectangle';
    if (hit.kind === 'vertex') setSelectedVertex(hit.index);
    setRectAnchor(null);
    dragRef.current = { hit, initial, start: startPoint, latest: initial, keepRectangle, moved: false };
    setDragging(true);
  }

  function drag(x: number, y: number) {
    const current = dragRef.current;
    if (!current) return;
    const targetPoint: OutlinePoint = [x, y];
    let next = current.initial;
    if (current.hit.kind === 'vertex') {
      next = moveOutlineVertex(current.initial, current.hit.index, targetPoint, current.keepRectangle);
    } else if (current.hit.kind === 'edge') {
      next = moveOutlineEdge(current.initial, current.hit.index, current.start, targetPoint);
    } else if (current.hit.kind === 'circle-center') {
      next = moveOutlineCircleCenter(current.initial, current.start, targetPoint);
    } else if (current.hit.kind === 'circle-radius') {
      next = resizeOutlineCircleRadius(current.initial, targetPoint);
    }
    const moved = !sameBoardOutline(current.initial, next);
    dragRef.current = { ...current, latest: next, moved };
    change(next);
  }

  function cancelDrag(): boolean {
    const current = dragRef.current;
    if (!current) return false;
    dragRef.current = null;
    setDragging(false);
    change(current.initial);
    return true;
  }

  async function applyOutline(outline: BoardOutline) {
    setBusy(true);
    setError('');
    try {
      await params.flush();
      const applyRes = await fetch(endpoint, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ outline }),
      });
      const applyData = await applyRes.json();
      if (!applyRes.ok) {
        throw new Error(applyData.error ?? uiText('外形を更新できませんでした', 'Could not update outline'));
      }
      params.onApplied(applyData.project);
      setGeometry(applyData.geometry);
      setReview(null);
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      setError(message);
      params.setStatus?.(message);
    } finally {
      setBusy(false);
    }
  }

  async function endDrag() {
    const current = dragRef.current;
    dragRef.current = null;
    setDragging(false);
    if (!current || !current.moved) return;
    await applyOutline(current.latest);
  }

  async function submit(apply = false) {
    const revision = editRevision.current;
    setBusy(true);
    setError('');
    try {
      await params.flush();
      const response = await fetch(`${endpoint}${apply ? '' : '/preview'}`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ outline: draft }),
      });
      const data = await response.json();
      if (!response.ok) throw new Error(data.error ?? uiText('外形を更新できませんでした', 'Could not update outline'));
      if (apply) {
        params.onApplied(data.project);
        setGeometry(data.geometry);
        setReview(null);
      } else if (revision === editRevision.current) {
        setReview(data);
      }
    } catch (e) {
      setReview(null);
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  return {
    draft, draftPath: geometry?.path ?? outlineDraftPath(draft),
    mode, selectedVertex, setSelectedVertex, drawing, setDrawing, rectAnchorSet: rectAnchor !== null,
    geometry, review, error, busy, dragging,
    isDragging: () => dragRef.current !== null,
    beginDrag, drag, endDrag, cancelDrag,
    change, shape, point, vertexPoint, corner, submit,
  };
}
