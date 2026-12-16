import { apiError } from '../common/projectTransfer';
import { errorText } from '../common/messages';
import { useLocalizedMessage } from '../common/language';
import { useLiveSyncPreference } from '../common/workspaceTheme';
import { useEffect, useRef, useState } from 'react';
import type { ProjectDto } from './projectModel';
import { readProjectSnapshot } from './boardSnapshot';
import { subscribeToProjectUpdates } from './projectSync';
import { serveSimulationRun, watchSimulationRuns } from '../simulation/editorRuns';

export function useProjectSession(projectId: string, refreshHierarchy: () => void) {
  const [project, setProject] = useState<ProjectDto | null>(null);
  const current = useRef(project);
  current.current = project;
  const [liveSync, setLiveSync] = useLiveSyncPreference();
  const [status, setStatus] = useLocalizedMessage(['プロジェクトを読み込んでいます…', 'Loading project…']);
  const [busy, setBusy] = useState(false);

  // The backend owns the project: always load it from the API, never from a
  // browser-side copy.
  useEffect(() => {
    let disposed = false;

    async function bootstrapProject() {
      try {
        const response = await fetch(`/api/v1/projects/${projectId}`);
        if (!response.ok) {
          throw await apiError(response);
        }
        const data = await readProjectSnapshot(response);
        if (!disposed) {
          setProject(data);
          setStatus(['プロジェクトを読み込みました', 'Project loaded']);
        }
      } catch (error) {
        if (!disposed) {
          setProject(null);
          setStatus([`プロジェクトの読み込みに失敗しました: ${errorText('ja', (error as Error).message)}`, `Could not load project: ${errorText('en', (error as Error).message)}`]);
        }
      }
    }

    void bootstrapProject();
    return () => {
      disposed = true;
    };
  }, [projectId]);

  useEffect(() => {
    if (!liveSync) return;
    return subscribeToProjectUpdates(projectId, (data, sameGeometry) => {
      current.current = data;
      setProject(data);
      if (!sameGeometry) refreshHierarchy();
      setStatus(['MCP/APIの更新を同期しました', 'Synced MCP/API changes']);
    }, () => current.current);
  }, [projectId, liveSync, refreshHierarchy]);

  // Circuit simulations an agent asked for run in this tab while sync is on.
  useEffect(() => {
    if (!liveSync) return;
    return watchSimulationRuns(projectId, (runId) => void serveSimulationRun(projectId, runId));
  }, [projectId, liveSync]);

  async function ensureProjectExists(): Promise<ProjectDto> {
    const response = await fetch(`/api/v1/projects/${projectId}/ensure`, {
      method: 'POST',
    });

    if (!response.ok) {
      throw await apiError(response);
    }

    const data = await readProjectSnapshot(response);
    setProject(data);
    return data;
  }

  async function reloadProject() {
    setBusy(true);
    setStatus(['プロジェクト再取得中...', 'Reloading project…']);

    try {
      const response = await fetch(`/api/v1/projects/${projectId}`);

      if (!response.ok) {
        throw await apiError(response);
      }

      const data = await readProjectSnapshot(response);
      setProject(data);
      refreshHierarchy();
      setStatus(['プロジェクトを再取得しました', 'Project reloaded']);
    } catch (error) {
      setStatus([`エラー: ${errorText('ja', (error as Error).message)}`, `Error: ${errorText('en', (error as Error).message)}`]);
    } finally {
      setBusy(false);
    }
  }

  return { project, setProject, liveSync, setLiveSync, status, setStatus, busy, setBusy, ensureProjectExists, reloadProject };
}
