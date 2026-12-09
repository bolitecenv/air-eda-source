import { useText } from '../common/language';
import type { ReactNode } from 'react';
import { WorkspaceIcon } from './WorkspaceIcon';
import type { ProjectSummary } from './workspaceApi';

export function ProjectSidebar({ name, summary, onExit, onOpenSettings, compact, onToggleCompact, children, accountAction, cloudSyncSlot }: {
  compact: boolean; onToggleCompact: () => void; children: ReactNode; accountAction?: ReactNode;
  cloudSyncSlot?: ReactNode;
  name: string; summary: ProjectSummary | null;
  onExit: () => void; onOpenSettings: () => void;
}) {
  const uiText = useText();
  return <aside className="project-sidebar project-light" aria-label={uiText('プロジェクト', 'Projects')}>
    <header className="project-document-header">
    <div className="project-sidebar-brand">
    <button className="project-back" type="button" onClick={onExit} aria-label={uiText('プロジェクト一覧に戻る', 'Back to projects')} title={uiText('プロジェクト一覧に戻る', 'Back to projects')}><WorkspaceIcon name="back" /><span>AIR-eda</span></button>
    <button className="project-sidebar-collapse" type="button" onClick={onToggleCompact} aria-label={compact ? uiText('サイドバーを展開', 'Expand sidebar') : uiText('サイドバーを折りたたむ', 'Collapse sidebar')} title={compact ? uiText('サイドバーを展開', 'Expand sidebar') : uiText('サイドバーを折りたたむ', 'Collapse sidebar')} aria-expanded={!compact}><WorkspaceIcon name="chevron" size={16} /></button>
    </div>
    <div className="project-document-title"><h1 title={name}>{name}</h1></div>
    {summary?.visibility ? <span className="project-access-badge"><WorkspaceIcon name={summary.visibility === 'public' ? 'globe' : 'lock'} size={14} />{summary.visibility === 'public' ? uiText('公開', 'Public') : uiText('非公開', 'Private')}</span> : null}
    {cloudSyncSlot}
    </header>
    {children}
    <div className="project-header-actions">
      <button type="button" onClick={onOpenSettings} aria-haspopup="dialog" aria-label={uiText('設定', 'Settings')} title={uiText('設定', 'Settings')}><WorkspaceIcon name="settings" /><span>{uiText('設定', 'Settings')}</span></button>
      {accountAction}
    </div>
  </aside>;
}
