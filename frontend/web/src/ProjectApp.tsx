import { useEffect, useState, type ComponentType, type ReactNode } from 'react';
import { ProjectWorkspace } from './project/ProjectWorkspace';
import type { ProjectSummary } from './project/workspaceApi';

export type RequireAuthOptions = { reason?: string; next?: string };

/// Which project the URL points at, so the open project survives a reload and
/// can be linked to directly.
function projectIdFromUrl(): string | null {
  const id = new URLSearchParams(window.location.search).get('project');
  return id && id.trim() ? id.trim() : null;
}

export function ProjectApp({
  Dashboard,
  accountAction,
  guest = false,
  onRequireAuth,
  readOnlyAction,
}: {
  Dashboard: ComponentType<{ onOpen: (id: string) => void }>;
  accountAction?: ReactNode;
  guest?: boolean;
  onRequireAuth?: (opts?: RequireAuthOptions) => void;
  readOnlyAction?: (projectId: string, summary: ProjectSummary | null) => ReactNode;
}) {
  const [openProjectId, setOpenProjectId] = useState<string | null>(() => projectIdFromUrl());

  // Keep the view in step with browser navigation (back/forward) and desktop menu actions.
  useEffect(() => {
    const onPopState = () => setOpenProjectId(projectIdFromUrl());
    const onOpenProjectEvent = (event: Event) => {
      const id = (event as CustomEvent<string>).detail;
      if (id) {
        window.history.pushState({}, '', `${window.location.pathname}?project=${encodeURIComponent(id)}`);
        setOpenProjectId(id);
      }
    };
    const onExitProjectEvent = () => {
      window.history.pushState({}, '', window.location.pathname);
      setOpenProjectId(null);
    };
    window.addEventListener('popstate', onPopState);
    window.addEventListener('air-desktop:open-project', onOpenProjectEvent);
    window.addEventListener('air-desktop:exit-project', onExitProjectEvent);
    return () => {
      window.removeEventListener('popstate', onPopState);
      window.removeEventListener('air-desktop:open-project', onOpenProjectEvent);
      window.removeEventListener('air-desktop:exit-project', onExitProjectEvent);
    };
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
  return (
    <ProjectWorkspace
      key={openProjectId}
      projectId={openProjectId}
      onExit={exitProject}
      accountAction={accountAction}
      guest={guest}
      onRequireAuth={onRequireAuth}
      readOnlyAction={readOnlyAction}
    />
  );
}
