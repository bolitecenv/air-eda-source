import { useCallback, useEffect, useState } from 'react';
import { useText } from '../common/language';
import { FolderBrowserDialog } from '../local/FolderBrowserDialog';
import {
  getProjectFolder,
  isLocalFolderSupported,
  linkProjectFolder,
  syncProjectFolder,
  unlinkProjectFolder,
  type ProjectFolderStatus,
} from '../local/projectFolders';
import { WorkspaceIcon } from './WorkspaceIcon';

type Props = {
  projectId: string;
  readOnly: boolean;
  onSynced: () => void;
};

export function ProjectFolderPanel({ projectId, readOnly, onSynced }: Props) {
  const uiText = useText();
  const supported = isLocalFolderSupported();
  const [status, setStatus] = useState<ProjectFolderStatus | null>(null);
  const [browserOpen, setBrowserOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');

  const desktop = typeof window !== 'undefined'
    ? (window as Window & {
        airDesktop?: {
          pickFolder?: (options?: { title?: string; create?: boolean }) => Promise<string | null>;
          revealPath?: (targetPath: string) => Promise<boolean>;
        };
      }).airDesktop
    : undefined;

  const refresh = useCallback(async () => {
    if (!supported) return;
    try {
      const next = await getProjectFolder(projectId);
      setStatus(next);
      setError('');
    } catch {
      setStatus(null);
    }
  }, [projectId, supported]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  if (!supported || status === null) {
    return null;
  }

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError('');
    setNotice('');
    try {
      await action();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleLink(path: string) {
    const trimmed = path.trim();
    if (!trimmed) return;
    await run(async () => {
      const next = await linkProjectFolder(projectId, trimmed);
      setStatus(next);
      setNotice(uiText('フォルダに紐づけ、設計ファイルを書き出しました。', 'Linked folder and wrote project files.'));
      onSynced();
    });
  }

  async function handlePickAndLink() {
    if (desktop?.pickFolder) {
      const picked = await desktop.pickFolder({
        title: uiText('紐づけるフォルダを選択（Git リポジトリ内など）', 'Choose a folder to sync with (e.g. inside a Git repo)'),
        create: true,
      });
      if (picked) {
        await handleLink(picked);
      }
      return;
    }
    setBrowserOpen(true);
  }

  async function handleSync() {
    await run(async () => {
      const result = await syncProjectFolder(projectId);
      setStatus({
        linked: true,
        folder_path: result.folder_path,
        last_synced_hash: result.last_synced_hash,
        last_synced_at: Math.floor(Date.now() / 1000),
        exists: result.exists,
      });
      if (result.updated) {
        onSynced();
        setNotice(uiText('フォルダの変更を取り込みました。', 'Loaded changes from folder.'));
      } else {
        setNotice(uiText('フォルダと同期済みです（差分なし）。', 'Already up to date with folder.'));
      }
    });
  }

  async function handleUnlink() {
    await run(async () => {
      await unlinkProjectFolder(projectId);
      setStatus({ linked: false });
      setNotice(uiText('フォルダとの紐づけを解除しました（フォルダ内のファイルはそのまま残ります）。', 'Unlinked folder (files on disk were kept).'));
      onSynced();
    });
  }

  async function handleReveal(targetPath: string) {
    if (!desktop?.revealPath) return;
    await run(async () => {
      await desktop.revealPath!(targetPath);
    });
  }

  return (
    <section className="project-folder-section" aria-labelledby="project-folder-title">
      <div className="project-folder-head">
        <WorkspaceIcon name="folder" size={20} />
        <div>
          <h3 id="project-folder-title">{uiText('ローカルフォルダ連携（Git 管理）', 'Local folder sync (Git)')}</h3>
          <p className="project-folder-desc">
            {status.linked
              ? uiText(
                '編集内容は自動で JSON ファイルに書き出され、Git の pull / checkout 等による外部変更も自動で取り込まれます。',
                'Edits automatically write JSON files to this folder, and external Git changes reload automatically.',
              )
              : uiText(
                '任意のフォルダに紐づけると、SolidCraft（.sc）などと同じ Git リポジトリ内で基板設計を直接管理できます。',
                'Link a local folder to keep board JSON files right alongside SolidCraft (.sc) files in the same Git repo.',
              )}
          </p>
        </div>
      </div>

      {status.linked ? (
        <div className="project-folder-linked">
          <div className="project-folder-path-row">
            <code className="project-folder-path" title={status.folder_path}>{status.folder_path}</code>
            <span className={`project-folder-state ${status.exists ? 'is-ok' : 'is-missing'}`}>
              {status.exists ? uiText('同期中', 'Synced') : uiText('フォルダが見つかりません', 'Folder missing')}
            </span>
          </div>
          <div className="project-folder-actions">
            {desktop?.revealPath ? (
              <button type="button" disabled={busy || !status.exists} onClick={() => void handleReveal(status.folder_path)}>
                <WorkspaceIcon name="folder" size={14} />
                <span>{uiText('フォルダを開く', 'Reveal folder')}</span>
              </button>
            ) : null}
            <button type="button" disabled={busy || !status.exists} onClick={() => void handleSync()}>
              <WorkspaceIcon name="refresh" size={14} />
              <span>{uiText('フォルダから再読み込み', 'Reload from folder')}</span>
            </button>
            {!readOnly ? (
              <button type="button" className="project-folder-unlink" disabled={busy} onClick={() => void handleUnlink()}>
                {uiText('紐づけ解除', 'Unlink')}
              </button>
            ) : null}
          </div>
        </div>
      ) : !readOnly ? (
        <div className="project-folder-link-controls">
          <button type="button" disabled={busy} onClick={() => void handlePickAndLink()}>
            <WorkspaceIcon name="folder" size={15} />
            <span>{uiText('フォルダを選択して紐づける…', 'Choose folder to link…')}</span>
          </button>
        </div>
      ) : null}

      {notice ? <p className="project-folder-notice" role="status">{notice}</p> : null}
      {error ? <p className="project-folder-error" role="alert">{error}</p> : null}

      {browserOpen ? (
        <FolderBrowserDialog
          title={uiText('紐づけるフォルダを選択', 'Choose folder to link')}
          mode="select"
          onSelect={(picked) => { void handleLink(picked); }}
          onClose={() => setBrowserOpen(false)}
        />
      ) : null}
    </section>
  );
}
