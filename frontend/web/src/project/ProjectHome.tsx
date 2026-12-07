import { WorkspaceIcon as Icon } from './WorkspaceIcon';
import type { ProjectSummary } from './workspaceApi';
import './project-home.css';

export function ProjectBrand() {
  return <a className="ws-brand" href="/" aria-label="AIR-eda ホーム">
    <span className="ws-brand-mark"><Icon name="board" size={23} /></span>AIR<span className="ws-brand-suffix">eda</span>
  </a>;
}

export function ProjectViewToggle({ layout, onChange }: {
  layout: 'list' | 'grid'; onChange: (value: 'list' | 'grid') => void;
}) {
  return <div className="ws-view-toggle" aria-label="表示形式">{(['list','grid'] as const).map(value =>
    <button key={value} aria-label={value === 'list' ? 'リスト表示' : 'グリッド表示'}
      className={value === layout ? 'active' : ''} aria-pressed={value === layout}
      onClick={() => onChange(value)}><Icon name={value} /></button>)}</div>;
}

export function ProjectPreview({ project }: { project: ProjectSummary }) {
  return <span className="home-preview" aria-hidden="true">
    <img loading="lazy" alt="" src={'/api/v1/projects/' + encodeURIComponent(project.id) + '/thumbnail.svg?t=' + project.updated_at} />
    {!project.board_part_count && !project.component_count && <Icon name="schematic" size={32} />}
  </span>;
}
