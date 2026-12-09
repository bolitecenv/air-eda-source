import { useCallback, useEffect, useState } from 'react';
import { WorkspaceDialog } from '../project/WorkspaceDialog';
import desktopMark from './desktop-mark.svg';

export type UpdateProgress = {
  received: number;
  total: number;
  percent: number;
};

export type UpdateState = {
  version: string;
  channel: 'stable' | 'preview';
  running: string;
  available?: string;
  availableSize?: number;
  notes?: string;
  ready: boolean;
  busy: boolean;
  busyAction?: 'init' | 'check' | 'download' | 'install' | 'channel' | 'migrate' | 'canonical' | null;
  progress?: UpdateProgress | null;
  checked: boolean;
  error: string;
  migration?: { running: string; canonical: string; installed?: string; old: string[] };
};

export type UpdateAction =
  | 'status'
  | 'check'
  | 'download'
  | 'install'
  | 'stable'
  | 'preview'
  | 'canonical'
  | 'migrate';

type ProjectSaveInfo = {
  loading: boolean;
  hasChanges: boolean;
  currentHash: string | null;
  snapshotError: string | null;
  saving: boolean;
  savedNotice: string;
  saveError: string;
};

function readOpenProjectId(): string | null {
  const id = new URLSearchParams(window.location.search).get('project');
  return id && id.trim() ? id.trim() : null;
}

function formatBytes(bytes?: number): string {
  if (!bytes || !Number.isFinite(bytes) || bytes <= 0) return '';
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${bytes} B`;
}

function busyLabel(action?: UpdateState['busyAction']): string {
  switch (action) {
    case 'download': return 'インストーラーをダウンロード中…';
    case 'install': return '更新ファイルを検証して起動中…';
    case 'channel': return 'チャンネルを切り替えて確認中…';
    case 'migrate': return '旧版を退避しています…';
    case 'canonical': return '標準の AIR-eda を起動中…';
    case 'check':
    case 'init':
    default:
      return 'アップデートを確認中…';
  }
}

async function flushOpenEditors(): Promise<void> {
  const promises: Promise<void>[] = [];
  window.dispatchEvent(new CustomEvent('air-desktop:flush-before-save', { detail: { promises } }));
  if (promises.length > 0) {
    await Promise.race([
      Promise.allSettled(promises),
      new Promise<void>((resolve) => window.setTimeout(resolve, 2000)),
    ]);
  }
}

async function waitForHomeUrl(): Promise<void> {
  for (let i = 0; i < 20; i++) {
    if (window.location.pathname === '/' && !window.location.search) return;
    await new Promise<void>((resolve) => window.setTimeout(resolve, 25));
  }
}

export function DesktopUpdates() {
  const desktop = window.airDesktop;
  const [state, setState] = useState<UpdateState>();
  const [open, setOpen] = useState(false);
  const [failure, setFailure] = useState('');
  const [openProjectId, setOpenProjectId] = useState<string | null>(() => readOpenProjectId());
  const [projectSave, setProjectSave] = useState<ProjectSaveInfo>({
    loading: false,
    hasChanges: false,
    currentHash: null,
    snapshotError: null,
    saving: false,
    savedNotice: '',
    saveError: '',
  });

  useEffect(() => {
    if (!desktop?.update) return;
    let active = true;
    const stop = desktop.onUpdate((value) => { if (active) setState(value); });
    const stopMenu = desktop.onUpdateOpen(() => {
      setOpenProjectId(readOpenProjectId());
      setOpen(true);
    });
    desktop.update('status')
      .then((value) => { if (active) setState(value); })
      .catch((e) => setFailure((e as Error).message));
    return () => { active = false; stop(); stopMenu(); };
  }, [desktop]);

  useEffect(() => {
    const syncUrl = () => setOpenProjectId(readOpenProjectId());
    window.addEventListener('popstate', syncUrl);
    window.addEventListener('air-desktop:open-project', syncUrl);
    window.addEventListener('air-desktop:exit-project', syncUrl);
    return () => {
      window.removeEventListener('popstate', syncUrl);
      window.removeEventListener('air-desktop:open-project', syncUrl);
      window.removeEventListener('air-desktop:exit-project', syncUrl);
    };
  }, []);

  const refreshProjectSaveStatus = useCallback(async (projectId: string) => {
    setProjectSave((prev) => ({ ...prev, loading: true, saveError: '' }));
    try {
      const response = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/versions`);
      if (!response.ok) throw new Error(`保存状態の確認に失敗しました (HTTP ${response.status})`);
      const data = await response.json() as {
        current_hash: string | null;
        has_changes: boolean;
        snapshot_error: string | null;
      };
      setProjectSave((prev) => ({
        ...prev,
        loading: false,
        hasChanges: Boolean(data.has_changes),
        currentHash: data.current_hash ?? null,
        snapshotError: data.snapshot_error ?? null,
      }));
      return data;
    } catch (e) {
      setProjectSave((prev) => ({
        ...prev,
        loading: false,
        saveError: (e as Error).message,
      }));
      return null;
    }
  }, []);

  useEffect(() => {
    if (!open) return;
    const id = readOpenProjectId();
    setOpenProjectId(id);
    if (!id) {
      setProjectSave({
        loading: false,
        hasChanges: false,
        currentHash: null,
        snapshotError: null,
        saving: false,
        savedNotice: '',
        saveError: '',
      });
      return;
    }
    setProjectSave((prev) => ({ ...prev, savedNotice: '', saveError: '' }));
    void refreshProjectSaveStatus(id);
  }, [open, openProjectId, refreshProjectSaveStatus]);

  if (!desktop?.update) return null;

  async function run(action: UpdateAction) {
    setFailure('');
    try {
      setState(await desktop!.update(action));
    } catch (e) {
      setFailure((e as Error).message);
    }
  }

  async function saveCurrentProject(): Promise<boolean> {
    const id = readOpenProjectId();
    if (!id) return true;
    setFailure('');
    setProjectSave((prev) => ({ ...prev, saving: true, savedNotice: '', saveError: '' }));
    try {
      await flushOpenEditors();
      const latest = await refreshProjectSaveStatus(id);
      if (!latest) return false;
      if (latest.has_changes) {
        if (!latest.current_hash) {
          throw new Error(latest.snapshot_error || '保存用ハッシュを取得できませんでした。');
        }
        const label = state?.available
          ? `v${state.available} へのアップデート前の保存`
          : 'アップデート前の保存';
        const res = await fetch(`/api/v1/projects/${encodeURIComponent(id)}/versions`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ message: label, expected_hash: latest.current_hash }),
        });
        if (!res.ok) {
          const text = await res.text().catch(() => '');
          throw new Error(text || `保存に失敗しました (HTTP ${res.status})`);
        }
        await refreshProjectSaveStatus(id);
        setProjectSave((prev) => ({
          ...prev,
          saving: false,
          hasChanges: false,
          savedNotice: 'チェックポイントを保存しました。',
        }));
      } else {
        setProjectSave((prev) => ({
          ...prev,
          saving: false,
          savedNotice: '最新の状態が保存済みです。',
        }));
      }
      return true;
    } catch (e) {
      setProjectSave((prev) => ({
        ...prev,
        saving: false,
        saveError: (e as Error).message,
      }));
      return false;
    }
  }

  async function returnToHome() {
    await flushOpenEditors();
    window.dispatchEvent(new CustomEvent('air-desktop:exit-project'));
    await waitForHomeUrl();
    setOpenProjectId(null);
    setFailure('');
  }

  async function saveAndInstall() {
    if (openProjectId) {
      if (projectSave.hasChanges) {
        const ok = await saveCurrentProject();
        if (!ok) return;
      } else {
        await flushOpenEditors();
      }
      window.dispatchEvent(new CustomEvent('air-desktop:exit-project'));
      await waitForHomeUrl();
      setOpenProjectId(null);
    }
    await run('install');
  }

  const location = state?.migration;
  const outside = location && location.running !== location.canonical;
  const isBusy = Boolean(state?.busy || projectSave.saving);
  const progress = state?.progress;
  const errorMessage = failure || state?.error || '';
  const hasNotes = Boolean(state?.notes && state.notes.trim().length > 0);

  let statusKind: 'busy' | 'ready' | 'available' | 'latest' | 'idle' = 'idle';
  let statusText = 'バージョン情報を取得しています';
  if (state?.busy) {
    statusKind = 'busy';
    statusText = busyLabel(state.busyAction);
  } else if (state?.available && state.ready) {
    statusKind = 'ready';
    statusText = `v${state.available} のインストール準備完了`;
  } else if (state?.available) {
    statusKind = 'available';
    statusText = `新しいバージョン v${state.available} があります`;
  } else if (state?.checked && !errorMessage) {
    statusKind = 'latest';
    statusText = '最新バージョンです';
  }

  return (
    <>
      <header className="desktop-titlebar">
        <div className="desktop-titlebar-inner">
          <span className="desktop-window-name">AIR-eda</span>
          <button
            className="desktop-version"
            title={state?.available ? `v${state.available} に更新` : 'バージョンと更新を確認'}
            aria-haspopup="dialog"
            onClick={() => {
              setOpenProjectId(readOpenProjectId());
              setOpen(true);
            }}
          >
            {state ? `v${state.version}` : 'バージョン'}
            {state?.available && <strong>更新あり</strong>}
          </button>
        </div>
      </header>
      {open && (
        <WorkspaceDialog
          title="AIR-eda アップデート"
          busy={isBusy}
          onClose={() => setOpen(false)}
        >
          <div className="air-updates">
            {state && (
              <>
                <div className="air-upd-hero">
                  <div className="air-upd-brand-icon" aria-hidden="true">
                    <img src={desktopMark} alt="" width={32} height={32} />
                  </div>
                  <div className="air-upd-hero-copy">
                    <div className="air-upd-hero-title">
                      <strong>AIR-eda</strong>
                      <span className="air-upd-ver-pill">v{state.version}</span>
                    </div>
                    <div className={`air-upd-status is-${statusKind}`} role="status">
                      {statusKind === 'busy' && <span className="air-upd-spinner" aria-hidden="true" />}
                      {statusKind === 'latest' && (
                        <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                          <path d="M3.5 8.5L6.5 11.5L12.5 4.5" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
                        </svg>
                      )}
                      {statusKind === 'ready' && (
                        <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                          <path d="M8 2.5v7m0 0L5.2 6.7M8 9.5l2.8-2.8M3 13h10" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
                        </svg>
                      )}
                      <span>{statusText}</span>
                    </div>
                  </div>
                  <button
                    type="button"
                    className="air-upd-btn-ghost"
                    disabled={isBusy}
                    onClick={() => void run('check')}
                  >
                    <svg
                      className={state.busy && state.busyAction === 'check' ? 'is-spinning' : undefined}
                      width="14"
                      height="14"
                      viewBox="0 0 16 16"
                      fill="none"
                      aria-hidden="true"
                    >
                      <path
                        d="M13.5 8a5.5 5.5 0 1 1-1.35-3.6M13.5 2.5v2.4h-2.4"
                        stroke="currentColor"
                        strokeWidth="1.5"
                        strokeLinecap="round"
                        strokeLinejoin="round"
                      />
                    </svg>
                    <span>再確認</span>
                  </button>
                </div>

                {state.available && (
                  <section className="air-upd-card" aria-label="利用可能なアップデート">
                    <div className="air-upd-card-head">
                      <div className="air-upd-version-flow">
                        <span className="air-upd-ver-from">v{state.version}</span>
                        <span className="air-upd-ver-arrow" aria-hidden="true">→</span>
                        <span className="air-upd-ver-to">v{state.available}</span>
                      </div>
                      {state.availableSize ? (
                        <span className="air-upd-size">{formatBytes(state.availableSize)}</span>
                      ) : null}
                    </div>

                    <div className="air-upd-notes">
                      {hasNotes ? state.notes : '最新の機能改善・不具合修正が含まれています。'}
                    </div>

                    {state.busy && state.busyAction === 'download' && (
                      <div className="air-upd-progress" role="progressbar" aria-valuenow={progress?.percent ?? 0} aria-valuemin={0} aria-valuemax={100}>
                        <div className="air-upd-progress-bar">
                          <div
                            className="air-upd-progress-fill"
                            style={{ width: `${progress?.percent ?? 0}%` }}
                          />
                        </div>
                        <div className="air-upd-progress-meta">
                          <span>ダウンロード中…</span>
                          <span>
                            {progress?.percent ?? 0}%
                            {progress?.total ? ` · ${formatBytes(progress.received)} / ${formatBytes(progress.total)}` : ''}
                          </span>
                        </div>
                      </div>
                    )}

                    {openProjectId && (
                      <div className={`air-upd-save-banner ${projectSave.hasChanges ? 'has-changes' : 'is-clean'}`}>
                        <div className="air-upd-save-copy">
                          <div className="air-upd-save-head">
                            <strong>編集中のプロジェクト: {openProjectId}</strong>
                            <span className={`air-upd-save-badge ${projectSave.hasChanges ? 'is-dirty' : 'is-saved'}`}>
                              {projectSave.loading
                                ? '確認中…'
                                : projectSave.hasChanges
                                  ? '未保存の変更あり'
                                  : '保存済み'}
                            </span>
                          </div>
                          <p>
                            {projectSave.hasChanges
                              ? '更新を適用する前に変更を保存し、ホーム画面へ戻ります。'
                              : '最新の状態が保存されています。ホームへ戻ってそのまま更新できます。'}
                          </p>
                          {projectSave.savedNotice && (
                            <p className="air-upd-save-ok" role="status">{projectSave.savedNotice}</p>
                          )}
                          {projectSave.saveError && (
                            <p className="air-upd-save-err" role="alert">{projectSave.saveError}</p>
                          )}
                        </div>
                        <div className="air-upd-save-actions">
                          <button
                            type="button"
                            className="air-upd-btn-secondary"
                            disabled={isBusy || projectSave.loading}
                            onClick={() => void saveCurrentProject()}
                          >
                            {projectSave.saving ? '保存中…' : '今すぐ保存'}
                          </button>
                          <button
                            type="button"
                            className="air-upd-btn-ghost"
                            disabled={isBusy}
                            onClick={() => void returnToHome()}
                          >
                            ホームへ戻る
                          </button>
                        </div>
                      </div>
                    )}

                    <div className="air-upd-actions">
                      {state.ready ? (
                        <button
                          type="button"
                          className="air-upd-btn-primary"
                          disabled={isBusy}
                          onClick={() => void saveAndInstall()}
                        >
                          {openProjectId
                            ? projectSave.hasChanges
                              ? `保存して終了・v${state.available} に更新`
                              : `ホームに戻って v${state.available} に更新`
                            : `終了して v${state.available} に更新する`}
                        </button>
                      ) : (
                        <button
                          type="button"
                          className="air-upd-btn-primary"
                          disabled={isBusy}
                          onClick={() => void run('download')}
                        >
                          {state.busy && state.busyAction === 'download'
                            ? 'ダウンロード中…'
                            : `v${state.available} をダウンロード`}
                        </button>
                      )}
                    </div>
                  </section>
                )}

                {!state.available && openProjectId && (outside || Boolean(location?.old.length)) && (
                  <div className={`air-upd-save-banner ${projectSave.hasChanges ? 'has-changes' : 'is-clean'}`}>
                    <div className="air-upd-save-copy">
                      <div className="air-upd-save-head">
                        <strong>編集中のプロジェクト: {openProjectId}</strong>
                        <span className={`air-upd-save-badge ${projectSave.hasChanges ? 'is-dirty' : 'is-saved'}`}>
                          {projectSave.loading
                            ? '確認中…'
                            : projectSave.hasChanges
                              ? '未保存の変更あり'
                              : '保存済み'}
                        </span>
                      </div>
                      <p>インストール先の切り替え・旧版退避は保存してホームに戻ってから実行できます。</p>
                      {projectSave.savedNotice && (
                        <p className="air-upd-save-ok" role="status">{projectSave.savedNotice}</p>
                      )}
                      {projectSave.saveError && (
                        <p className="air-upd-save-err" role="alert">{projectSave.saveError}</p>
                      )}
                    </div>
                    <div className="air-upd-save-actions">
                      <button
                        type="button"
                        className="air-upd-btn-secondary"
                        disabled={isBusy || projectSave.loading}
                        onClick={() => void saveCurrentProject()}
                      >
                        {projectSave.saving ? '保存中…' : '今すぐ保存'}
                      </button>
                      <button
                        type="button"
                        className="air-upd-btn-ghost"
                        disabled={isBusy}
                        onClick={() => void returnToHome()}
                      >
                        ホームへ戻る
                      </button>
                    </div>
                  </div>
                )}

                {outside && (
                  <div className="air-upd-callout">
                    <div>
                      <strong>標準インストール先以外から起動中</strong>
                      <p>
                        標準のインストール先は <code>{location.canonical}</code> です。
                        {!location.installed && ' PKG からインストールしてください。'}
                      </p>
                    </div>
                    {location.installed && (
                      <button
                        type="button"
                        className="air-upd-btn-secondary"
                        disabled={isBusy}
                        onClick={() => void run('canonical')}
                      >
                        インストール済みの AIR-eda を開く
                      </button>
                    )}
                  </div>
                )}

                {!!location?.old.length && (
                  <div className="air-upd-callout">
                    <div>
                      <strong>旧版アプリを整理できます</strong>
                      <p>退避後の起動先は <code>{location.canonical}</code> に統一されます。</p>
                      <ul className="air-upd-old-list">
                        {location.old.map((p) => <li key={p}>{p}</li>)}
                      </ul>
                    </div>
                    <button
                      type="button"
                      className="air-upd-btn-secondary"
                      disabled={isBusy}
                      onClick={() => void run('migrate')}
                    >
                      旧版を退避して起動先を統一
                    </button>
                  </div>
                )}

                <div className="air-upd-meta">
                  <div className="air-upd-channel-row">
                    <span className="air-upd-meta-label" id="air-upd-channel-label">更新チャンネル</span>
                    <div className="air-upd-segmented" role="group" aria-labelledby="air-upd-channel-label">
                      <button
                        type="button"
                        className={state.channel === 'stable' ? 'is-active' : undefined}
                        aria-pressed={state.channel === 'stable'}
                        disabled={isBusy}
                        onClick={() => { if (state.channel !== 'stable') void run('stable'); }}
                      >
                        安定版
                      </button>
                      <button
                        type="button"
                        className={state.channel === 'preview' ? 'is-active' : undefined}
                        aria-pressed={state.channel === 'preview'}
                        disabled={isBusy}
                        onClick={() => { if (state.channel !== 'preview') void run('preview'); }}
                      >
                        プレビュー版を含む
                      </button>
                    </div>
                  </div>

                  <details className="air-upd-details">
                    <summary>実行ファイルと環境情報</summary>
                    <p className="air-upd-path">{state.running}</p>
                  </details>
                </div>
              </>
            )}

            {errorMessage && (
              <div className="air-upd-alert" role="alert">
                <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <circle cx="8" cy="8" r="6.5" stroke="currentColor" strokeWidth="1.4" />
                  <path d="M8 4.8v3.7M8 11.2h.01" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
                </svg>
                <span>{errorMessage}</span>
              </div>
            )}
          </div>
        </WorkspaceDialog>
      )}
    </>
  );
}
