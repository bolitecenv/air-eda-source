import { useEffect, useRef, useState } from 'react';
import type { BoardOutline, OutlineCorner, OutlineGeometry, OutlinePoint } from './boardOutline';
import { outlineRectangle, rectangleOutline } from './boardOutline';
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
};

export function usePcbOutlineTool(params: Params) {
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
  const editRevision = useRef(0);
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
  // never overwrite dimensions the user already started editing.
  const signature = JSON.stringify(params.savedOutline ?? null);
  useEffect(() => {
    if (!params.enabled) return;
    const abort = new AbortController();
    const revision = editRevision.current;
    setError('');
    void fetch(endpoint, { signal: abort.signal })
      .then(async response => {
        if (!response.ok) throw new Error(await response.text());
        return response.json();
      })
      .then(data => {
        if (!abort.signal.aborted && revision === editRevision.current) {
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
    if (!params.enabled || (draft.kind === 'polygon' && (drawing || draft.vertices.length < 3))) return;
    const abort = new AbortController();
    const timer = window.setTimeout(() => {
      void fetch(`${endpoint}/geometry`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ outline: draft }), signal: abort.signal,
      })
        .then(async response => {
          const data = await response.json();
          if (!response.ok) throw new Error(data.error ?? '外形を生成できませんでした');
          return data;
        })
        .then(data => {
          if (!abort.signal.aborted) { setGeometry(data); setError(''); }
        })
        .catch(e => { if (!abort.signal.aborted) setError(String(e)); });
    }, 150);
    return () => { window.clearTimeout(timer); abort.abort(); };
  }, [draft, params.enabled, drawing, endpoint]);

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
  async function submit(apply = false) {
    if (apply && !review) return;
    const revision = editRevision.current;
    setBusy(true);
    setError('');
    try {
      await params.flush();
      const response = await fetch(`${endpoint}${apply ? '' : '/preview'}`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          outline: draft,
          ...(apply ? { expected_revision: review?.base_revision, expected_plan_hash: review?.plan_hash } : {}),
        }),
      });
      const data = await response.json();
      if (!response.ok) throw new Error(data.error ?? '外形を更新できませんでした');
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
    draft, mode, selectedVertex, setSelectedVertex, drawing, setDrawing, rectAnchorSet: rectAnchor !== null,
    geometry, review, error, busy, change, shape, point, vertexPoint, corner, submit,
  };
}
