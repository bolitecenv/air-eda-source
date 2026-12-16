import { useErrorText, useText } from '../common/language';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { WorkspaceDialog } from '../project/WorkspaceDialog';
import { WorkspaceIcon } from '../project/WorkspaceIcon';
import '../styles/project-workspace.css';
import {
  browseLocalFolders,
  createLocalSubfolder,
  type FolderBrowseResult,
  type FolderEntry,
} from './projectFolders';

const folderKeys = new Map([
  ['Home', 'folder.home'], ['Desktop', 'folder.desktop'], ['Documents', 'folder.documents'],
  ['Development', 'folder.development'], ['Projects', 'folder.projects'],
]);

type Props = {
  title: string;
  mode: 'open' | 'select';
  initialPath?: string;
  onSelect: (folderPath: string) => void;
  onClose: () => void;
};

function pathBreadcrumbs(fullPath: string): Array<{ label: string; path: string }> {
  if (!fullPath) return [];
  const isWindows = /^[A-Za-z]:[\\/]/.test(fullPath);
  if (isWindows) {
    const parts = fullPath.split(/[\\/]+/).filter(Boolean);
    return parts.map((part, idx) => ({
      label: part,
      path: idx === 0 ? `${part}\\` : parts.slice(0, idx + 1).join('\\'),
    }));
  }
  const parts = fullPath.split('/').filter(Boolean);
  return parts.map((part, idx) => ({
    label: part,
    path: '/' + parts.slice(0, idx + 1).join('/'),
  }));
}

export function FolderBrowserDialog({
  title,
  mode,
  initialPath,
  onSelect,
  onClose,
}: Props) {
  const describeError = useErrorText();
  const uiText = useText();
  function shortcutLabel(shortcut: FolderBrowseResult['shortcuts'][number]) {
    const key = folderKeys.get(shortcut.english_label);
    return key ? uiText(key) : shortcut.label;
  }
  const [data, setData] = useState<FolderBrowseResult | null>(null);
  const [selected, setSelected] = useState<FolderEntry | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [creatingFolder, setCreatingFolder] = useState(false);
  const [newFolderName, setNewFolderName] = useState('');
  const [creatingBusy, setCreatingBusy] = useState(false);

  const load = useCallback(async (targetPath?: string) => {
    setLoading(true);
    setError('');
    setSelected(null);
    setCreatingFolder(false);
    try {
      const result = await browseLocalFolders(targetPath);
      setData(result);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load(initialPath);
  }, [initialPath, load]);

  const crumbs = useMemo(() => pathBreadcrumbs(data?.path ?? ''), [data?.path]);

  // The folder that will be confirmed if the user clicks the primary button.
  const targetPath = selected?.path ?? data?.path ?? '';
  const targetHasProject = selected ? selected.has_project : Boolean(data?.has_project);
  const canConfirm = Boolean(targetPath) && (mode === 'select' || targetHasProject);

  async function handleCreateFolder() {
    if (!data || !newFolderName.trim()) return;
    setCreatingBusy(true);
    setError('');
    try {
      const created = await createLocalSubfolder(data.path, newFolderName.trim());
      setNewFolderName('');
      setCreatingFolder(false);
      await load(created.path);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setCreatingBusy(false);
    }
  }

  return (
    <WorkspaceDialog title={title} onClose={onClose} wide>
      <div className="folder-browser">
        <div className="folder-browser-toolbar">
          <button
            type="button"
            className="folder-browser-up"
            disabled={loading || !data?.parent}
            title={uiText('ui.go_up')}
            aria-label={uiText('ui.go_up')}
            onClick={() => { if (data?.parent) void load(data.parent); }}
          >
            <WorkspaceIcon name="back" size={15} />
          </button>
          <nav className="folder-browser-crumbs" aria-label={uiText('ui.current_path')}>
            {crumbs.map((crumb, index) => (
              <span key={crumb.path} className="folder-browser-crumb-item">
                {index > 0 ? <span className="folder-browser-sep" aria-hidden="true">/</span> : null}
                <button
                  type="button"
                  className={index === crumbs.length - 1 ? 'is-current' : undefined}
                  disabled={loading}
                  onClick={() => void load(crumb.path)}
                >
                  {crumb.label}
                </button>
              </span>
            ))}
          </nav>
          {mode === 'select' && data ? (
            <button
              type="button"
              className="folder-browser-new-btn"
              disabled={loading || creatingBusy}
              onClick={() => { setCreatingFolder((v) => !v); setNewFolderName(''); setError(''); }}
            >
              <WorkspaceIcon name="plus" size={14} />
              <span>{uiText('ui.new_folder')}</span>
            </button>
          ) : null}
        </div>

        {creatingFolder && data ? (
          <form
            className="folder-browser-mkdir"
            onSubmit={(event) => {
              event.preventDefault();
              void handleCreateFolder();
            }}
          >
            <input
              autoFocus
              type="text"
              value={newFolderName}
              onChange={(event) => setNewFolderName(event.target.value)}
              placeholder={uiText('ui.new_folder_name_e_g_pcb')}
              disabled={creatingBusy}
            />
            <button type="submit" className="ws-primary" disabled={creatingBusy || !newFolderName.trim()}>
              {uiText('ui.create')}
            </button>
            <button type="button" className="ws-secondary" disabled={creatingBusy} onClick={() => setCreatingFolder(false)}>
              {uiText('ui.cancel_2')}
            </button>
          </form>
        ) : null}

        {error ? <p className="folder-browser-error" role="alert">{describeError(error)}</p> : null}

        <div className="folder-browser-body">
          {data?.shortcuts.length ? (
            <aside className="folder-browser-sidebar" aria-label={uiText('ui.favorites')}>
              <span className="folder-browser-sidebar-label">{uiText('ui.favorites')}</span>
              {data.shortcuts.map((shortcut) => (
                <button
                  key={shortcut.path}
                  type="button"
                  className={data.path === shortcut.path ? 'is-active' : undefined}
                  onClick={() => void load(shortcut.path)}
                >
                  <WorkspaceIcon name="folder" size={15} />
                  <span>{shortcutLabel(shortcut)}</span>
                </button>
              ))}
            </aside>
          ) : null}

          <div className="folder-browser-list-wrap">
            {loading && !data ? (
              <p className="folder-browser-empty">{uiText('ui.loading')}</p>
            ) : data && data.entries.length === 0 ? (
              <p className="folder-browser-empty">
                {data.has_project
                  ? uiText('ui.this_folder_contains_an_air_eda_project')
                  : uiText('ui.no_subfolders_here')}
              </p>
            ) : (
              <ul className="folder-browser-list" role="listbox" aria-label={uiText('ui.folders')}>
                {data?.entries.map((entry) => {
                  const isSelected = selected?.path === entry.path;
                  return (
                    <li key={entry.path}>
                      <button
                        type="button"
                        role="option"
                        aria-selected={isSelected}
                        className={`folder-browser-row${isSelected ? ' is-selected' : ''}${entry.has_project ? ' has-project' : ''}`}
                        onClick={() => setSelected(isSelected ? null : entry)}
                        onDoubleClick={() => void load(entry.path)}
                      >
                        <WorkspaceIcon name="folder" size={16} />
                        <span className="folder-browser-name">{entry.name}</span>
                        <span className="folder-browser-badges">
                          {entry.has_project ? <span className="folder-badge is-project">AIR-eda</span> : null}
                          {entry.has_git ? <span className="folder-badge is-git">Git</span> : null}
                        </span>
                        <span
                          className="folder-browser-enter"
                          role="button"
                          tabIndex={-1}
                          title={uiText('ui.open_subfolder')}
                          onClick={(event) => {
                            event.stopPropagation();
                            void load(entry.path);
                          }}
                        >
                          <WorkspaceIcon name="chevron" size={14} />
                        </span>
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}
          </div>
        </div>

        <footer className="folder-browser-footer">
          <div className="folder-browser-selection">
            {mode === 'open' && !targetHasProject ? (
              <span className="folder-browser-hint">
                {uiText('ui.select_a_folder_marked_air_eda_containing')}
              </span>
            ) : (
              <code title={targetPath}>{targetPath}</code>
            )}
          </div>
          <div className="folder-browser-actions">
            <button type="button" className="ws-secondary" onClick={onClose}>
              {uiText('ui.cancel')}
            </button>
            <button
              type="button"
              className="ws-primary"
              disabled={!canConfirm}
              onClick={() => {
                if (canConfirm) {
                  onSelect(targetPath);
                  onClose();
                }
              }}
            >
              {mode === 'open'
                ? uiText('ui.open_this_folder')
                : uiText('ui.choose_this_folder')}
            </button>
          </div>
        </footer>
      </div>
    </WorkspaceDialog>
  );
}
