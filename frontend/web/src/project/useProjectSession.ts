import { localized } from '../common/catalog';
import { apiError } from '../common/projectTransfer';
import { errorText } from '../common/messages';
import { useLocalizedMessage } from '../common/language';
import { useLiveSyncPreference } from '../common/workspaceTheme';
import { useEffect, useRef, useState } from 'react';
import type { ProjectDto } from './projectModel';
import { readProjectSnapshot } from './boardSnapshot';
import { subscribeToProjectUpdates } from './projectSync';
import { serveSimulationRun, watchSimulationRuns } from '../simulation/editorRuns';

export function useProjectSession(projectId: string, refreshHierarchy: () => void, liveSyncAllowed = true) {
  const [project, setProject] = useState<ProjectDto | null>(null);
  const [loadErrorStatus, setLoadErrorStatus] = useState<number | null>(null);
  const current = useRef(project);
  current.current = project;
  const [liveSync, setLiveSync] = useLiveSyncPreference();
  const [status, setStatus] = useLocalizedMessage(localized('ui.loading_project'));
  const [busy, setBusy] = useState(false);

  // The backend owns the project: always load it from the API, never from a
  // browser-side copy.
  useEffect(() => {
    let disposed = false;
    setLoadErrorStatus(null);

    async function bootstrapProject() {
      try {
        const response = await fetch(`/api/v1/projects/${projectId}`);
        if (!response.ok) {
          if (!disposed) setLoadErrorStatus(response.status);
          throw await apiError(response);
        }
        const data = await readProjectSnapshot(response);
        if (!disposed) {
          setProject(data);
          setLoadErrorStatus(null);
          setStatus(localized('ui.loaded'));
        }
      } catch (error) {
        if (!disposed) {
          setProject(null);
          setStatus(localized('ui.loadError', locale => [errorText(locale, (error as Error).message)]));
        }
      }
    }

    void bootstrapProject();
    return () => {
      disposed = true;
    };
  }, [projectId]);

  useEffect(() => {
    if (!liveSync || !liveSyncAllowed) return;
    return subscribeToProjectUpdates(projectId, (data, sameGeometry) => {
      current.current = data;
      setProject(data);
      if (!sameGeometry) refreshHierarchy();
      setStatus(localized('ui.syncedMcp'));
    }, () => current.current);
  }, [projectId, liveSync, liveSyncAllowed, refreshHierarchy]);

  // Circuit simulations an agent asked for run in this tab while sync is on.
  useEffect(() => {
    if (!liveSync || !liveSyncAllowed) return;
    return watchSimulationRuns(projectId, (runId) => void serveSimulationRun(projectId, runId));
  }, [projectId, liveSync, liveSyncAllowed]);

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
    setStatus(localized('ui.reloading'));

    try {
      const response = await fetch(`/api/v1/projects/${projectId}`);

      if (!response.ok) {
        setLoadErrorStatus(response.status);
        throw await apiError(response);
      }

      const data = await readProjectSnapshot(response);
      setProject(data);
      setLoadErrorStatus(null);
      refreshHierarchy();
      setStatus(localized('ui.reloaded'));
    } catch (error) {
      setStatus(localized('ui.errorDetail', locale => [errorText(locale, (error as Error).message)]));
    } finally {
      setBusy(false);
    }
  }

  return { project, setProject, liveSync, setLiveSync, status, setStatus, busy, setBusy, loadErrorStatus, ensureProjectExists, reloadProject };
}
