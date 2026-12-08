import { useText } from '../common/language';
import { LanguageSettings } from './LanguageSettings';
import type { ReactNode, RefObject } from 'react';
import type { SharedSelection } from '../common/sharedSelection';
import { WorkspaceIcon } from './WorkspaceIcon';
import type { ProjectSummary } from './workspaceApi';

export function ProjectSidebar({ name, projectId, summary, sharedSelection, busy, onExit, onReload, onKeyBindings, activityExpanded, activityButtonRef, onToggleActivity, compact, onToggleCompact, children, accountAction }: {
  compact: boolean; onToggleCompact: () => void; children: ReactNode; accountAction?: ReactNode;
  name: string; projectId: string; summary: ProjectSummary | null; sharedSelection: SharedSelection | null;
  activityExpanded: boolean; activityButtonRef: RefObject<HTMLButtonElement>; onToggleActivity: () => void;
  busy: boolean; onExit: () => void; onReload: () => void; onKeyBindings: () => void;
}) {
  const uiText = useText();
  const kinds: Record<string, string> = { part: uiText('部品', 'Parts'), component: uiText('部品', 'Parts'), trace: uiText('配線', 'Route'), via: uiText('ビア', 'Via'), drawing: uiText('図形', 'Graphics'), module_instance: uiText('モジュール', 'Module') };
  const counts = new Map<string, number>();
  sharedSelection?.items.forEach((item) => {
    const label = kinds[item.kind] ?? item.kind;
    counts.set(label, (counts.get(label) ?? 0) + 1);
  });
  return <aside className="project-sidebar project-light" aria-label={uiText('プロジェクト', 'Projects')}>
    <header className="project-document-header">
    <div className="project-sidebar-brand">
    <button className="project-back" type="button" onClick={onExit} aria-label={uiText('プロジェクト一覧に戻る', 'Back to projects')} title={uiText('プロジェクト一覧に戻る', 'Back to projects')}><WorkspaceIcon name="back" /><span>AIR-eda</span></button>
    <button className="project-sidebar-collapse" type="button" onClick={onToggleCompact} aria-label={compact ? uiText('サイドバーを展開', 'Expand sidebar') : uiText('サイドバーを折りたたむ', 'Collapse sidebar')} title={compact ? uiText('サイドバーを展開', 'Expand sidebar') : uiText('サイドバーを折りたたむ', 'Collapse sidebar')} aria-expanded={!compact}><WorkspaceIcon name="chevron" size={16} /></button>
    </div>
    <div className="project-document-title"><h1 title={name}>{name}</h1>{name !== projectId ? <span className="project-document-id" title={projectId}>{projectId}</span> : null}</div>
    {summary?.visibility ? <span className="project-access-badge"><WorkspaceIcon name={summary.visibility === 'public' ? 'globe' : 'lock'} size={14} />{summary.visibility === 'public' ? uiText('公開', 'Public') : uiText('非公開', 'Private')}</span> : null}
    </header>
    {children}
    <div className="project-header-actions">
      <LanguageSettings />
      {sharedSelection ? <span className="project-selection-summary" data-testid="shared-selection" title={uiText('AIと共有している選択', 'Selection shared with AI')}>{counts.size ? [...counts].map(([label, count]) => `${label} ${count}`).join(' · ') : uiText('選択なし', 'Nothing selected')}</span> : null}
      <button ref={activityButtonRef} type="button" className="project-history-toggle" aria-label={uiText('作業履歴', 'Activity history')} title={activityExpanded ? uiText('作業履歴を閉じる', 'Close activity history') : uiText('作業履歴を開く', 'Open activity history')} aria-expanded={activityExpanded} aria-controls="project-activity-panel" onClick={onToggleActivity}><WorkspaceIcon name="history" /><span>{uiText('作業履歴', 'Activity history')}</span></button>
      <button type="button" onClick={onReload} disabled={busy} aria-label={uiText('プロジェクトを再読み込み', 'Reload project')} title={uiText('プロジェクトを再読み込み', 'Reload project')}><WorkspaceIcon name="refresh" /><span>{uiText('再読み込み', 'Reload')}</span></button>
      <button type="button" onClick={onKeyBindings} aria-label={uiText('キーボードショートカット', 'Keyboard shortcuts')} title={uiText('キーボードショートカット', 'Keyboard shortcuts')}><WorkspaceIcon name="keyboard" /><span>{uiText('ショートカット', 'Shortcuts')}</span></button>
      {accountAction}
    </div>
  </aside>;
}
