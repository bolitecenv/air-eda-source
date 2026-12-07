import { useEffect, useState, type ChangeEvent, type FormEvent } from 'react';
import { WorkspaceIcon } from '../project/WorkspaceIcon';
import './local-projects.css';
import { KiCadLibraries } from './KiCadLibraries';
import { importProject } from '../common/projectTransfer';
import { jsonRequest, workspaceApi, type ProjectSummary } from '../project/workspaceApi';

export function LocalDashboard({ onOpen }: { onOpen: (id: string) => void }) {
  const [projects, setProjects] = useState<ProjectSummary[] | null>(null);
  const [name, setName] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    const controller = new AbortController();
    workspaceApi<ProjectSummary[]>('/api/v1/projects', { signal: controller.signal })
      .then(setProjects)
      .catch((cause: Error) => { if (!controller.signal.aborted) setError(cause.message); });
    return () => controller.abort();
  }, []);

  async function create(event: FormEvent) {
    event.preventDefault();
    if (!name.trim() || busy) return;
    setError('');
    setBusy(true);
    try {
      const project = await workspaceApi<{ id: string }>('/api/v1/projects',
        jsonRequest('POST', { id: crypto.randomUUID(), name: name.trim(), visibility: 'private' }));
      onOpen(project.id);
    } catch (cause) {
      setError((cause as Error).message);
      setBusy(false);
    }
  }

  async function openArchive(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    if (!file || busy) return;
    event.target.value = '';
    setError('');
    setBusy(true);
    try {
      onOpen(await importProject(file, crypto.randomUUID()));
    } catch (cause) {
      setError((cause as Error).message);
      setBusy(false);
    }
  }

  return <main className="local-projects project-light">
    <div className="local-projects-inner">
      <header>
        <h1>ローカルプロジェクト</h1>
      </header>
      <div className="local-project-actions">
        <form className="local-create" onSubmit={create}>
          <label htmlFor="local-project-name">プロジェクト名</label>
          <input id="local-project-name" required value={name} maxLength={120} onChange={(event) => setName(event.target.value)} />
          <button type="submit" disabled={busy || !name.trim()}>新規作成</button>
        </form>
        <label className="local-import"><WorkspaceIcon name="upload" size={17} />プロジェクトZIPを開く <input type="file" accept=".zip" disabled={busy} onChange={openArchive} /></label>
      </div>
      {busy && <p role="status">プロジェクトを開いています…</p>}
      {error && <p role="alert">{error}</p>}
      <section aria-labelledby="saved-projects">
        <h2 id="saved-projects">保存済みのプロジェクト</h2>
        {projects === null && !error && <p role="status">読み込み中…</p>}
        {projects?.length === 0 && <p className="local-empty">保存済みのプロジェクトはありません。</p>}
        <ul className="local-project-list">{projects?.map((project) => <li key={project.id}>
          <button type="button" disabled={busy} className="project-document-row" onClick={() => onOpen(project.id)}>
            <WorkspaceIcon name="folder" size={20} /><span>{project.name}</span><WorkspaceIcon name="chevron" size={16} />
          </button>
        </li>)}</ul>
      </section>
      <KiCadLibraries />
    </div>
  </main>;
}
