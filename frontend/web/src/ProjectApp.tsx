import { useEffect, useState, type ComponentType, type ReactNode } from 'react';
import { ProjectWorkspace } from './project/ProjectWorkspace';

/// Which project the URL points at, so the open project survives a reload and
/// can be linked to directly.
function projectIdFromUrl(): string | null {
  const id = new URLSearchParams(window.location.search).get('project');
  return id && id.trim() ? id.trim() : null;
}

export function ProjectApp({ Dashboard, accountAction }: { Dashboard: ComponentType<{ onOpen: (id: string) => void }>; accountAction?: ReactNode }) {
  const [openProjectId, setOpenProjectId] = useState<string | null>(() => projectIdFromUrl());

  // Keep the view in step with browser navigation (back/forward).
  useEffect(() => {
    const onPopState = () => setOpenProjectId(projectIdFromUrl());
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  }, []);

  function openProject(id: string) {
    window.history.pushState({}, '', `${window.location.pathname}?project=${encodeURIComponent(id)}`);
    setOpenProjectId(id);
  }

  function exitProject() {
    window.history.pushState({}, '', window.location.pathname);
    setOpenProjectId(null);
  }

  if (!openProjectId) {
    return <Dashboard onOpen={openProject} />;
  }
  return <ProjectWorkspace key={openProjectId} projectId={openProjectId} onExit={exitProject} accountAction={accountAction} />;
}
