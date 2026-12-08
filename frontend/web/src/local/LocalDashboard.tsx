import { useText } from '../common/language';
import { LanguageSettings } from '../project/LanguageSettings';
import { DesktopUpdates } from './DesktopUpdates';
import { useEffect, useState } from 'react';
import { WorkspaceIcon as Icon } from '../project/WorkspaceIcon';
import { ProjectBrand, ProjectPreview, ProjectViewToggle } from '../project/ProjectHome';
import { WorkspaceDialog } from '../project/WorkspaceDialog';
import { LibraryManager } from '../library/LibraryManager';
import { importProject } from '../common/projectTransfer';
import { jsonRequest, workspaceApi, type ProjectSummary } from '../project/workspaceApi';
import { cloudCall, type CloudState, type ProjectTeam } from './cloudWorkspace';
import sampleZip from '../../../../docs/samples/rc-low-pass.air-eda.zip?url';
import samplePreview from './rc-preview.svg?url';
import './local-projects.css';

const sections = { local: 'このPC', mine: 'マイクラウド', team: 'チーム', public: '公開プロジェクト', library: '部品ライブラリー' } as const;
const icons = { local: 'folder', mine: 'lock', team: 'team', public: 'globe', library: 'symbol' } as const;
type Section = keyof typeof sections;
type Dialog = { kind: 'create' } | { kind: 'publish'; project: ProjectSummary } | { kind: 'team'; project: ProjectSummary; choices: ProjectTeam[] };
const remotePreview = (id: string) => cloudCall<string>('preview', id);
const formatDate = new Intl.DateTimeFormat('ja-JP', { year: 'numeric', month: 'short', day: 'numeric' });
const initialCloud: CloudState = { connected: false, origin: '', links: {}, sources: {} };

export function LocalDashboard({ onOpen }: { onOpen: (id: string) => void }) {
  const t = useText();
  const [section, setSection] = useState<Section>('local');
  const [projects, setProjects] = useState<ProjectSummary[] | null>(null);
  const [cloud, setCloud] = useState(initialCloud);
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const [teams, setTeams] = useState<ProjectTeam[]>([]);
  const [teamId, setTeamId] = useState('');
  const [destination, setDestination] = useState('');
  const [name, setName] = useState('');
  const [query, setQuery] = useState('');
  const [layout, setLayout] = useState<'list' | 'grid'>('grid');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [sharedUrl, setSharedUrl] = useState('');
  const [busy, setBusy] = useState(false);
  const [reload, setReload] = useState(0);
  const desktop = !!window.airDesktop;
  const remote = section === 'mine' || section === 'public' || section === 'team';

  useEffect(() => {
    let active = true;
    setProjects(null);
    async function load() {
      const state = desktop ? await cloudCall<CloudState>('status') : initialCloud;
      if (!active) return;
      setCloud(state);
      if (section === 'team' && state.connected) {
        const choices = await cloudCall<ProjectTeam[]>('teams');
        if (!active) return;
        setTeams(choices);
        const selected = choices.find(t => t.id === teamId) || choices[0];
        if (selected && selected.id !== teamId) { setTeamId(selected.id); return; }
        const list = selected ? await cloudCall<ProjectSummary[]>('team-projects', undefined, selected.id) : [];
        if (active) setProjects(list);
        return;
      }
      const list = section === 'local' ? await workspaceApi<ProjectSummary[]>('/api/v1/projects') :
        remote && state.connected ? await cloudCall<ProjectSummary[]>(section as 'mine' | 'public') : [];
      if (active) setProjects(list);
    }
    load().catch(e => { if (active) { setError(e.message); setProjects([]); } });
    return () => { active = false; };
  }, [section, remote, reload, desktop, teamId]);

  function navigate(next: Section) {
    if (next !== section) setProjects(null);
    setSection(next); setQuery(''); setError(''); setNotice(''); setSharedUrl('');
  }
  async function run(work: () => Promise<void>) {
    if (busy) return;
    setBusy(true); setError(''); setNotice(''); setSharedUrl('');
    try { await work(); }
    catch (cause) { setError((cause as Error).message.replace(/^Error invoking remote method '[^']+': Error: /, '')); }
    finally { setBusy(false); setReload(n => n + 1); }
  }
  const visible = (projects ?? []).filter(p => (p.name + ' ' + p.owner_name).toLowerCase().includes(query.trim().toLowerCase()));
  async function importSample() {
    const response = await fetch(sampleZip);
    if (!response.ok) throw new Error('サンプルを読み込めませんでした。');
    onOpen(await importProject(new File([await response.blob()], 'rc-low-pass.air-eda.zip'), crypto.randomUUID()));
  }
  const connect = () => run(async () => { await cloudCall('login'); });
  const openWeb = (id: string) => run(async () => { await cloudCall('web', id); });
  function transfer(action: 'push' | 'pull' | 'publish' | 'push-team', id: string, team?: string) {
    return run(async () => {
      const result = await cloudCall<{url?: string}>(action, id, team);
      setSharedUrl(result.url || '');
      setNotice(action === 'publish' ? 'この版の公開コピーを作成しました。' : action === 'pull' ? 'このPCに更新を取り込みました。' : action === 'push-team' || cloud.links[id]?.teamId ? 'チームに保存しました。' : 'マイクラウドに保存しました。');
      setDialog(null);
    });
  }
  return <main className="project-dashboard desktop-home project-light">
    <header className="ws-topbar"><ProjectBrand /><span className="ws-topbar-section">{t('プロジェクト', 'Projects')}</span>
      {desktop && <button className="home-account" disabled={busy} onClick={() => cloud.connected
        ? run(async () => { await cloudCall('logout'); }) : connect()}><Icon name={cloud.connected ? 'logout' : 'globe'} />
        {cloud.connected ? 'クラウド接続を解除' : 'AIR-eda Web に接続'}</button>}
      <LanguageSettings />
      {desktop && <DesktopUpdates />}
    </header>
    <aside className="ws-sidebar"><nav aria-label="プロジェクトの場所">
      {(Object.keys(sections) as Section[]).filter(s => desktop || s === 'local' || s === 'library').map(s =>
        <button key={s} disabled={busy} aria-current={s === section ? 'page' : undefined} className={s === section ? 'active' : ''}
          onClick={() => navigate(s)}><Icon name={icons[s]} />{sections[s]}</button>)}
    </nav></aside>
    <section className="ws-main">
      <header className="ws-page-heading"><div><div className="ws-breadcrumb">ワークスペース <Icon name="chevron" size={13} /> {sections[section]}</div>
        <h1>{section === 'local' ? t('ローカルプロジェクト', 'Local projects') : sections[section]}</h1></div>
        {section === 'local' && <div className="home-actions"><label className="home-file"><Icon name="upload" size={16} /> {t('ZIPを開く', 'Open project ZIP')}
          <input type="file" aria-label={t('プロジェクトZIPを開く', 'Open project ZIP')} accept=".zip" disabled={busy} onChange={e => {
            const file = e.target.files?.[0]; e.target.value = ''; if (file) void run(async () => onOpen(await importProject(file,crypto.randomUUID())));
          }} /></label><button className="home-primary" disabled={busy} onClick={() => { setName(''); setDialog({kind:'create'}); }}><Icon name="plus" size={16}/>{t('新規プロジェクト', 'New project')}</button></div>}
      </header>
      {section === 'team' && cloud.connected && teams.length > 0 && <label>表示するチーム
        <select value={teamId} disabled={busy} onChange={e => setTeamId(e.target.value)}>
          {teams.map(t => <option key={t.id} value={t.id}>{t.name}</option>)}
        </select></label>}
      {error && <p className="home-error" role="alert">{error}</p>}
      {notice && <p className="home-notice" role="status">{notice} {sharedUrl && <a href={sharedUrl} target="_blank" rel="noreferrer">Webで開く</a>}</p>}
      {busy && <p role="status">{t('処理中…', 'Working…')}</p>}
      {section === 'library' ? <LibraryManager desktop={desktop} connected={cloud.connected} connect={connect}/> : remote && !cloud.connected ?
        <div className="home-empty"><Icon name={icons[section]} size={36} /><h2>{sections[section]}を開く</h2>
          <p>ブラウザーで AIR-eda Web にログインすると、ここから設計を取り込めます。</p>
          <button className="home-primary" disabled={busy} onClick={connect}>ブラウザーで接続</button></div> :
        <>
          {section === 'local' && projects?.length === 0 && !error && <div className="home-sample">
            <div><h2>RC ローパスフィルタ</h2><p>サンプルの回路図と基板を、このPCで編集できます。</p>
              <button disabled={busy} onClick={() => run(importSample)}>サンプルを開く <Icon name="chevron" size={15}/></button></div>
            <img src={samplePreview} alt="RC ローパスフィルタの基板" /></div>}
          <div className="home-tools"><h2>{section === 'local' ? t('最近のプロジェクト', 'Recent projects') : t('プロジェクト一覧', 'Projects')}</h2>
            <label className="ws-search"><Icon name="search" size={16}/><input type="search" aria-label="プロジェクトを検索" placeholder="プロジェクトを検索" value={query} onChange={e => setQuery(e.target.value)} /></label>
            <ProjectViewToggle layout={layout} onChange={setLayout} /></div>
          {projects === null ? <p role="status">{t('読み込み中…', 'Loading…')}</p> : !visible.length ? <p className="home-no-results">{query ? t('一致するプロジェクトはありません。', 'No matching projects.') : t('プロジェクトはまだありません。', 'No saved projects yet.')}</p> :
          <ul className={'home-projects ' + layout}>{visible.map(p => {
            const link = cloud.links[p.id];
            const title = p.name || p.id;
            const source = cloud.sources[p.id];
            return <li key={p.id}><button className="home-open" aria-label={title} disabled={busy} onClick={() => remote ? openWeb(p.id) : onOpen(p.id)}>
              <ProjectPreview project={p} loadRemote={remote ? remotePreview : undefined} />
              <span className="home-info"><strong>{title}</strong><small>{remote && p.owner_name + ' · '}{p.component_count} 部品 · {p.net_count} ネット</small>
                <small>{p.updated_at ? formatDate.format(p.updated_at*1000) + ' 更新' : '作成直後'}</small></span></button>
              {source && <button disabled={busy} onClick={() => openWeb(source.remote)}>元の設計 · {source.author}</button>}
              {remote ? <button disabled={busy} onClick={() => run(async () => {
                const result = await cloudCall<{id:string}>(section === 'team' ? 'team-checkout' : section === 'mine' ? 'checkout' : 'copy', p.id, section === 'team' ? teamId : undefined); onOpen(result.id);
              })}>このPCにコピー</button> : desktop && cloud.connected && <div className="home-card-actions">
                <button disabled={busy} onClick={() => transfer('push',p.id)}>{link && !link.fork ? '変更を送る' : 'マイクラウドに保存'}</button>
                {(!link || link.fork) && <button disabled={busy} onClick={() => run(async () => {
                  const choices = (await cloudCall<ProjectTeam[]>('teams')).filter(t => t.role === 'owner' || t.role === 'editor');
                  setDestination(choices.length === 1 ? choices[0].id : '');
                  setDialog({kind:'team', project:p, choices});
                })}>チームに保存</button>}
                {link && <button disabled={busy} onClick={() => transfer('pull',p.id)}>更新を取り込む</button>}
                {link && !link.fork && <button disabled={busy} onClick={() => openWeb(link.remote)}>Webで開く</button>}
                <button disabled={busy} onClick={() => setDialog({kind:'publish',project:p})}>公開する</button>
              </div>}
            </li>;
          })}</ul>}
        </>}
    </section>
    {dialog && <WorkspaceDialog title={dialog.kind === 'create' ? '新規プロジェクト' : dialog.kind === 'team' ? 'チームに保存' : 'この版を公開する'} busy={busy} onClose={() => setDialog(null)}>
      {dialog.kind === 'create' ? <form onSubmit={e => { e.preventDefault(); if (name.trim()) void run(async () => {
        const p = await workspaceApi<{id:string}>('/api/v1/projects',jsonRequest('POST',{ id:crypto.randomUUID(),name:name.trim(),visibility:'private' })); onOpen(p.id);
      }); }}><label>{t('プロジェクト名', 'Project name')}<input autoFocus required maxLength={120} value={name} onChange={e => setName(e.target.value)}/></label><button disabled={busy || !name.trim()} className="home-primary">{t('新規作成', 'Create project')}</button></form> :
        dialog.kind === 'team' ? <form onSubmit={e => { e.preventDefault(); if (destination) void transfer('push-team', dialog.project.id, destination); }}>
          <p>「{dialog.project.name}」をチーム限定で共有します。</p>
          {dialog.choices.length ? <label>保存先チーム<select value={destination} onChange={e => setDestination(e.target.value)} required>
            <option value="">チームを選択</option>
            {dialog.choices.map(t => <option key={t.id} value={t.id}>{t.name}</option>)}
          </select></label> : <p>保存にはチームのオーナーまたは編集者権限が必要です。</p>}
          <button className="home-primary" disabled={busy || !destination}>チームに保存</button>
        </form> : <><p>「{dialog.project.name}」の現在の回路図・基板・使用部品を公開ギャラリーに掲載します。他の利用者がコピーできます。</p>
        <button disabled={busy} className="home-primary" onClick={() => transfer('publish',dialog.project.id)}>公開コピーを作成</button></>}
      {error && <p className="home-error" role="alert">{error}</p>}
    </WorkspaceDialog>}
  </main>;
}
