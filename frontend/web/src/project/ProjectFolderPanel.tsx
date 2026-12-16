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
      setNotice(uiText('ui.linked_folder_and_wrote_project_files'));
      onSynced();
    });
  }

  async function handlePickAndLink() {
    if (desktop?.pickFolder) {
      const picked = await desktop.pickFolder({
        title: uiText('ui.choose_a_folder_to_sync_with_e'),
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
        setNotice(uiText('ui.loaded_changes_from_folder'));
      } else {
        setNotice(uiText('ui.already_up_to_date_with_folder'));
      }
    });
  }

  async function handleUnlink() {
    await run(async () => {
      await unlinkProjectFolder(projectId);
      setStatus({ linked: false });
      setNotice(uiText('ui.unlinked_folder_files_on_disk_were_kept'));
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
          <h3 id="project-folder-title">{uiText('ui.local_folder_sync_git')}</h3>
          <p className="project-folder-desc">
            {status.linked
              ? uiText('ui.edits_automatically_write_json_files_to_this')
              : uiText('ui.link_a_local_folder_to_keep_board')}
          </p>
        </div>
      </div>

      {status.linked ? (
        <div className="project-folder-linked">
          <div className="project-folder-path-row">
            <code className="project-folder-path" title={status.folder_path}>{status.folder_path}</code>
            <span className={`project-folder-state ${status.exists ? 'is-ok' : 'is-missing'}`}>
              {status.exists ? uiText('ui.synced') : uiText('ui.folder_missing')}
            </span>
          </div>
          <div className="project-folder-actions">
            {desktop?.revealPath ? (
              <button type="button" disabled={busy || !status.exists} onClick={() => void handleReveal(status.folder_path)}>
                <WorkspaceIcon name="folder" size={14} />
                <span>{uiText('ui.reveal_folder')}</span>
              </button>
            ) : null}
            <button type="button" disabled={busy || !status.exists} onClick={() => void handleSync()}>
              <WorkspaceIcon name="refresh" size={14} />
              <span>{uiText('ui.reload_from_folder')}</span>
            </button>
            {!readOnly ? (
              <button type="button" className="project-folder-unlink" disabled={busy} onClick={() => void handleUnlink()}>
                {uiText('ui.unlink')}
              </button>
            ) : null}
          </div>
        </div>
      ) : !readOnly ? (
        <div className="project-folder-link-controls">
          <button type="button" disabled={busy} onClick={() => void handlePickAndLink()}>
            <WorkspaceIcon name="folder" size={15} />
            <span>{uiText('ui.choose_folder_to_link')}</span>
          </button>
        </div>
      ) : null}

      {notice ? <p className="project-folder-notice" role="status">{notice}</p> : null}
      {error ? <p className="project-folder-error" role="alert">{error}</p> : null}

      {browserOpen ? (
        <FolderBrowserDialog
          title={uiText('ui.choose_folder_to_link_2')}
          mode="select"
          onSelect={(picked) => { void handleLink(picked); }}
          onClose={() => setBrowserOpen(false)}
        />
      ) : null}
    </section>
  );
}
