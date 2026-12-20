import { useEffect, useRef, useState } from 'react';
import type { AnalysisViewRequest } from './analysisResults';

/** A lightweight, durable presentation channel. Never downloads result meshes.
 * Each browser consumes a command once; reconnects retry and project switches abort. */
export function useAnalysisViewRequest(projectId: string, enabled = true) {
  const [request, setRequest] = useState<AnalysisViewRequest | null>(null);
  const seen = useRef('');
  const key = `air-eda:analysis-view-consumed:${projectId}`;
  useEffect(() => {
    setRequest(null); seen.current = '';
    if (!enabled) return;
    try { seen.current = localStorage.getItem(key) ?? ''; } catch { /* optional */ }
    const abort = new AbortController(); let inFlight = false;
    async function poll() {
      if (inFlight) return; inFlight = true;
      try {
        const response = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/analysis/view`, { signal: abort.signal });
        if (!response.ok) return;
        const { selection } = await response.json() as { selection: AnalysisViewRequest | null };
        if (!abort.signal.aborted && selection?.id && seen.current !== selection.id) {
          seen.current = selection.id; setRequest(selection);
        }
      } catch { /* Reconnect on the next poll. */ } finally { inFlight = false; }
    }
    void poll(); const timer = window.setInterval(() => void poll(), 2000);
    return () => { abort.abort(); window.clearInterval(timer); };
  }, [projectId, enabled]);
  function handled(id: string) {
    try { localStorage.setItem(key, id); } catch { /* optional */ }
    setRequest(current => current?.id === id ? null : current);
  }
  return { request, handled };
}
