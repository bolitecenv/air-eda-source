import { useSyncExternalStore } from 'react';
import { invalidateComponentIndex, invalidateFootprintIndex } from '../common/libraryCatalog';
import { jsonRequest, workspaceApi } from '../project/workspaceApi';

export type Registry = { version: string; families: Record<string, boolean> };
export const registryPath = '/api/v1/local-library/registry';

type Download = { running: boolean; completed: number; total: number; error: string; revision: number };
let progress: Download = { running: false, completed: 0, total: 0, error: '', revision: 0 };
const listeners = new Set<() => void>();
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
function update(change: Partial<Download>) {
  progress = { ...progress, ...change };
  listeners.forEach(listener => listener());
}
export function useRegistryDownload() {
  return useSyncExternalStore(subscribe, () => progress);
}

// Keep the download running when the user returns to the project screen. Each
// committed batch also survives a restart. Always ask the server what is missing.
export async function downloadMissingFamilies() {
  if (progress.running) return;
  update({ running: true, completed: 0, total: 0, error: '' });
  try {
    const registry = await workspaceApi<Registry>(registryPath);
    const missing = Object.keys(registry.families).filter(family => !registry.families[family]);
    update({ total: missing.length });
    for (let i = 0; i < missing.length; i += 12) {
      const batch = missing.slice(i, i + 12);
      await workspaceApi('/api/v1/local-library/install-batch', jsonRequest('POST', batch));
      invalidateComponentIndex();
      invalidateFootprintIndex();
      update({ completed: i + batch.length });
    }
  } catch (error) {
    update({ error: error instanceof Error ? error.message : String(error) });
  } finally {
    update({ running: false, revision: progress.revision + 1 });
  }
}
