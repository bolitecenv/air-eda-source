import { useState } from 'react';
import type { ProjectDto } from './projectModel';

type Options = {
  projectId: string;
  activeModuleId: string | null;
  topModuleId: string | null;
  setActiveModuleId: (id: string | null) => void;
  refreshHierarchy: () => void;
  setProject: (project: ProjectDto) => void;
  setBusy: (busy: boolean) => void;
  setStatus: (status: string) => void;
};

/** Module commands share transport; the backend owns interface validation. */
export function useModuleOperations({ projectId, activeModuleId, topModuleId, setActiveModuleId, refreshHierarchy, setProject, setBusy, setStatus }: Options) {
  const [moduleError, setModuleError] = useState<string | null>(null);

  async function applyOperations(id: string, rationale: string, operations: unknown[]): Promise<ProjectDto> {
    const response = await fetch(`/api/v1/projects/${projectId}/changesets`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ id, author: 'user', rationale, created_at: new Date().toISOString(), operations }),
    });
    if (!response.ok) throw new Error(await response.text());
    return ((await response.json()) as { project: ProjectDto }).project;
  }

  /// Delete a module definition. The backend refuses to remove the top module
  /// or one that is still instantiated somewhere, so the guard rails are its
  /// job — this only reports what it says.
  async function removeModule(moduleId: string) {
    setBusy(true);
    try {
      const nextProject = await applyOperations(`remove-module-${Date.now()}`, `remove module ${moduleId}`, [{ op: 'remove_module', module_id: moduleId }]);
      setProject(nextProject);
      refreshHierarchy();
      if (activeModuleId === moduleId) {
        setActiveModuleId(topModuleId);
      }
      setStatus(`モジュールを削除しました: ${moduleId}`);
    } catch (error) {
      setStatus(`モジュールの削除に失敗: ${(error as Error).message}`);
    } finally {
      setBusy(false);
    }
  }

  /// Apply one module-interface operation. The backend holds the rules —
  /// a port that is still wired cannot be changed or dropped — so this reports
  /// its answer rather than pre-judging the edit.
  async function applyModuleOperation(operation: unknown, rationale: string, done: string) {
    setBusy(true);
    setModuleError(null);
    try {
      const nextProject = await applyOperations(`module-${Date.now()}`, rationale, [operation]);
      setProject(nextProject);
      refreshHierarchy();
      setStatus(done);
    } catch (error) {
      const message = (error as Error).message;
      // The backend's own words: it knows why (a port still wired, a module
      // still placed), and guessing here would only paraphrase it wrong.
      let reason = message;
      try {
        reason = (JSON.parse(message) as { error?: string }).error ?? message;
      } catch {
        // Not JSON — keep the raw text.
      }
      setModuleError(reason);
      setStatus(`失敗: ${reason}`);
    } finally {
      setBusy(false);
    }
  }

  return { moduleError, setModuleError, removeModule, applyModuleOperation };
}
