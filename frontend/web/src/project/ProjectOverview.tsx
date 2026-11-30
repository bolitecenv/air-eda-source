import type { ReactNode } from 'react';
import type { ProjectDto } from './projectModel';
import type { NavPage } from './ProjectNavigation';
import type { ProjectSummary } from './workspaceApi';
import { WorkspaceIcon, type IconName } from './WorkspaceIcon';

export function ProjectOverview({ project, projectId, summary, summaryError, liveSync, status, onLiveSync, onSelectPage, children }: {
  project: ProjectDto | null; projectId: string; summary: ProjectSummary | null; summaryError: string;
  liveSync: boolean; status: string; onLiveSync: (value: boolean) => void; onSelectPage: (page: NavPage) => void; children?: ReactNode;
}) {
  const components = project?.schematic.components.length ?? 0;
  const nets = project?.schematic.nets.length ?? 0;
  const parts = project?.board.parts?.length ?? project?.board.footprints.length ?? 0;
  const documents: Array<{ page: NavPage; icon: IconName; title: string; description: string; detail: string }> = [
    { page: 'schematic', icon: 'schematic', title: '回路図', description: summary?.can_edit ? '部品の配置と接続を編集' : '部品の配置と接続を閲覧', detail: `${components} 部品 / ${nets} ネット` },
    { page: 'pcb', icon: 'board', title: 'PCB レイアウト', description: '基板の配置・配線・3D表示', detail: `${parts} フットプリント / ${project?.board.traces?.length ?? 0} 配線` },
    { page: 'bom', icon: 'list', title: '部品表', description: '部品の調達と製造データの出力', detail: `${components} 部品` },
  ];
  return <div className="project-overview project-light">
    <div className="project-overview-heading"><div><h2>プロジェクトの概要</h2><p>{summary?.description || '設計データを開いて、作業を続けましょう。'}</p></div></div>
    <div className="project-overview-columns">
      <div className="project-design-section">
        <section className="project-design-documents" aria-labelledby="project-design-title">
          <div className="project-section-heading"><h3 id="project-design-title">設計データ</h3><span>現在の作業</span></div>
          <div className="project-document-list">{documents.map(({ page, icon, title, description, detail }) => <button className="project-document-row" key={page} type="button" disabled={!project} onClick={() => onSelectPage(page)}>
            <span className={`project-document-icon project-document-icon-${page}`}><WorkspaceIcon name={icon} size={25} /></span>
            <span className="project-document-copy"><strong>{title}</strong><span>{description}</span></span>
            <span className="project-document-count">{project ? detail : '読み込み待ち'}</span><WorkspaceIcon name="chevron" size={16} />
          </button>)}</div>
          {summary?.can_edit && project && components === 0 && parts === 0 ? <p className="project-start-hint">まだ設計データはありません。回路図を開き、「Add parts」から最初の部品を追加できます。</p> : null}
        </section>
        <section className="project-save-link"><WorkspaceIcon name="history" size={22} /><div><h3>設計の節目を残す</h3><p>保存版の作成、差分の比較、ZIPのダウンロード。</p></div><button type="button" onClick={() => onSelectPage('versions')}>保存版を開く<WorkspaceIcon name="chevron" size={14} /></button></section>
        <section className="project-sync-section" aria-labelledby="project-sync-title"><div><h3 id="project-sync-title">更新の同期</h3><label><input type="checkbox" checked={liveSync} onChange={(event) => onLiveSync(event.target.checked)} />他の操作による設計の更新を自動で取り込む</label></div><p role="status">{status}</p>{!liveSync ? <p className="project-sync-paused">自動取り込みを停止しています。最新の設計を表示するには、サイドバーの再読み込みボタンを押してください。</p> : null}</section>
        {children}
      </div>
      <aside className="project-information" aria-labelledby="project-information-title">
        <h3 id="project-information-title">プロジェクト情報</h3>
        <dl><div><dt>プロジェクトID</dt><dd>{projectId}</dd></div>
          <div><dt>公開範囲</dt><dd>{summary?.visibility ? <><WorkspaceIcon name={summary.visibility === 'public' ? 'globe' : 'lock'} size={15} />{summary.visibility === 'public' ? '公開プロジェクト' : '非公開プロジェクト'}</> : '取得できていません'}</dd></div>
          <div><dt>所有者</dt><dd>{summary?.owner_name || '—'}</dd></div>
          <div><dt>ワークスペース</dt><dd>{summary ? summary.team_name || '個人' : '—'}</dd></div>
          {summary?.team_id ? <div><dt>チームへの参加</dt><dd>招待されたメンバーのみ</dd></div> : null}
          {summary?.updated_at ? <div><dt>更新日時</dt><dd><time dateTime={new Date(summary.updated_at * 1000).toISOString()}>{new Date(summary.updated_at * 1000).toLocaleString('ja-JP')}</time></dd></div> : null}
        </dl>
        {summary?.visibility === 'public' ? <div className="project-community-counts"><span><WorkspaceIcon name="star" size={16} />{summary.star_count} スター</span><span><WorkspaceIcon name="clone" size={16} />{summary.clone_count} クローン</span></div> : null}
        {summary?.source ? <div className="project-source-note"><WorkspaceIcon name="clone" size={16} /><div>派生元{summary.source.available && summary.source.id ? <p>{summary.source.name || summary.source.id}</p> : <p>現在は閲覧できません</p>}</div></div> : null}
        {summaryError ? <p className="project-summary-error" role="alert">情報の取得に失敗しました。サイドバーの再読み込みボタンで再試行できます。</p> : null}
      </aside>
    </div>
  </div>;
}
