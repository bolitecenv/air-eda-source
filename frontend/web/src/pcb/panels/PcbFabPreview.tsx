import { useEffect, useState } from 'react';

// Manufacturing preview: shows the backend-rendered board SVG (the authoritative
// geometry, identical to the Gerber output) so the editor's WYSIWYG matches
// what gets fabricated.
export function PcbFabPreview({ projectId }: { projectId: string }) {
  const [svg, setSvg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  useEffect(() => {
    let cancelled = false;
    setSvg(null);
    setError(null);
    fetch(`/api/v1/projects/${projectId}/board/render`)
      .then((r) => (r.ok ? r.json() : Promise.reject(new Error(`HTTP ${r.status}`))))
      .then((d: { svg: string }) => {
        if (!cancelled) setSvg(d.svg);
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      });
    return () => {
      cancelled = true;
    };
  }, [projectId, tick]);
  return (
    <div className="pcb-editor-canvas-wrap pcb-fab-preview">
      <div className="pcb-fab-preview-bar">
        <span>製造プレビュー — バックエンド描画（Gerberと同一ジオメトリ）</span>
        <button type="button" className="pcb-sync-button" onClick={() => setTick((t) => t + 1)}>
          再読み込み
        </button>
      </div>
      {error ? (
        <div className="pcb-fab-preview-msg">レンダー取得に失敗: {error}</div>
      ) : svg ? (
        // eslint-disable-next-line react/no-danger
        <div className="pcb-fab-preview-svg" dangerouslySetInnerHTML={{ __html: svg }} />
      ) : (
        <div className="pcb-fab-preview-msg">レンダー生成中…</div>
      )}
    </div>
  );
}
