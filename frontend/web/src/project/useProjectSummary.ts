import { useCallback, useEffect, useState } from 'react';
import { workspaceApi, type ProjectSummary } from './workspaceApi';

export function useProjectSummary(projectId: string) {
  const [summary, setSummary] = useState<ProjectSummary | null>(null);
  const [error, setError] = useState('');
  const reload = useCallback(async (signal?: AbortSignal) => {
    try {
      const projects = await workspaceApi<ProjectSummary[]>(`/api/v1/projects?scope=all&q=${encodeURIComponent(projectId)}`, { signal });
      if (signal?.aborted) return;
      const found = projects.find((project) => project.id === projectId);
      if (!found) throw new Error('プロジェクト情報を取得できませんでした');
      setSummary(found);
      setError('');
    } catch (e) {
      if (!signal?.aborted) { setSummary(null); setError(e instanceof Error ? e.message : String(e)); }
    }
  }, [projectId]);
  useEffect(() => {
    const controller = new AbortController();
    void reload(controller.signal);
    return () => controller.abort();
  }, [reload]);
  return { summary, error, reload };
}
