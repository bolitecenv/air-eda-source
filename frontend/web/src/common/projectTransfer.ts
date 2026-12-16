import { downloadBlob } from './downloadFiles';

export async function apiError(response: Response): Promise<Error> {
  if (response.status === 401 && typeof window !== 'undefined') window.dispatchEvent(new Event('air-auth-expired'));
  const body = await response.json().catch(() => null) as { error?: unknown; message?: unknown } | null;
  const detail = [body?.error, body?.message].find((item): item is string => typeof item === 'string' && !!item.trim());
  return new Error(detail ?? `HTTP ${response.status}`);
}

export async function downloadProject(
  projectId: string,
  version?: number,
  includeHistory = false,
): Promise<{ saved: boolean; path?: string }> {
  const query = new URLSearchParams();
  if (version !== undefined) query.set('version', String(version));
  if (includeHistory) query.set('include_history', 'true');
  const response = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/download?${query}`);
  if (!response.ok) throw await apiError(response);
  const blob = await response.blob();
  const filename = response.headers.get('content-disposition')?.match(/filename="([^"]+)"/)?.[1]
    ?? `${projectId}.air-eda.zip`;
  const saveZip = typeof window !== 'undefined'
    ? (window as Window & { airDesktop?: { saveZip?: (name: string, bytes: Uint8Array) => Promise<{ saved: boolean; path?: string }> } }).airDesktop?.saveZip
    : undefined;
  if (saveZip) {
    const bytes = new Uint8Array(await blob.arrayBuffer());
    return await saveZip(filename, bytes);
  }
  downloadBlob(blob, filename);
  return { saved: true };
}

export async function importProject(file: File, projectId: string, options?: { visibility: 'public' | 'private'; team_id: string | null; description: string }): Promise<string> {
  if (file.size > 64 * 1024 * 1024) throw new Error('取り込みファイルは 64 MiB 以下にしてください。');
  const query = new URLSearchParams({ project_id: projectId });
  if (options) { query.set('visibility', options.visibility); query.set('description', options.description); if (options.team_id) query.set('team_id', options.team_id); }
  const response = await fetch(`/api/v1/projects/import?${query}`, {
    method: 'POST', headers: { 'Content-Type': 'application/zip' }, body: file,
  });
  if (!response.ok) throw await apiError(response);
  return ((await response.json()) as { id: string }).id;
}
