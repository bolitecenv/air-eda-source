import type { LocalizedMessage } from '../common/language';
import type { ModulePortDto } from '../schematic/types';
import type { ProjectDto } from './projectModel';

type Options = {
  projectId: string;
  activeModuleId: string | null;
  topModuleId: string | null;
  setActiveModuleId: (id: string | null) => void;
  refreshHierarchy: () => void;
  setProject: (project: ProjectDto) => void;
  setBusy: (busy: boolean) => void;
  setStatus: (status: LocalizedMessage) => void;
};

/** Module mutations over changesets; the backend owns hierarchy validation. */
export function useModuleOperations({ projectId, activeModuleId, topModuleId, setActiveModuleId, refreshHierarchy, setProject, setBusy, setStatus }: Options) {
  async function applyChangeset(idPrefix: string, rationale: string, operations: unknown[]): Promise<ProjectDto> {
    const response = await fetch(`/api/v1/projects/${projectId}/changesets`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        id: `${idPrefix}-${Date.now()}`,
        author: 'user',
        rationale,
        created_at: new Date().toISOString(),
        operations,
      }),
    });
    if (!response.ok) throw new Error(await response.text());
    return ((await response.json()) as { project: ProjectDto }).project;
  }

  function extractReason(error: unknown): string {
    const message = (error as Error).message;
    try {
      return (JSON.parse(message) as { error?: string }).error ?? message;
    } catch {
      return message;
    }
  }

  /// Delete a module definition. The backend refuses to remove the top module
  /// or one that is still instantiated somewhere.
  async function removeModule(moduleId: string) {
    setBusy(true);
    try {
      const nextProject = await applyChangeset('remove-module', `remove module ${moduleId}`, [
        { op: 'remove_module', module_id: moduleId },
      ]);
      setProject(nextProject);
      refreshHierarchy();
      if (activeModuleId === moduleId) {
        setActiveModuleId(topModuleId);
      }
      setStatus({ ja: `モジュールを削除しました: ${moduleId}`, en: `Module deleted: ${moduleId}` });
    } catch (error) {
      setStatus({ ja: `モジュールの削除に失敗: ${extractReason(error)}`, en: `Could not delete the module: ${extractReason(error)}` });
    } finally {
      setBusy(false);
    }
  }

  async function applyModuleEdit(operation: unknown, rationale: string, done: LocalizedMessage): Promise<boolean> {
    setBusy(true);
    try {
      const nextProject = await applyChangeset('module', rationale, [operation]);
      setProject(nextProject);
      refreshHierarchy();
      setStatus(done);
      return true;
    } catch (error) {
      setStatus({ ja: `失敗: ${extractReason(error)}`, en: `Operation failed: ${extractReason(error)}` });
      return false;
    } finally {
      setBusy(false);
    }
  }

  function updateModule(moduleId: string, name: string): Promise<boolean> {
    return applyModuleEdit(
      { op: 'update_module', module_id: moduleId, name, description: null },
      `rename module ${moduleId}`,
      { ja: `モジュール名を変更しました: ${name}`, en: `Module renamed: ${name}` },
    );
  }

  function updateModulePort(moduleId: string, portId: string, port: ModulePortDto): Promise<boolean> {
    return applyModuleEdit(
      { op: 'update_module_port', module_id: moduleId, port_id: portId, port },
      `update port ${portId} in ${moduleId}`,
      { ja: `ポートを更新しました: ${port.name}`, en: `Port updated: ${port.name}` },
    );
  }

  return { removeModule, updateModule, updateModulePort };
}
