import { useText } from '../common/language';
import type { ReactNode } from 'react';
import type { ProjectDto } from './projectModel';
import type { NavPage } from './ProjectNavigation';
import type { ProjectSummary } from './workspaceApi';
import { WorkspaceIcon, type IconName } from './WorkspaceIcon';
import { ProjectFolderPanel } from './ProjectFolderPanel';

export function ProjectOverview({ onInfo,project, projectId, summary, summaryError, liveSync, status, busy, onLiveSync, onReload, onSelectPage, children }: {
  onInfo:()=>void; project: ProjectDto | null; projectId: string; summary: ProjectSummary | null; summaryError: string;
  liveSync: boolean; status: string; busy: boolean; onLiveSync: (value: boolean) => void; onReload: () => void; onSelectPage: (page: NavPage) => void; children?: ReactNode;
}) {
  const uiText = useText();
  const components = project?.schematic.components.length ?? 0;
  const nets = project?.schematic.nets.length ?? 0;
  const parts = project?.board.parts?.length ?? project?.board.footprints.length ?? 0;
  const documents: Array<{ page: NavPage; icon: IconName; title: string; description: string; detail: string }> = [
    { page: 'schematic', icon: 'schematic', title: uiText('回路図', 'Schematic'), description: summary?.can_edit ? uiText('部品の配置と接続を編集', 'Edit components and connections') : uiText('部品の配置と接続を閲覧', 'View components and connections'), detail: uiText(`${components} 部品 / ${nets} ネット`, `${components} parts / ${nets} nets`) },
    { page: 'pcb', icon: 'board', title: uiText('PCB レイアウト', 'PCB layout'), description: uiText('基板の配置・配線・3D表示', 'Board placement, routing and 3D view'), detail: uiText(`${parts} フットプリント / ${project?.board.traces?.length ?? 0} 配線`, `${parts} footprints / ${project?.board.traces?.length ?? 0} traces`) },
    { page: 'bom', icon: 'list', title: uiText('部品表', 'Bill of materials'), description: uiText('部品の調達と製造データの出力', 'Source parts and export manufacturing files'), detail: uiText(`${components} 部品`, `${components} parts`) },
  ];
  return <div className="project-overview project-light">
    <div className="project-overview-heading"><div><h2>{uiText('プロジェクトの概要', 'Project overview')}</h2><p>{summary?.description || uiText('設計データを開いて、作業を続けましょう。', 'Open a design file to continue working.')}</p><div className="pi-meta">{[project?.info?.product_number,project?.info?.revision,project?.info?.stage,project?.info?.organization,project?.info?.author,...(project?.info?.tags??[])].filter(Boolean).map((v,i)=><span key={i}>{v}</span>)}</div></div>{summary?.can_edit&&<button className="pi-edit" onClick={onInfo}>{uiText('編集','Edit')}</button>}</div>
    <div className="project-overview-columns">
      <div className="project-design-section">
        <section className="project-design-documents" aria-labelledby="project-design-title">
          <div className="project-section-heading"><h3 id="project-design-title">{uiText('設計データ', 'Design files')}</h3><span>{uiText('現在の作業', 'Current work')}</span></div>
          <div className="project-document-list">{documents.map(({ page, icon, title, description, detail }) => <button className="project-document-row" key={page} type="button" disabled={!project} onClick={() => onSelectPage(page)}>
            <span className={`project-document-icon project-document-icon-${page}`}><WorkspaceIcon name={icon} size={25} /></span>
            <span className="project-document-copy"><strong>{title}</strong><span>{description}</span></span>
            <span className="project-document-count">{project ? detail : '読み込み待ち'}</span><WorkspaceIcon name="chevron" size={16} />
          </button>)}</div>
          {summary?.can_edit && project && components === 0 && parts === 0 ? <p className="project-start-hint">{uiText('まだ設計データはありません。回路図を開き、「Add parts」から最初の部品を追加できます。', 'Open the schematic and choose Add to place the first part.')}</p> : null}
        </section>
        <section className="project-save-link"><WorkspaceIcon name="history" size={22} /><div><h3>{uiText('設計の節目を残す', 'Save a design milestone')}</h3><p>{(typeof window !== 'undefined' && Boolean((window as Window & { airDesktop?: unknown }).airDesktop)) || import.meta.env.MODE === 'oss' ? uiText('保存版の作成、差分の比較、ZIP ファイルへの書き出し。', 'Create versions, compare changes and export a ZIP archive.') : uiText('保存版の作成、差分の比較、ZIP のダウンロード。', 'Create versions, compare changes and download a ZIP.')}</p></div><button type="button" onClick={() => onSelectPage('versions')}>{uiText('保存版を開く', 'Open versions')}<WorkspaceIcon name="chevron" size={14} /></button></section>
        <ProjectFolderPanel projectId={projectId} readOnly={summary?.can_edit !== true} onSynced={onReload} />
        <section className="project-sync-section" aria-labelledby="project-sync-title">
          <div>
            <h3 id="project-sync-title">{uiText('更新の同期', 'Sync changes')}</h3>
            <label><input type="checkbox" checked={liveSync} onChange={(event) => onLiveSync(event.target.checked)} />{uiText('他の操作による設計の更新を自動で取り込む', 'Automatically load changes from other sessions')}</label>
          </div>
          <p role="status">{status}</p>
          {!liveSync ? (
            <div className="project-sync-paused-row">
              <p className="project-sync-paused">{uiText('自動取り込みを停止しています。最新の設計を表示するには再読み込みしてください。', 'Automatic sync is paused. Reload to see the latest design.')}</p>
              <button type="button" className="project-inline-reload" disabled={busy} onClick={onReload}>
                <WorkspaceIcon name="refresh" size={14} />
                <span>{uiText('今すぐ再読み込み', 'Reload now')}</span>
              </button>
            </div>
          ) : null}
        </section>
        {children}
      </div>
      <aside className="project-information" aria-labelledby="project-information-title">
        <h3 id="project-information-title">{uiText('プロジェクト情報', 'Project information')}</h3>
        <dl><div><dt>{uiText('プロジェクトID', 'Project ID')}</dt><dd>{projectId}</dd></div>
          <div><dt>{uiText('公開範囲', 'Visibility')}</dt><dd>{summary?.visibility ? <><WorkspaceIcon name={summary.visibility === 'public' ? 'globe' : 'lock'} size={15} />{summary.visibility === 'public' ? uiText('公開プロジェクト', 'Public projects') : uiText('非公開プロジェクト', 'Private project')}</> : uiText('取得できていません', 'Unavailable')}</dd></div>
          <div><dt>{uiText('所有者', 'Owner')}</dt><dd>{summary?.owner_id === 'local' && summary.owner_name === 'ローカルユーザー' ? uiText('ローカルユーザー','Local user') : summary?.owner_name || '—'}</dd></div>
          <div><dt>{uiText('ワークスペース', 'Workspace')}</dt><dd>{summary ? summary.team_name || uiText('個人', 'Personal') : '—'}</dd></div>
          {summary?.team_id ? <div><dt>{uiText('チームへの参加', 'Team membership')}</dt><dd>{uiText('招待されたメンバーのみ', 'Invited members only')}</dd></div> : null}
          {summary?.updated_at ? <div><dt>{uiText('更新日時', 'Last updated')}</dt><dd><time dateTime={new Date(summary.updated_at * 1000).toISOString()}>{new Date(summary.updated_at * 1000).toLocaleString(uiText('ja-JP', 'en'))}</time></dd></div> : null}
        </dl>
        {summary?.visibility === 'public' ? <div className="project-community-counts"><span><WorkspaceIcon name="star" size={16} />{summary.star_count} {uiText('スター', 'Stars')}</span><span><WorkspaceIcon name="clone" size={16} />{summary.clone_count} {uiText('クローン', 'Clones')}</span></div> : null}
        {summary?.source ? <div className="project-source-note"><WorkspaceIcon name="clone" size={16} /><div>{uiText('派生元', 'Based on')}{summary.source.available && summary.source.id ? <p>{summary.source.name || summary.source.id}</p> : <p>{uiText('現在は閲覧できません', 'Currently unavailable')}</p>}</div></div> : null}
        {summaryError ? (
          <div className="project-summary-error" role="alert">
            <p>{uiText('情報の取得に失敗しました。', 'Could not load project information.')}</p>
            <button type="button" className="project-inline-reload" disabled={busy} onClick={onReload}>
              <WorkspaceIcon name="refresh" size={14} />
              <span>{uiText('再試行', 'Retry')}</span>
            </button>
          </div>
        ) : null}
      </aside>
    </div>
  </div>;
}
