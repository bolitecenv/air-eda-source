import { useLabel } from '../common/labels';
import { useErrorText } from '../common/language';
import { AgentMonitor } from "./AgentMonitor";
import type { ViaInPadPlan } from '../pcb/usePcbDesignRules';
import { ProfileFields, ViaPlanField } from '../pcb/panels/Fabrication';
import { initialProfile, type Profile } from '../pcb/fabrication';
import { useEffect, useState } from 'react';
import { useText } from '../common/language';
import { useWorkspaceTheme } from '../common/workspaceTheme';
import { WorkspaceIcon as Icon } from '../project/WorkspaceIcon';
import {ProjectSettings,type EditMode} from '../project/ProjectSettings';
import { ProjectPreview, ProjectViewToggle } from '../project/ProjectHome';
import { WorkspaceDialog } from '../project/WorkspaceDialog';
import { EditorSettingsModal } from '../project/EditorSettingsModal';
import { LibraryManager } from '../library/LibraryManager';
import { apiError, downloadProject, importProject } from '../common/projectTransfer';
import { jsonRequest, workspaceApi, type ProjectSummary } from '../project/workspaceApi';
import { cloudCall, type CloudOpenRemoteResult, type CloudState, type CloudSyncActionResult, type ProjectTeam } from './cloudWorkspace';
import { FolderBrowserDialog } from './FolderBrowserDialog';
import { createProjectInFolder, formatShortFolderPath, openProjectFolder } from './projectFolders';
import sampleZip from '../../../../docs/samples/rc-low-pass.air-eda.zip?url';
import samplePreview from './rc-preview.svg?url';
import appMark from './desktop-mark.svg?url';
import './local-projects.css';


const icons = { local: 'folder', mine: 'lock', team: 'team', public: 'globe', library: 'symbol' } as const;
type Section = 'local' | 'mine' | 'team' | 'public' | 'library';
type Dialog =
  | { kind: 'create' }
  | { kind: 'publish'; project: ProjectSummary }
  | { kind: 'team'; project: ProjectSummary; choices: ProjectTeam[] }
  | { kind: 'delete-local'; project: ProjectSummary }
  | { kind: 'delete-remote'; project: ProjectSummary };
const remotePreview = (id: string) => cloudCall<string>('preview', id);

const initialCloud: CloudState = { connected: false, origin: '', links: {}, sources: {} };

function localProjectsSignature(list: ProjectSummary[]): string {
  return list
    .map((p) => `${p.id}|${p.name}|${p.updated_at}|${p.component_count}|${p.net_count}|${p.board_part_count}|${p.folder_path ?? ''}`)
    .join('\n');
}

export function LocalDashboard({ onOpen }: { onOpen: (id: string) => void }) {
  const labelText = useLabel();
  const { theme, ready: themeReady } = useWorkspaceTheme();
  const [appearanceOpen, setAppearanceOpen] = useState(false);
  const describeError = useErrorText();
  const t = useText();
  const sections: Record<Section, string> = {
    local: labelText('thisComputer'), mine: t('マイクラウド', 'My Cloud'), team: t('チーム', 'Team'),
    public: t('公開プロジェクト', 'Public projects'), library: t('部品ライブラリー', 'Parts library'),
  };
  const formatDate = new Intl.DateTimeFormat(t('ja-JP','en-US'), {year:'numeric', month:'short', day:'numeric'});
  const [section, setSection] = useState<Section>('local');
  const [projects, setProjects] = useState<ProjectSummary[] | null>(null);
  const [cloud, setCloud] = useState(initialCloud);
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const [teams, setTeams] = useState<ProjectTeam[]>([]);
  const [teamId, setTeamId] = useState('');
  const [destination, setDestination] = useState('');
  const [viaPlan,setViaPlan] = useState<ViaInPadPlan>('unspecified');
  const [profile, setProfile] = useState<Profile>();
  const [name, setName] = useState('');
  const [folderPath, setFolderPath] = useState('');
  const [alsoDeleteCloud, setAlsoDeleteCloud] = useState(false);
  const [folderBrowserMode, setFolderBrowserMode] = useState<'open' | 'create' | null>(null);
  const [edit,setEdit]=useState<{id:string;mode:EditMode}>();
  const [archived,showArchived]=useState(false);
  useEffect(()=>{
    const dismiss=(e:PointerEvent)=>document.querySelectorAll<HTMLDetailsElement>('.pi-menu[open]').forEach(el=>{
      if(!el.contains(e.target as Node))el.open=false;
    });
    document.addEventListener('pointerdown',dismiss);
    return ()=>document.removeEventListener('pointerdown',dismiss);
  },[]);
  const [query, setQuery] = useState('');
  const [layout, setLayout] = useState<'list' | 'grid'>('grid');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [sharedUrl, setSharedUrl] = useState('');
  const [busy, setBusy] = useState(false);
  const [reload, setReload] = useState(0);
  const [dragOverZip, setDragOverZip] = useState(false);
  const desktop = !!window.airDesktop;
  const remote = section === 'mine' || section === 'public' || section === 'team';

  useEffect(() => {
    const onNewProject = () => { setSection('local'); setProfile(undefined); setName(''); setFolderPath(''); setDialog({ kind: 'create' }); };
    window.addEventListener('air-desktop:new-project', onNewProject);
    return () => window.removeEventListener('air-desktop:new-project', onNewProject);
  }, []);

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

  // Once connected to the cloud on desktop, silently pull shared 3D models into
  // the local footprint-models store so 3D viewer and export_board_3d use them.
  useEffect(() => {
    if (!desktop || !cloud.connected) return;
    const key = `air-eda:model-synced:${cloud.origin}:${cloud.accountName || ''}`;
    if (sessionStorage.getItem(key)) return;
    sessionStorage.setItem(key, '1');
    void cloudCall('model-sync-from-cloud').catch(() => {
      sessionStorage.removeItem(key);
    });
  }, [desktop, cloud.connected, cloud.origin, cloud.accountName]);

  // Keep the local project list live-synced so projects created or updated by
  // an AI agent over MCP appear automatically without reloading the Home screen.
  useEffect(() => {
    if (section !== 'local') return;
    let active = true;
    let inFlight = false;
    const syncLocal = async () => {
      if (!active || inFlight || document.visibilityState === 'hidden') return;
      inFlight = true;
      try {
        const list = await workspaceApi<ProjectSummary[]>('/api/v1/projects');
        if (!active) return;
        setProjects((current) => {
          if (current && localProjectsSignature(current) === localProjectsSignature(list)) {
            return current;
          }
          return list;
        });
      } catch {
        // Transient error — next tick retries silently.
      } finally {
        inFlight = false;
      }
    };
    const timer = window.setInterval(() => { void syncLocal(); }, 2500);
    const onFocusOrVisible = () => { void syncLocal(); };
    window.addEventListener('focus', onFocusOrVisible);
    document.addEventListener('visibilitychange', onFocusOrVisible);
    return () => {
      active = false;
      window.clearInterval(timer);
      window.removeEventListener('focus', onFocusOrVisible);
      document.removeEventListener('visibilitychange', onFocusOrVisible);
    };
  }, [section]);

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
  const visible = (projects ?? []).filter(p => (section!=='local'||!!p.info?.archived===archived)&&[p.name,p.id,p.owner_name,p.description,p.info?.product_number,p.info?.revision,p.info?.stage,p.info?.author,p.info?.organization,...(p.info?.tags??[])].join(' ').toLowerCase().includes(query.trim().toLowerCase()));
  async function importSample() {
    const response = await fetch(sampleZip);
    if (!response.ok) throw new Error(t('サンプルを読み込めませんでした。', 'Could not load the sample project.'));
    onOpen(await importProject(new File([await response.blob()], 'rc-low-pass.air-eda.zip'), crypto.randomUUID()));
  }
  const connect = () => run(async () => { await cloudCall('login'); });
  const openWeb = (id: string) => run(async () => { await cloudCall('web', id); });
  function deleteLocalProject(project: ProjectSummary, deleteCloudCopy: boolean) {
    const link = cloud.links[project.id];
    const title = project.name || project.id;
    return run(async () => {
      if (deleteCloudCopy && desktop && cloud.connected && link && !link.fork) {
        await cloudCall('delete-remote', link.remote);
      }
      const response = await fetch(`/api/v1/projects/${encodeURIComponent(project.id)}`, { method: 'DELETE' });
      if (!response.ok) throw await apiError(response);
      if (desktop) {
        await cloudCall('unlink-local', project.id).catch(() => {});
      }
      setProjects(current => current ? current.filter(item => item.id !== project.id) : current);
      setDialog(null);
      setAlsoDeleteCloud(false);
      setNotice(
        deleteCloudCopy && link && !link.fork
          ? t(`「${title}」をこの PC とクラウドから削除しました。`, `Deleted "${title}" locally and from cloud.`)
          : project.folder_path
            ? t(`「${title}」を一覧から削除しました（フォルダ内のファイルは残っています）。`, `Removed "${title}" from the list (folder files kept).`)
            : t(`「${title}」を削除しました。`, `Deleted "${title}".`),
      );
    });
  }
  function deleteRemoteProject(project: ProjectSummary) {
    const title = project.name || project.id;
    return run(async () => {
      await cloudCall('delete-remote', project.id);
      setProjects(current => current ? current.filter(item => item.id !== project.id) : current);
      setDialog(null);
      setNotice(t(`「${title}」をクラウドから削除しました。`, `Deleted "${title}" from cloud.`));
    });
  }
  function transfer(action: 'push' | 'pull' | 'publish' | 'push-team' | 'sync', id: string, team?: string) {
    return run(async () => {
      if (action === 'sync') {
        const result = await cloudCall<CloudSyncActionResult>('sync', id);
        if (result.action === 'conflict') {
          onOpen(id);
          return;
        }
        setSharedUrl(result.url || '');
        setNotice(
          result.action === 'pushed'
            ? t('変更をクラウドへ同期しました。', 'Synced local changes to cloud.')
            : result.action === 'pulled'
              ? t('クラウドの最新状態を取り込みました。', 'Pulled latest changes from cloud.')
              : t('クラウドと最新状態で同期済みです。', 'Already up to date with cloud.'),
        );
        setDialog(null);
        return;
      }
      const result = await cloudCall<{url?: string}>(action, id, team);
      setSharedUrl(result.url || '');
      setNotice(action === 'publish' ? t('この版の公開コピーを作成しました。', 'Created a public copy of this version.') : action === 'pull' ? t('このPCに更新を取り込みました。', 'Downloaded updates to this computer.') : action === 'push-team' || cloud.links[id]?.teamId ? t('チームに保存しました。', 'Saved to the team.') : t('マイクラウドに保存しました。', 'Saved to My Cloud.'));
      setDialog(null);
    });
  }
  const linkedLocalByRemote = new Map<string, string>();
  for (const [localId, entry] of Object.entries(cloud.links)) {
    if (!entry.fork && entry.remote) {
      linkedLocalByRemote.set(entry.remote, localId);
    }
  }
  function openRemoteInApp(project: ProjectSummary) {
    return run(async () => {
      const action = section === 'team' ? 'open-team-remote' : 'open-remote';
      const result = await cloudCall<CloudOpenRemoteResult>(action, project.id, section === 'team' ? teamId : undefined);
      onOpen(result.id);
    });
  }
  const recent = section === 'local' ? projects?.filter(p=>!p.info?.archived).reduce<ProjectSummary | undefined>(
    (latest, project) => !latest || project.updated_at > latest.updated_at ? project : latest, undefined,
  ) : undefined;
  const firstLaunch = section === 'local' && projects?.length === 0 && !error;
  async function handleOpenFolderAction() {
    if (window.airDesktop?.pickFolder) {
      const picked = await window.airDesktop.pickFolder({
        title: t('プロジェクトフォルダを開く', 'Open project folder'),
      });
      if (!picked) return;
      await run(async () => {
        const opened = await openProjectFolder(picked);
        onOpen(opened.id);
      });
      return;
    }
    setError('');
    setFolderBrowserMode('open');
  }
  async function handlePickCreateFolder() {
    if (window.airDesktop?.pickFolder) {
      const picked = await window.airDesktop.pickFolder({
        title: t('保存先フォルダを選択', 'Choose project folder'),
        create: true,
      });
      if (picked) setFolderPath(picked);
      return;
    }
    setFolderBrowserMode('create');
  }
  const projectActions = <>
    <button className="home-primary" aria-label={t('新規プロジェクト', 'New project')} disabled={busy} onClick={() => { setProfile(undefined); setName(''); setFolderPath(''); setError(''); setDialog({kind:'create'}); }}>
      <Icon name="plus" size={18}/><span>{t('新規プロジェクト', 'New project')}{firstLaunch && <small>{t('空の回路図から設計を始める', 'Start with a blank schematic')}</small>}</span>
    </button>
    <button type="button" className="home-file home-open-picker" aria-label={t('フォルダを開く', 'Open folder')} disabled={busy} onClick={() => void handleOpenFolderAction()}>
      <Icon name="folder" size={18} /><span>{t('フォルダを開く', 'Open folder')}{firstLaunch && <small>{t('Git 管理されたプロジェクトフォルダを開く', 'Open a Git-backed project folder')}</small>}</span>
    </button>
    <label className="home-file"><Icon name="upload" size={18} /><span>{t('ZIPを開く', 'Open project ZIP')}{firstLaunch && <small>{t('保存済みの設計をこのPCに取り込む', 'Import a saved design to this computer')}</small>}</span>
      <input type="file" aria-label={t('プロジェクトZIPを開く', 'Open project ZIP')} accept=".zip" disabled={busy} onChange={e => {
        const file = e.target.files?.[0]; e.target.value = ''; if (file) void run(async () => onOpen(await importProject(file,crypto.randomUUID())));
      }} />
    </label>
  </>;
  if (!themeReady) return null;
  return <main
    className={`project-dashboard desktop-home project-light${dragOverZip ? ' is-zip-drop-active' : ''}`}
    data-home-theme={theme}
    onDragOver={e => {
      if (e.dataTransfer.types.includes('Files')) {
        e.preventDefault();
        e.dataTransfer.dropEffect = 'copy';
        if (!dragOverZip) setDragOverZip(true);
      }
    }}
    onDragLeave={e => {
      if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragOverZip(false);
    }}
    onDrop={e => {
      e.preventDefault();
      setDragOverZip(false);
      const file = [...e.dataTransfer.files].find(f => f.name.toLowerCase().endsWith('.zip'));
      if (file) {
        void run(async () => onOpen(await importProject(file, crypto.randomUUID())));
      } else if (e.dataTransfer.files.length > 0) {
        setError(t('インポートできるのは .zip ファイルのみです。', 'Only .zip project archives can be imported.'));
      }
    }}
  >
    {dragOverZip && <div className="home-drop-overlay" aria-hidden="true">
      <div className="home-drop-card"><Icon name="upload" size={28} /><strong>{t('ZIP ファイルをドロップしてプロジェクトを開く', 'Drop a project ZIP to import')}</strong></div>
    </div>}
    <aside className="ws-sidebar">
      <a className="desktop-brand" href="/" aria-label={labelText('aIREdaHome')}><img src={appMark} alt="" />AIR<span>eda</span></a>
      <nav aria-label={labelText('projectLocation')}>
        {(Object.keys(sections) as Section[]).filter(s => desktop || s === 'local' || s === 'library').map(s =>
          <button key={s} disabled={busy} aria-current={s === section ? 'page' : undefined} className={s === section ? 'active' : ''}
            onClick={() => navigate(s)}><Icon name={icons[s]} />{sections[s]}</button>)}
      </nav>
      <div className="home-sidebar-footer">
        <button type="button" className="home-settings-btn" onClick={() => setAppearanceOpen(true)} aria-haspopup="dialog">
          <Icon name="settings" size={18} />
          <span>{t('設定', 'Settings')}</span>
        </button>
        {desktop && <section className="home-account-panel" aria-label={labelText('account')}>
          <Icon name="account" size={23} />
          <div>
            <strong title={cloud.accountName}>{cloud.connected ? cloud.accountName || t('ログイン中', 'Signed in') : t('ゲスト', 'Guest')}</strong>
            <button disabled={busy} onClick={() => cloud.connected
              ? run(async () => { await cloudCall('logout'); }) : connect()}>
              {cloud.connected ? 'ログアウト' : 'ログイン'}
            </button>
          </div>
        </section>}
      </div>
    </aside>
    <header className="ws-topbar">
      <div className="ws-breadcrumb">{labelText('workspace')} <Icon name="chevron" size={12} /> <strong>{sections[section]}</strong></div>
    </header>
    <section className="ws-main">
      {edit&&<ProjectSettings id={edit.id} mode={edit.mode} onClose={()=>setEdit(undefined)} onSaved={r=>{setEdit(undefined);if(edit.mode==='duplicate'){onOpen(r.id);return}setProjects(prev=>prev?.map(p=>p.id===r.id?{...p,name:r.name,info:r.info,description:r.info.description,updated_at:Date.now()/1000}:p)??null)}}/>}
      <header className="ws-page-heading"><h1>{section === 'local' ? t('ローカルプロジェクト', 'Local projects') : sections[section]}</h1>
        {section === 'local' && !firstLaunch && <div className="home-actions">{projectActions}</div>}
      </header>
      {section === "local" && projects && <AgentMonitor projects={projects} onOpen={onOpen} />}
      {section === 'team' && cloud.connected && teams.length > 0 && <label>{labelText('teamToDisplay')}
        <select value={teamId} disabled={busy} onChange={e => setTeamId(e.target.value)}>
          {teams.map(t => <option key={t.id} value={t.id}>{t.name}</option>)}
        </select></label>}
      {error && <p className="home-error" role="alert">{describeError(error)}</p>}
      {notice && <p className="home-notice" role="status">{notice} {sharedUrl && <a href={sharedUrl} target="_blank" rel="noreferrer">{labelText('openOnWeb')}</a>}</p>}
      {busy && <p role="status">{t('処理中…', 'Working…')}</p>}
      {section === 'library' ? <LibraryManager desktop={desktop} connected={cloud.connected} connect={connect}/> : remote && !cloud.connected ?
        <div className="home-empty"><Icon name={icons[section]} size={36} /><h2>{t(`${sections[section]}を開く`, `Open ${sections[section]}`)}</h2>
          <p>{labelText('signInToAIREda')}</p>
          <button className="home-primary" disabled={busy} onClick={connect}>{labelText('signIn')}</button></div> :
        <>
          {section === 'local' && projects && !error && <section className="home-feature" aria-label={recent ? t('最近更新した設計', 'Recently updated') : t('サンプルプロジェクト', 'Sample project')}>
            <div className="home-feature-copy">
              <span className="home-feature-kind"><Icon name={recent ? 'history' : 'board'} size={15} />{recent ? t('最近更新した設計', 'Recently updated') : t('サンプルプロジェクト', 'Sample project')}</span>
              <h2>{recent ? recent.name || recent.id : 'RC ローパスフィルタ'}</h2>
              <p>{recent ? t(`${recent.component_count} 部品 · ${recent.net_count} ネット`, `${recent.component_count} parts · ${recent.net_count} nets`) : t('2段のRCフィルタで、回路図とPCBの編集を試せます。', 'Try the schematic and PCB editors with a two-stage RC filter.')}</p>
              <button disabled={busy} onClick={() => recent ? onOpen(recent.id) : run(importSample)}>
                {recent ? t('設計を再開', 'Resume design') : t('サンプルを開く', 'Open sample')}<Icon name="chevron" size={15}/></button>
            </div>
            <div className={'home-feature-art' + (recent ? ' live' : '')}>{recent ? <ProjectPreview project={recent} /> :
              <img src={samplePreview} alt={labelText('pCBLayoutOfTheIncluded')} />}</div>
          </section>}
          {firstLaunch ? <div className="home-start-actions">{projectActions}</div> : <div className="home-tools"><h2>{section === 'local' ? t('すべてのプロジェクト', 'All projects') : t('プロジェクト一覧', 'Projects')}</h2>
            <label className="ws-search"><Icon name="search" size={16}/><input type="search" aria-label={labelText('searchProjects')} placeholder={labelText('searchProjects')} value={query} onChange={e => setQuery(e.target.value)} /></label>
            {section==='local'&&(archived||projects?.some(p=>p.info?.archived))&&<button className="pi-edit" onClick={()=>showArchived(!archived)}>{archived?t('通常の一覧へ','Active projects'):t('アーカイブ済み','Archived')}</button>}<ProjectViewToggle layout={layout} onChange={setLayout} /></div>}
          {firstLaunch ? null : projects === null ? <p role="status">{t('読み込み中…', 'Loading…')}</p> : !visible.length ? <p className="home-no-results">{query ? t('一致するプロジェクトはありません。', 'No matching projects.') : t('プロジェクトはまだありません。', 'No saved projects yet.')}</p> :
          <ul className={'home-projects ' + layout}>{visible.map(p => {
            const link = cloud.links[p.id];
            const title = p.name || p.id;
            const source = cloud.sources[p.id];
            const isEditableCloud = section === 'mine' || section === 'team';
            const isLinkedOnPc = isEditableCloud && linkedLocalByRemote.has(p.id);
            const isLocalCloudSynced = !remote && Boolean(link && !link.fork);
            return <li key={p.id}><button className="home-open" aria-label={title} disabled={busy} onClick={() => isEditableCloud ? void openRemoteInApp(p) : remote ? openWeb(p.id) : onOpen(p.id)}>
              <ProjectPreview project={p} loadRemote={remote ? remotePreview : undefined} />
              <span className="home-info"><strong>{title}</strong>{p.info&&<small>{[p.info.product_number,p.info.revision,p.info.stage,...(p.info.tags??[]).map(tag=>'#'+tag)].filter(Boolean).join(' · ')}</small>}<small>{remote && p.owner_name + ' · '}{p.component_count} {labelText('parts')} {p.net_count} {t('ネット', 'nets')}</small>
                {p.folder_path && <small className="home-folder-badge" title={p.folder_path}><Icon name="folder" size={12} /><span>{formatShortFolderPath(p.folder_path)}</span></small>}
                {isLocalCloudSynced && <small className="home-cloud-badge"><Icon name="refresh" size={12} /><span>{link?.teamId ? t('チーム同期中', 'Team synced') : t('マイクラウド同期中', 'Cloud synced')}</span></small>}
                {isLinkedOnPc && <small className="home-cloud-badge"><Icon name="refresh" size={12} /><span>{t('このPCと同期中', 'Synced with this PC')}</span></small>}
                <small>{p.updated_at ? t(`${formatDate.format(p.updated_at*1000)} 更新`, `Updated ${formatDate.format(p.updated_at*1000)}`) : t('作成直後', 'Just created')}</small></span></button>
              {source && <button disabled={busy} onClick={() => openWeb(source.remote)}>{labelText('originalDesign')} {source.author}</button>}
              {remote ? (
                <div className="home-card-actions">
                  {isEditableCloud ? (
                    <>
                      <button className="home-card-primary" disabled={busy} onClick={() => void openRemoteInApp(p)}>
                        {t('PCで開く', 'Open in app')}
                      </button>
                      <button disabled={busy} onClick={() => openWeb(p.id)}>{t('Webで開く', 'Open in Web')}</button>
                    </>
                  ) : (
                    <>
                      <button disabled={busy} onClick={() => run(async () => {
                        const result = await cloudCall<{id:string}>('copy', p.id); onOpen(result.id);
                      })}>{t('このPCにコピー', 'Copy to this PC')}</button>
                      <button disabled={busy} onClick={() => openWeb(p.id)}>{t('Webで開く', 'Open in Web')}</button>
                    </>
                  )}
                  {section !== 'public' && p.can_manage && (
                    <button
                      type="button"
                      className="home-card-delete"
                      disabled={busy}
                      onClick={() => { setError(''); setDialog({ kind: 'delete-remote', project: p }); }}
                    >
                      <Icon name="trash" size={13} />
                      <span>{t('削除', 'Delete')}</span>
                    </button>
                  )}
                </div>
              ) : (
                <div className="home-card-actions">
                  {desktop && cloud.connected && <>
                    {link && !link.fork ? (
                      <>
                        <button disabled={busy} onClick={() => transfer('sync', p.id)}>{t('今すぐ同期', 'Sync now')}</button>
                        <button disabled={busy} onClick={() => openWeb(link.remote)}>{t('Webで開く', 'Open in Web')}</button>
                      </>
                    ) : (
                      <>
                        <button disabled={busy} onClick={() => transfer('push', p.id)}>{t('マイクラウドに保存', 'Save to My Cloud')}</button>
                        <button disabled={busy} onClick={() => run(async () => {
                          const choices = (await cloudCall<ProjectTeam[]>('teams')).filter(t => t.role === 'owner' || t.role === 'editor');
                          setDestination(choices.length === 1 ? choices[0].id : '');
                          setDialog({kind:'team', project:p, choices});
                        })}>{t(t('チームに保存', 'Save to team'), 'Save to Team')}</button>
                      </>
                    )}
                    {link && link.fork && <button disabled={busy} onClick={() => transfer('pull', p.id)}>{t('更新を取り込む', 'Pull updates')}</button>}
                    <button disabled={busy} onClick={() => setDialog({kind:'publish',project:p})}>{t('公開する', 'Publish')}</button>
                  </>}
                  {p.can_edit && <details className="pi-menu" onBlur={e=>{
                    if(e.relatedTarget && !e.currentTarget.contains(e.relatedTarget))e.currentTarget.open=false;
                  }} onKeyDown={e=>{if(e.key==='Escape')e.currentTarget.open=false}}>
                    <summary aria-label={title+' · '+t('操作','Actions')}>•••</summary>
                    <div onClick={e=>{e.currentTarget.closest('details')!.open=false}}>
                      {(['name','settings','duplicate','archive'] as const).map((mode,i)=>
                        <button key={mode} disabled={busy} onClick={()=>setEdit({id:p.id,mode})}>
                          {[t('名前を変更','Rename'),t('プロジェクト設定','Project settings'),t('複製','Duplicate'),
                            p.info?.archived?t('復元','Restore'):t('アーカイブ','Archive')][i]}
                        </button>)}
                  <button
                    type="button"
                    className="home-card-delete"
                    disabled={busy}
                    onClick={() => { setError(''); setAlsoDeleteCloud(false); setDialog({ kind: 'delete-local', project: p }); }}
                  >
                    <Icon name="trash" size={13} />
                    <span>{p.folder_path ? t('一覧から削除', 'Remove') : t('削除', 'Delete')}</span>
                  </button>
                    </div>
                  </details>}
                </div>
              )}
            </li>;
          })}</ul>}
        </>}
    </section>
    {appearanceOpen && <EditorSettingsModal onClose={() => setAppearanceOpen(false)} />}
    {dialog && <WorkspaceDialog
      title={
        dialog.kind === 'create' ? t('新規プロジェクト', 'New project')
        : dialog.kind === 'team' ? t('チームに保存', 'Save to team')
        : dialog.kind === 'publish' ? t('この版を公開する', 'Publish this version')
        : dialog.kind === 'delete-remote' ? t('クラウドのプロジェクトを削除', 'Delete cloud project')
        : dialog.project.folder_path ? t('一覧から削除', 'Remove from list')
        : t('プロジェクトを削除', 'Delete project')
      }
      busy={busy}
      onClose={() => setDialog(null)}
    >
      {dialog.kind === 'create' ? <form onSubmit={e => { e.preventDefault(); if (name.trim()) void run(async () => {
        const trimmedFolder = folderPath.trim();
        if (trimmedFolder) {
          const p = await createProjectInFolder(trimmedFolder, name.trim(), profile, profile ? viaPlan : undefined);
          setDialog(null);
          onOpen(p.id);
        } else {
          const p = await workspaceApi<{id:string}>('/api/v1/projects',jsonRequest('POST',{ id:crypto.randomUUID(),name:name.trim(),visibility:'private',fabrication_profile:profile,via_in_pad_plan:profile ? viaPlan : undefined }));
          setDialog(null);
          onOpen(p.id);
        }
      }); }}>
        <label>{t('プロジェクト名', 'Project name')}<input autoFocus required maxLength={120} value={name} onChange={e => setName(e.target.value)}/></label>
        <label><input type="checkbox" style={{width:'auto'}} checked={!!profile} onChange={e=>{setViaPlan('unspecified');setProfile(e.target.checked?initialProfile:undefined)}}/>{t('製造プロファイルを設定','Set fabrication profile')}</label>
        {profile&&<>
          <ProfileFields value={profile} change={next=>{if(!next.hdi_steps && profile.hdi_steps)setViaPlan('unspecified');setProfile(next)}}/>
          <ViaPlanField value={viaPlan} change={setViaPlan} laser={profile.hdi_steps>0}/>
        </>}
        <div className="home-folder-picker-field">
          <span className="home-folder-picker-label">{t('保存先フォルダ（任意・Git 管理用）', 'Save folder (optional, for Git)')}</span>
          <div className="home-folder-picker-row">
            <span className="home-folder-picker-value" title={folderPath || undefined}>
              {folderPath || t('アプリ内で管理（デフォルト）', 'Managed by app (default)')}
            </span>
            <button type="button" className="ws-secondary" disabled={busy} onClick={() => void handlePickCreateFolder()}>
              {t('フォルダを選択…', 'Choose folder…')}
            </button>
            {folderPath && <button type="button" className="ws-secondary" disabled={busy} onClick={() => setFolderPath('')}>{t('クリア', 'Clear')}</button>}
          </div>
          <small className="home-folder-picker-hint">
            {t('フォルダを指定すると、SolidCraft（.sc）などと同じ Git リポジトリ内で JSON ファイルを自動同期できます。', 'When set, JSON files stay in sync in that folder so you can version them with SolidCraft (.sc) in Git.')}
          </small>
        </div>
        <button disabled={busy || !name.trim()} className="home-primary">{t('新規作成', 'Create project')}</button>
      </form> :
        dialog.kind === 'delete-local' ? (() => {
          const target = dialog.project;
          const targetTitle = target.name || target.id;
          const targetLink = cloud.links[target.id];
          const hasOwnedCloudCopy = Boolean(desktop && cloud.connected && targetLink && !targetLink.fork);
          return <div className="home-delete-dialog">
            <div className="home-delete-target">
              <strong>{targetTitle}</strong>
              <small>{target.component_count} {t('部品', 'parts')} · {target.net_count} {t('ネット', 'nets')}</small>
            </div>
            {target.folder_path ? (
              <p className="home-delete-copy">
                {t(
                  `AIR-eda のプロジェクト一覧と作業履歴から削除します。リンク先フォルダ（${target.folder_path}）内のファイルは削除されません。必要になれば「フォルダを開く」からいつでも再登録できます。`,
                  `Removes this project and its local history from AIR-eda. Files inside ${target.folder_path} are kept untouched and can be reopened anytime.`,
                )}
              </p>
            ) : (
              <>
                <p className="home-delete-copy">
                  {t(
                    'この PC に保存されている設計・保存版・作業履歴を完全に削除します。この操作は取り消せません。',
                    'Permanently deletes the design, saved versions, and history from this computer. This cannot be undone.',
                  )}
                </p>
                <button
                  type="button"
                  className="ws-secondary home-delete-backup"
                  disabled={busy}
                  onClick={() => void run(async () => {
                    const res = await downloadProject(target.id, undefined, true);
                    if (res.saved) {
                      setNotice(t('削除前のバックアップ ZIP を書き出しました。', 'Exported backup ZIP before deletion.'));
                    }
                  })}
                >
                  <Icon name="upload" size={14} />
                  <span>{t('事前に ZIP に書き出してバックアップ', 'Export backup ZIP first')}</span>
                </button>
              </>
            )}
            {hasOwnedCloudCopy && (
              <label className="home-delete-cloud-option">
                <input
                  type="checkbox"
                  checked={alsoDeleteCloud}
                  disabled={busy}
                  onChange={(event) => setAlsoDeleteCloud(event.target.checked)}
                />
                <span>{t('クラウド上のプロジェクトも同時に削除する', 'Also permanently delete the linked cloud project')}</span>
              </label>
            )}
            {hasOwnedCloudCopy && !alsoDeleteCloud && (
              <p className="home-delete-note">
                {t('チェックを入れない場合、クラウド上のデータは残ります。', 'If unchecked, your cloud copy remains intact.')}
              </p>
            )}
            <div className="home-delete-actions">
              <button type="button" className="ws-secondary" disabled={busy} onClick={() => setDialog(null)}>
                {t('キャンセル', 'Cancel')}
              </button>
              <button
                type="button"
                className="home-danger-btn"
                disabled={busy}
                onClick={() => void deleteLocalProject(target, alsoDeleteCloud)}
              >
                <Icon name="trash" size={14} />
                <span>
                  {alsoDeleteCloud && hasOwnedCloudCopy
                    ? t('ローカルとクラウドから削除', 'Delete local & cloud')
                    : target.folder_path
                      ? t('一覧から削除', 'Remove from list')
                      : t('削除する', 'Delete')}
                </span>
              </button>
            </div>
          </div>;
        })() :
        dialog.kind === 'delete-remote' ? (() => {
          const target = dialog.project;
          const targetTitle = target.name || target.id;
          return <div className="home-delete-dialog">
            <div className="home-delete-target">
              <strong>{targetTitle}</strong>
              <small>{target.component_count} {t('部品', 'parts')} · {target.net_count} {t('ネット', 'nets')}</small>
            </div>
            <p className="home-delete-copy">
              {t(
                'クラウド上に保存されている設計・保存版・作業履歴を完全に削除します。この操作は取り消せません（この PC にコピー済みのローカルデータはそのまま残ります）。',
                'Permanently deletes this project from cloud storage. This cannot be undone (any local copy on this computer stays intact).',
              )}
            </p>
            <div className="home-delete-actions">
              <button type="button" className="ws-secondary" disabled={busy} onClick={() => setDialog(null)}>
                {t('キャンセル', 'Cancel')}
              </button>
              <button
                type="button"
                className="home-danger-btn"
                disabled={busy}
                onClick={() => void deleteRemoteProject(target)}
              >
                <Icon name="trash" size={14} />
                <span>{t('クラウドから削除する', 'Delete from cloud')}</span>
              </button>
            </div>
          </div>;
        })() :
        dialog.kind === 'team' ? <form onSubmit={e => { e.preventDefault(); if (destination) void transfer('push-team', dialog.project.id, destination); }}>
          <p>{t(`「${dialog.project.name}」をチーム限定で共有します。`, `Share “${dialog.project.name}” with the team only.`)}</p>
          {dialog.choices.length ? <label>{labelText('destinationTeam')}<select value={destination} onChange={e => setDestination(e.target.value)} required>
            <option value="">{labelText('selectATeam')}</option>
            {dialog.choices.map(t => <option key={t.id} value={t.id}>{t.name}</option>)}
          </select></label> : <p>{labelText('youMustBeATeam')}</p>}
          <button className="home-primary" disabled={busy || !destination}>{labelText('saveToTeam')}</button>
        </form> : <><p>{t(`「${dialog.project.name}」の現在の回路図・基板・使用部品を公開ギャラリーに掲載します。他の利用者がコピーできます。`, `Publish the current schematic, PCB and parts for “${dialog.project.name}” in the public gallery. Other users can copy them.`)}</p>
        <button disabled={busy} className="home-primary" onClick={() => transfer('publish',dialog.project.id)}>{labelText('createPublicCopy')}</button></>}
      {error && <p className="home-error" role="alert">{describeError(error)}</p>}
    </WorkspaceDialog>}
    {folderBrowserMode && <FolderBrowserDialog
      title={folderBrowserMode === 'open' ? t('プロジェクトフォルダを開く', 'Open project folder') : t('保存先フォルダを選択', 'Choose project folder')}
      mode={folderBrowserMode === 'open' ? 'open' : 'select'}
      initialPath={folderBrowserMode === 'create' && folderPath ? folderPath : undefined}
      onSelect={(picked) => {
        if (folderBrowserMode === 'open') {
          void run(async () => {
            const opened = await openProjectFolder(picked);
            onOpen(opened.id);
          });
        } else {
          setFolderPath(picked);
        }
      }}
      onClose={() => setFolderBrowserMode(null)}
    />}
  </main>;
}
