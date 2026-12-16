import { useEffect, useState } from 'react';
import { useText } from '../../common/language';

// Manufacturing preview: shows the backend-rendered board SVG (the authoritative
// geometry, identical to the Gerber output) so the editor's WYSIWYG matches
// what gets fabricated.
export function PcbFabPreview({ projectId }: { projectId: string }) {
  const uiText = useText();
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
        <span>{uiText('ui.fabrication_preview_backend_render_identical_to_gerber')}</span>
        <button type="button" className="pcb-sync-button" onClick={() => setTick((t) => t + 1)}>
          {uiText('ui.reload')}
        </button>
      </div>
      {error ? (
        <div className="pcb-fab-preview-msg">{uiText('ui.failed_to_load_render_0', error)}</div>
      ) : svg ? (
        // eslint-disable-next-line react/no-danger
        <div className="pcb-fab-preview-svg" dangerouslySetInnerHTML={{ __html: svg }} />
      ) : (
        <div className="pcb-fab-preview-msg">{uiText('ui.generating_render')}</div>
      )}
    </div>
  );
}
