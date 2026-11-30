import { useEffect, useState, type FormEvent } from 'react';
import { jsonRequest, workspaceApi, type ProjectSummary } from '../project/workspaceApi';

export function LocalDashboard({ onOpen }: { onOpen: (id: string) => void }) {
  const [projects, setProjects] = useState<ProjectSummary[] | null>(null);
  const [name, setName] = useState('');
  const [error, setError] = useState('');
  const [creating, setCreating] = useState(false);
  useEffect(() => {
    const controller = new AbortController();
    workspaceApi<ProjectSummary[]>('/api/v1/projects', { signal: controller.signal })
      .then(setProjects)
      .catch((cause: Error) => { if (!controller.signal.aborted) setError(cause.message); });
    return () => controller.abort();
  }, []);

  async function create(event: FormEvent) {
    event.preventDefault();
    if (!name.trim() || creating) return;
    setError('');
    setCreating(true);
    try {
      const project = await workspaceApi<{ id: string }>('/api/v1/projects',
        jsonRequest('POST', { id: crypto.randomUUID(), name: name.trim(), visibility: 'private' }));
      onOpen(project.id);
    } catch (cause) {
      setError((cause as Error).message);
      setCreating(false);
    }
  }

  return <main className="project-overview project-light">
    <h1>ローカルプロジェクト</h1>
    <form onSubmit={create}>
      <label>プロジェクト名 <input value={name} maxLength={120} onChange={(event) => setName(event.target.value)} /></label>
      <button type="submit" disabled={creating || !name.trim()}>新規作成</button>
    </form>
    {error && <p role="alert">{error}</p>}
    <h2>保存済みのプロジェクト</h2>
    {projects === null && !error && <p role="status">読み込み中…</p>}
    {projects?.length === 0 && <p>保存済みのプロジェクトはありません。</p>}
    <ul>{projects?.map((project) => <li key={project.id}>
      <button type="button" onClick={() => onOpen(project.id)}>{project.name}</button>
    </li>)}</ul>
  </main>;
}
