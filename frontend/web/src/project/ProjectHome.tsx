import { useText } from '../common/language';
import { useEffect, useRef, useState } from 'react';
import { WorkspaceIcon as Icon } from './WorkspaceIcon';
import type { ProjectSummary } from './workspaceApi';
import './project-home.css';

export function ProjectBrand() {
  const t = useText();
  return <a className="ws-brand" href="/" aria-label={t('AIR-eda ホーム', 'AIR-eda home')}>
    <span className="ws-brand-mark"><Icon name="board" size={23} /></span>AIR<span className="ws-brand-suffix">eda</span>
  </a>;
}

export function ProjectViewToggle({ layout, onChange }: {
  layout: 'list' | 'grid'; onChange: (value: 'list' | 'grid') => void;
}) {
  const t = useText();
  return <div className="ws-view-toggle" aria-label={t('表示形式', 'View mode')}>{(['list','grid'] as const).map(value =>
    <button key={value} aria-label={value === 'list' ? t('リスト表示', 'List view') : t('グリッド表示', 'Grid view')}
      className={value === layout ? 'active' : ''} aria-pressed={value === layout}
      onClick={() => onChange(value)}><Icon name={value} /></button>)}</div>;
}

export function ProjectPreview({ project, loadRemote }: { project: ProjectSummary; loadRemote?: (id: string) => Promise<string> }) {
  const ref = useRef<HTMLSpanElement>(null);
  const [remoteUrl, setRemoteUrl] = useState('');
  useEffect(() => {
    if (!loadRemote || !ref.current) return;
    let active = true;
    let url = '';
    setRemoteUrl('');
    const observer = new IntersectionObserver(entries => {
      if (!entries.some(entry => entry.isIntersecting)) return;
      observer.disconnect();
      loadRemote(project.id).then(svg => {
        if (!active) return;
        url = URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml' }));
        setRemoteUrl(url);
      }).catch(() => { /* Older services may not have previews yet. */ });
    });
    observer.observe(ref.current);
    return () => { active = false; observer.disconnect(); if (url) URL.revokeObjectURL(url); };
  }, [project.id, project.updated_at, loadRemote]);
  const url = loadRemote ? remoteUrl : project.info?.thumbnail || `/api/v1/projects/${encodeURIComponent(project.id)}/thumbnail.svg?t=${project.updated_at}`;
  return <span ref={ref} className={'home-preview' + (project.board_part_count ? ' pcb-preview' : '')} aria-hidden="true">
    {url && <img loading="lazy" alt="" src={url} />}
    {(!url || (!project.info?.thumbnail && !project.board_part_count && !project.component_count)) && <Icon name="schematic" size={32} />}
  </span>;
}
