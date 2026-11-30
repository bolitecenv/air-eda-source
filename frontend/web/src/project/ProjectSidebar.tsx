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
  const kinds: Record<string, string> = { part: '部品', component: '部品', trace: '配線', via: 'ビア', drawing: '図形', module_instance: 'モジュール' };
  const counts = new Map<string, number>();
  sharedSelection?.items.forEach((item) => {
    const label = kinds[item.kind] ?? item.kind;
    counts.set(label, (counts.get(label) ?? 0) + 1);
  });
  return <aside className="project-sidebar project-light" aria-label="プロジェクト">
    <header className="project-document-header">
    <div className="project-sidebar-brand">
    <button className="project-back" type="button" onClick={onExit} aria-label="プロジェクト一覧に戻る" title="プロジェクト一覧に戻る"><WorkspaceIcon name="back" /><span>AIR-eda</span></button>
    <button className="project-sidebar-collapse" type="button" onClick={onToggleCompact} aria-label={compact ? 'サイドバーを展開' : 'サイドバーを折りたたむ'} title={compact ? 'サイドバーを展開' : 'サイドバーを折りたたむ'} aria-expanded={!compact}><WorkspaceIcon name="chevron" size={16} /></button>
    </div>
    <div className="project-document-title"><h1 title={name}>{name}</h1>{name !== projectId ? <span className="project-document-id" title={projectId}>{projectId}</span> : null}</div>
    {summary?.visibility ? <span className="project-access-badge"><WorkspaceIcon name={summary.visibility === 'public' ? 'globe' : 'lock'} size={14} />{summary.visibility === 'public' ? 'Public' : 'Private'}</span> : null}
    </header>
    {children}
    <div className="project-header-actions">
      {sharedSelection ? <span className="project-selection-summary" data-testid="shared-selection" title="AIと共有している選択">{counts.size ? [...counts].map(([label, count]) => `${label} ${count}`).join(' · ') : '選択なし'}</span> : null}
      <button ref={activityButtonRef} type="button" className="project-history-toggle" aria-label="作業履歴" title={activityExpanded ? '作業履歴を閉じる' : '作業履歴を開く'} aria-expanded={activityExpanded} aria-controls="project-activity-panel" onClick={onToggleActivity}><WorkspaceIcon name="history" /><span>作業履歴</span></button>
      <button type="button" onClick={onReload} disabled={busy} aria-label="プロジェクトを再読み込み" title="プロジェクトを再読み込み"><WorkspaceIcon name="refresh" /><span>再読み込み</span></button>
      <button type="button" onClick={onKeyBindings} aria-label="キーボードショートカット" title="キーボードショートカット"><WorkspaceIcon name="keyboard" /><span>ショートカット</span></button>
      {accountAction}
    </div>
  </aside>;
}
