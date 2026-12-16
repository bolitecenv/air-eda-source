import { useErrorText } from '../common/language';
import { useEffect, useMemo, useState } from 'react';
import { useText } from '../common/language';
import { WorkspaceDialog } from '../project/WorkspaceDialog';
import { WorkspaceIcon as Icon } from '../project/WorkspaceIcon';
import { workspaceApi, type ProjectSummary } from '../project/workspaceApi';

const timeFormat = (locale:string) => new Intl.DateTimeFormat(locale, {
  month: 'short',
  day: 'numeric',
  hour: '2-digit',
  minute: '2-digit',
});

export function OpenProjectDialog({
  currentProjectId,
  onSelect,
  onClose,
}: {
  currentProjectId?: string | null;
  onSelect: (id: string) => void;
  onClose: () => void;
}) {
  const describeError = useErrorText();
  const t = useText();
  const formatTime = timeFormat(t('ja-JP', 'en-US'));
  const [projects, setProjects] = useState<ProjectSummary[] | null>(null);
  const [error, setError] = useState('');
  const [query, setQuery] = useState('');
  const [activeIndex, setActiveIndex] = useState(0);

  useEffect(() => {
    let active = true;
    setProjects(null);
    setError('');
    workspaceApi<ProjectSummary[]>('/api/v1/projects')
      .then((list) => {
        if (!active) return;
        setProjects([...list].sort((a, b) => (b.updated_at || 0) - (a.updated_at || 0)));
      })
      .catch((err: Error) => {
        if (active) {
          setError(err.message || t('プロジェクト一覧を読み込めませんでした。', 'Could not load projects.'));
          setProjects([]);
        }
      });
    return () => { active = false; };
  }, [t]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!projects) return [];
    if (!q) return projects;
    return projects.filter((p) =>
      `${p.name} ${p.id}`.toLowerCase().includes(q),
    );
  }, [projects, query]);

  useEffect(() => {
    setActiveIndex(0);
  }, [query, projects]);

  function openChoice(project: ProjectSummary) {
    onSelect(project.id);
    onClose();
  }

  return (
    <WorkspaceDialog title={t('プロジェクトを切り替え', 'Switch project')} onClose={onClose}>
      <div className="open-project-picker">
        <label className="ws-search open-project-search">
          <Icon name="search" size={16} />
          <input
            autoFocus
            type="search"
            aria-label={t('プロジェクトを検索', 'Search projects')}
            placeholder={t('プロジェクト名または ID で検索…', 'Search by project name or ID…')}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'ArrowDown' && filtered.length > 0) {
                e.preventDefault();
                setActiveIndex((i) => Math.min(filtered.length - 1, i + 1));
              } else if (e.key === 'ArrowUp' && filtered.length > 0) {
                e.preventDefault();
                setActiveIndex((i) => Math.max(0, i - 1));
              } else if (e.key === 'Enter' && filtered[activeIndex]) {
                e.preventDefault();
                openChoice(filtered[activeIndex]);
              }
            }}
          />
        </label>
        {error ? <p className="home-error" role="alert">{describeError(error)}</p> : null}
        {projects === null ? (
          <p className="open-project-empty" role="status">{t('読み込み中…', 'Loading…')}</p>
        ) : filtered.length === 0 ? (
          <p className="open-project-empty">
            {query ? t('一致するプロジェクトはありません。', 'No matching projects.') : t('保存されたプロジェクトはまだありません。', 'No saved projects yet.')}
          </p>
        ) : (
          <ul className="open-project-list" role="listbox" aria-label={t('プロジェクト一覧', 'Project list')}>
            {filtered.map((p, index) => {
              const title = p.name || p.id;
              const isCurrent = p.id === currentProjectId;
              const isActive = index === activeIndex;
              return (
                <li key={p.id}>
                  <button
                    type="button"
                    role="option"
                    aria-selected={isActive}
                    className={`open-project-item${isActive ? ' is-active' : ''}${isCurrent ? ' is-current' : ''}`}
                    onMouseEnter={() => setActiveIndex(index)}
                    onClick={() => openChoice(p)}
                  >
                    <span className="open-project-item-main">
                      <strong>
                        {title}
                        {isCurrent ? <span className="open-project-current-badge">{t('表示中', 'Open')}</span> : null}
                      </strong>
                      <small>{p.component_count} {t('部品', 'parts')} · {p.net_count} {t('ネット', 'nets')}</small>
                    </span>
                    <span className="open-project-item-time">
                      {p.updated_at ? formatTime.format(p.updated_at * 1000) : t('作成直後', 'Just created')}
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </WorkspaceDialog>
  );
}
