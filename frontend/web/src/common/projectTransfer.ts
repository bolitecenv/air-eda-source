export async function apiError(response: Response): Promise<Error> {
  if (response.status === 401 && typeof window !== 'undefined') window.dispatchEvent(new Event('air-auth-expired'));
  const body = await response.json().catch(() => null) as { error?: string } | null;
  return new Error(body?.error ?? `HTTP ${response.status}`);
}

export async function downloadProject(projectId: string, version?: number, includeHistory = false): Promise<void> {
  const query = new URLSearchParams();
  if (version !== undefined) query.set('version', String(version));
  if (includeHistory) query.set('include_history', 'true');
  const response = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/download?${query}`);
  if (!response.ok) throw await apiError(response);
  const blob = await response.blob();
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = url;
  anchor.download = response.headers.get('content-disposition')?.match(/filename="([^"]+)"/)?.[1]
    ?? `${projectId}.air-eda.zip`;
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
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
