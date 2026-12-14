import { jsonRequest, workspaceApi } from '../project/workspaceApi';

export type ProjectFolderStatus =
  | { linked: false }
  | {
      linked: true;
      folder_path: string;
      last_synced_hash: string;
      last_synced_at: number;
      exists: boolean;
    };

export type OpenFolderResult = {
  id: string;
  name: string;
  folder_path: string;
  created: boolean;
  updated: boolean;
  last_synced_hash: string;
};

export type CreateFolderResult = {
  id: string;
  name: string;
  folder_path: string;
  last_synced_hash: string;
};

export type SyncFolderResult = {
  linked: true;
  updated: boolean;
  folder_path: string;
  last_synced_hash: string;
  exists: boolean;
};

export function isLocalFolderSupported(): boolean {
  const hasDesktop = typeof window !== 'undefined'
    && Boolean((window as Window & { airDesktop?: unknown }).airDesktop);
  return hasDesktop || import.meta.env.MODE === 'oss';
}

export function formatShortFolderPath(fullPath: string): string {
  const parts = fullPath.split(/[\\/]+/).filter(Boolean);
  if (parts.length <= 2) return fullPath;
  return `…/${parts.slice(-2).join('/')}`;
}

export type FolderEntry = {
  name: string;
  path: string;
  has_project: boolean;
  has_git: boolean;
};

export type FolderShortcut = {
  label: string;
  english_label: string;
  path: string;
};

export type FolderBrowseResult = {
  path: string;
  parent: string | null;
  has_project: boolean;
  has_git: boolean;
  shortcuts: FolderShortcut[];
  entries: FolderEntry[];
};

export function browseLocalFolders(path?: string): Promise<FolderBrowseResult> {
  const query = path ? `?path=${encodeURIComponent(path)}` : '';
  return workspaceApi<FolderBrowseResult>(`/api/v1/local/folders/browse${query}`);
}

export function createLocalSubfolder(parent: string, name: string): Promise<{ name: string; path: string }> {
  return workspaceApi<{ name: string; path: string }>(
    '/api/v1/local/folders/mkdir',
    jsonRequest('POST', { parent, name }),
  );
}

export function openProjectFolder(path: string): Promise<OpenFolderResult> {
  return workspaceApi<OpenFolderResult>('/api/v1/local/folders/open', jsonRequest('POST', { path }));
}

export function createProjectInFolder(path: string, name: string, fabrication_profile?: import('../pcb/fabrication').Profile, via_in_pad_plan?: import('../pcb/usePcbDesignRules').ViaInPadPlan): Promise<CreateFolderResult> {
  return workspaceApi<CreateFolderResult>('/api/v1/local/folders/create', jsonRequest('POST', { path, name, fabrication_profile, via_in_pad_plan }));
}

export function getProjectFolder(projectId: string): Promise<ProjectFolderStatus> {
  return workspaceApi<ProjectFolderStatus>(`/api/v1/projects/${encodeURIComponent(projectId)}/folder`);
}

export function linkProjectFolder(projectId: string, path: string): Promise<ProjectFolderStatus> {
  return workspaceApi<ProjectFolderStatus>(
    `/api/v1/projects/${encodeURIComponent(projectId)}/folder/link`,
    jsonRequest('POST', { path }),
  );
}

export function syncProjectFolder(projectId: string): Promise<SyncFolderResult> {
  return workspaceApi<SyncFolderResult>(
    `/api/v1/projects/${encodeURIComponent(projectId)}/folder/sync`,
    { method: 'POST' },
  );
}

export function unlinkProjectFolder(projectId: string): Promise<{ linked: false }> {
  return workspaceApi<{ linked: false }>(
    `/api/v1/projects/${encodeURIComponent(projectId)}/folder`,
    { method: 'DELETE' },
  );
}
