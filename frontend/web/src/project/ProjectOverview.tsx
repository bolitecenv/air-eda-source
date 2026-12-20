import { useText } from '../common/language';
import type { ReactNode } from 'react';
import type { ProjectDto } from './projectModel';
import type { NavPage } from './ProjectNavigation';
import type { ProjectSummary } from './workspaceApi';
import { WorkspaceIcon, type IconName } from './WorkspaceIcon';
import { ProjectFolderPanel } from './ProjectFolderPanel';

export function ProjectOverview({ onInfo, project, projectId, summary, summaryError, liveSync, status, busy, onLiveSync, onReload, onSelectPage, guest = false, headerAction, children }: {
  onInfo:()=>void; project: ProjectDto | null; projectId: string; summary: ProjectSummary | null; summaryError: string;
  liveSync: boolean; status: string; busy: boolean; onLiveSync: (value: boolean) => void; onReload: () => void; onSelectPage: (page: NavPage) => void;
  guest?: boolean; headerAction?: ReactNode; children?: ReactNode;
}) {
  const uiText = useText();
  const current = summary?.id === projectId ? summary : null;
  const components = project?.schematic.components.length ?? 0;
  const nets = project?.schematic.nets.length ?? 0;
  const parts = project?.board.parts?.length ?? project?.board.footprints.length ?? 0;
  const documents: Array<{ page: NavPage; icon: IconName; title: string; description: string; detail: string }> = [
    { page: 'schematic', icon: 'schematic', title: uiText('ui.schematic'), description: summary?.can_edit ? uiText('ui.edit_components_and_connections') : uiText('ui.view_components_and_connections'), detail: uiText('ui.0_parts_1_nets_2', components, nets) },
    { page: 'pcb', icon: 'board', title: uiText('ui.pcb_layout'), description: uiText('ui.board_placement_routing_and_3d_view'), detail: uiText('ui.0_footprints_1_traces', parts, project?.board.traces?.length ?? 0) },
    { page: 'bom', icon: 'list', title: uiText('ui.bill_of_materials'), description: uiText('ui.source_parts_and_export_manufacturing_files'), detail: uiText('ui.0_parts', components) },
  ];
  return <div className="project-overview project-light">
    <div className="project-overview-heading">
      <div>
        <h2>{uiText('ui.project_overview')}</h2>
        {current && (
          <dl className="project-overview-location">
            <dt>{uiText('ui.project_name')}</dt>
            <dd>{current.name}</dd>
            {current.folder_path !== undefined && <>
              <dt>{current.folder_path ? uiText('ui.project_folder') : uiText('ui.project_database')}</dt>
              <dd>{current.folder_path || current.database_path || uiText('ui.project_internal_storage')}</dd>
            </>}
          </dl>
        )}
        <p>{summary?.description || uiText('ui.open_a_design_file_to_continue_working')}</p>
        <div className="pi-meta">{[project?.info?.product_number,project?.info?.revision,project?.info?.stage,project?.info?.organization,project?.info?.author,...(project?.info?.tags??[])].filter(Boolean).map((v,i)=><span key={i}>{v}</span>)}</div>
      </div>
      {summary?.can_edit ? <button className="pi-edit" onClick={onInfo}>{uiText('ui.edit')}</button> : headerAction}
    </div>
    <div className="project-overview-columns">
      <div className="project-design-section">
        <section className="project-design-documents" aria-labelledby="project-design-title">
          <div className="project-section-heading"><h3 id="project-design-title">{uiText('ui.design_files')}</h3><span>{uiText('ui.current_work')}</span></div>
          <div className="project-document-list">{documents.map(({ page, icon, title, description, detail }) => <button className="project-document-row" key={page} type="button" disabled={!project} onClick={() => onSelectPage(page)}>
            <span className={`project-document-icon project-document-icon-${page}`}><WorkspaceIcon name={icon} size={25} /></span>
            <span className="project-document-copy"><strong>{title}</strong><span>{description}</span></span>
            <span className="project-document-count">{project ? detail : uiText('ui.awaitingData')}</span><WorkspaceIcon name="chevron" size={16} />
          </button>)}</div>
          {summary?.can_edit && project && components === 0 && parts === 0 ? <p className="project-start-hint">{uiText('ui.open_the_schematic_and_choose_add_to')}</p> : null}
        </section>
        <section className="project-save-link"><WorkspaceIcon name="history" size={22} /><div><h3>{uiText('ui.save_a_design_milestone')}</h3><p>{(typeof window !== 'undefined' && Boolean((window as Window & { airDesktop?: unknown }).airDesktop)) || import.meta.env.MODE === 'oss' ? uiText('ui.create_versions_compare_changes_and_export_a') : uiText('ui.create_versions_compare_changes_and_download_a')}</p></div><button type="button" onClick={() => onSelectPage('versions')}>{uiText('ui.open_versions')}<WorkspaceIcon name="chevron" size={14} /></button></section>
        <ProjectFolderPanel projectId={projectId} readOnly={summary?.can_edit !== true} onSynced={onReload} />
        {!guest ? (
          <section className="project-sync-section" aria-labelledby="project-sync-title">
            <div>
              <h3 id="project-sync-title">{uiText('ui.sync_changes')}</h3>
              <label><input type="checkbox" checked={liveSync} onChange={(event) => onLiveSync(event.target.checked)} />{uiText('ui.automatically_load_changes_from_other_sessions')}</label>
            </div>
            <p role="status">{status}</p>
            {!liveSync ? (
              <div className="project-sync-paused-row">
                <p className="project-sync-paused">{uiText('ui.automatic_sync_is_paused_reload_to_see')}</p>
                <button type="button" className="project-inline-reload" disabled={busy} onClick={onReload}>
                  <WorkspaceIcon name="refresh" size={14} />
                  <span>{uiText('ui.reload_now')}</span>
                </button>
              </div>
            ) : null}
          </section>
        ) : null}
        {children}
      </div>
      <aside className="project-information" aria-labelledby="project-information-title">
        <h3 id="project-information-title">{uiText('ui.project_information')}</h3>
        <dl><div><dt>{uiText('ui.project_id')}</dt><dd>{projectId}</dd></div>
          <div><dt>{uiText('ui.visibility')}</dt><dd>{summary?.visibility ? <><WorkspaceIcon name={summary.visibility === 'public' ? 'globe' : 'lock'} size={15} />{summary.visibility === 'public' ? uiText('ui.public_projects') : uiText('ui.private_project')}</> : uiText('ui.unavailable_2')}</dd></div>
          <div><dt>{uiText('ui.owner')}</dt><dd>{summary?.owner_id === 'local' && summary.owner_name === 'ローカルユーザー' ? uiText('ui.local_user') : summary?.owner_name || '—'}</dd></div>
          <div><dt>{uiText('ui.workspace')}</dt><dd>{summary ? summary.team_name || uiText('ui.personal') : '—'}</dd></div>
          {summary?.team_id ? <div><dt>{uiText('ui.team_membership')}</dt><dd>{uiText('ui.invited_members_only')}</dd></div> : null}
          {summary?.updated_at ? <div><dt>{uiText('ui.last_updated')}</dt><dd><time dateTime={new Date(summary.updated_at * 1000).toISOString()}>{new Date(summary.updated_at * 1000).toLocaleString(uiText('ui.en_2'))}</time></dd></div> : null}
        </dl>
        {summary?.visibility === 'public' ? <div className="project-community-counts"><span><WorkspaceIcon name="star" size={16} />{summary.star_count} {uiText('ui.stars')}</span><span><WorkspaceIcon name="clone" size={16} />{summary.clone_count} {uiText('ui.clones')}</span></div> : null}
        {summary?.source ? <div className="project-source-note"><WorkspaceIcon name="clone" size={16} /><div>{uiText('ui.based_on')}{summary.source.available && summary.source.id ? <p>{summary.source.name || summary.source.id}</p> : <p>{uiText('ui.currently_unavailable')}</p>}</div></div> : null}
        {summaryError ? (
          <div className="project-summary-error" role="alert">
            <p>{uiText('ui.could_not_load_project_information')}</p>
            <button type="button" className="project-inline-reload" disabled={busy} onClick={onReload}>
              <WorkspaceIcon name="refresh" size={14} />
              <span>{uiText('ui.retry')}</span>
            </button>
          </div>
        ) : null}
      </aside>
    </div>
  </div>;
}
