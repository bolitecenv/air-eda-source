import { useErrorText } from '../common/language';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { useText } from '../common/language';
import { WorkspaceDialog } from '../project/WorkspaceDialog';
import { WorkspaceIcon } from '../project/WorkspaceIcon';
import '../styles/project-workspace.css';
import {
  browseLocalFolders,
  createLocalSubfolder,
  type FolderBrowseResult,
  type FolderEntry,
} from './projectFolders';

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
            title={uiText('上のフォルダへ', 'Go up')}
            aria-label={uiText('上のフォルダへ', 'Go up')}
            onClick={() => { if (data?.parent) void load(data.parent); }}
          >
            <WorkspaceIcon name="back" size={15} />
          </button>
          <nav className="folder-browser-crumbs" aria-label={uiText('現在の場所', 'Current path')}>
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
              <span>{uiText('新規フォルダ', 'New folder')}</span>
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
              placeholder={uiText('新しいフォルダ名（例: pcb）', 'New folder name (e.g. pcb)')}
              disabled={creatingBusy}
            />
            <button type="submit" className="ws-primary" disabled={creatingBusy || !newFolderName.trim()}>
              {uiText('作成', 'Create')}
            </button>
            <button type="button" className="ws-secondary" disabled={creatingBusy} onClick={() => setCreatingFolder(false)}>
              {uiText('取消', 'Cancel')}
            </button>
          </form>
        ) : null}

        {error ? <p className="folder-browser-error" role="alert">{describeError(error)}</p> : null}

        <div className="folder-browser-body">
          {data?.shortcuts.length ? (
            <aside className="folder-browser-sidebar" aria-label={uiText('よく使う場所', 'Favorites')}>
              <span className="folder-browser-sidebar-label">{uiText('よく使う場所', 'Favorites')}</span>
              {data.shortcuts.map((shortcut) => (
                <button
                  key={shortcut.path}
                  type="button"
                  className={data.path === shortcut.path ? 'is-active' : undefined}
                  onClick={() => void load(shortcut.path)}
                >
                  <WorkspaceIcon name="folder" size={15} />
                  <span>{uiText(shortcut.label, shortcut.english_label)}</span>
                </button>
              ))}
            </aside>
          ) : null}

          <div className="folder-browser-list-wrap">
            {loading && !data ? (
              <p className="folder-browser-empty">{uiText('読み込み中…', 'Loading…')}</p>
            ) : data && data.entries.length === 0 ? (
              <p className="folder-browser-empty">
                {data.has_project
                  ? uiText('このフォルダに AIR-eda プロジェクト（manifest.json）があります。', 'This folder contains an AIR-eda project (manifest.json).')
                  : uiText('サブフォルダはありません。', 'No subfolders here.')}
              </p>
            ) : (
              <ul className="folder-browser-list" role="listbox" aria-label={uiText('フォルダ一覧', 'Folders')}>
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
                          title={uiText('このフォルダの中を見る', 'Open subfolder')}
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
                {uiText('AIR-eda バッジが付いたフォルダ（manifest.json を含む）を選択してください。ダブルクリックで中に入れます。', 'Select a folder marked AIR-eda (containing manifest.json). Double-click to open subfolders.')}
              </span>
            ) : (
              <code title={targetPath}>{targetPath}</code>
            )}
          </div>
          <div className="folder-browser-actions">
            <button type="button" className="ws-secondary" onClick={onClose}>
              {uiText('キャンセル', 'Cancel')}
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
                ? uiText('このフォルダを開く', 'Open this folder')
                : uiText('このフォルダを選択', 'Choose this folder')}
            </button>
          </div>
        </footer>
      </div>
    </WorkspaceDialog>
  );
}
