import { useText } from './common/language';
import { useCallback, useEffect, useState } from 'react';
import { apiError, downloadProject } from './common/projectTransfer';
import { WorkspaceIcon } from './project/WorkspaceIcon';
import './styles/project-versions.css';

type Version = { version: number; parent: number | null; created_at: number; message: string; content_hash: string };
type History = { versions: Version[]; current_hash: string | null; has_changes: boolean; snapshot_error: string | null };
type Diff = { from: number; to: number | null; current_hash: string; files: Array<{ path: string; kind: string; before: string | null; after: string | null }> };

function isLocalRuntime(): boolean {
  const hasDesktopBridge = typeof window !== 'undefined'
    && Boolean((window as Window & { airDesktop?: unknown }).airDesktop);
  return hasDesktopBridge || import.meta.env.MODE === 'oss';
}

export function ProjectVersions({ projectId, readOnly = false }: { projectId: string; readOnly?: boolean }) {
  const uiText = useText();
  const localApp = isLocalRuntime();
  const [history, setHistory] = useState<History | null>(null);
  const [message, setMessage] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [includeHistory, setIncludeHistory] = useState(false);
  const [from, setFrom] = useState('');
  const [to, setTo] = useState('working');
  const [diff, setDiff] = useState<Diff | null>(null);
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}`;

  const load = useCallback(async () => {
    const response = await fetch(`${base}/versions`);
    if (!response.ok) throw await apiError(response);
    setHistory(await response.json() as History);
  }, [base]);

  useEffect(() => {
    let active = true;
    void load().catch((e: Error) => { if (active) setError(e.message); });
    return () => { active = false; };
  }, [load]);

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError('');
    setNotice('');
    try {
      await action();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function save() {
    const response = await fetch(`${base}/versions`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ message, expected_hash: history?.current_hash }),
    });
    if (!response.ok) {
      await load();
      throw await apiError(response);
    }
    setMessage('');
    setDiff(null);
    await load();
    setNotice(uiText('保存版を作成しました。', 'Saved a new version.'));
  }

  async function loadDiff(fromVersion: string, toVersion: string) {
    const query = toVersion === 'working' ? '' : `?to=${toVersion}`;
    const response = await fetch(`${base}/versions/${fromVersion}/diff${query}`);
    if (!response.ok) throw await apiError(response);
    setFrom(fromVersion);
    setTo(toVersion);
    setDiff(await response.json() as Diff);
  }

  async function restore() {
    if (!diff || diff.to !== null) return;
    const response = await fetch(`${base}/versions/${diff.from}/restore`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ expected_hash: diff.current_hash }),
    });
    if (!response.ok) {
      setDiff(null);
      await load();
      throw await apiError(response);
    }
    // All editor caches (including pinned symbols/footprints) must adopt the restored version.
    window.location.reload();
  }

  async function exportArchive(version?: number) {
    const result = await downloadProject(projectId, version, version === undefined ? includeHistory : false);
    if (!result.saved) return;
    if (localApp) {
      setNotice(result.path
        ? uiText(`ZIP を書き出しました: ${result.path}`, `Exported ZIP: ${result.path}`)
        : uiText('ZIP を書き出しました。', 'Exported ZIP.'));
    }
  }

  const versions = history?.versions ?? [];

  return (
    <section className="panel project-versions" aria-labelledby="project-versions-title">
      <div className="version-heading">
        <div>
          <h2 id="project-versions-title">{uiText('保存版', 'Versions')}</h2>
          <p className="hint">
            {uiText(
              '設計と使用部品の定義を節目として保存します。共有ライブラリーの変更は保存済みの版に反映されません。',
              'Save design milestones along with their part definitions. Later library edits do not alter saved versions.',
            )}
          </p>
        </div>
      </div>

      {error ? <p role="alert" className="version-error">{error}</p> : null}
      {history?.snapshot_error ? (
        <p role="alert" className="version-error">
          {uiText(`保存に必要な定義を確認してください: ${history.snapshot_error}`, `Check part definitions before saving: ${history.snapshot_error}`)}
        </p>
      ) : null}
      {notice ? <p role="status" className="version-notice">{notice}</p> : null}

      {!readOnly ? (
        <form className="version-save" onSubmit={(e) => { e.preventDefault(); void run(save); }}>
          <label>
            {uiText('保存コメント', 'Version note')}
            <input
              value={message}
              maxLength={600}
              onChange={(e) => setMessage(e.target.value)}
              placeholder={uiText('例: 電源回路の配線完了', 'e.g. Completed power routing')}
            />
          </label>
          <button
            type="submit"
            className="version-primary-btn"
            disabled={readOnly || busy || !history?.current_hash || !message.trim()}
          >
            {uiText('保存版を作成', 'Save version')}
          </button>
        </form>
      ) : null}

      <p className={`version-status ${history?.has_changes ? 'is-dirty' : 'is-clean'}`}>
        {!history
          ? uiText('履歴を読み込み中…', 'Loading versions…')
          : versions.length === 0
            ? uiText('まだ保存版はありません。区切りがついたタイミングで保存できます。', 'No versions saved yet. Save a milestone whenever your design reaches a good checkpoint.')
            : history.has_changes
              ? uiText('最新の保存版から変更があります。', 'There are changes since the latest saved version.')
              : uiText('現在の内容は最新の保存版と一致しています。', 'Current work matches the latest saved version.')}
      </p>

      {versions.length > 0 ? (
        <div className="version-history-section">
          <ol className="version-list">
            {versions.map((v) => (
              <li key={v.version} className={diff?.from === v.version && diff.to === null ? 'is-selected' : undefined}>
                <div className="version-item-meta">
                  <strong>v{v.version} · {v.message}</strong>
                  <span>{new Date(v.created_at * 1000).toLocaleString(uiText('ja-JP', 'en'))} · {v.content_hash.slice(0, 12)}</span>
                </div>
                <div className="version-item-actions">
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void run(() => loadDiff(String(v.version), 'working'))}
                  >
                    {uiText('現在と比較', 'Compare')}
                  </button>
                  <button
                    type="button"
                    disabled={busy}
                    aria-label={localApp
                      ? uiText(`v${v.version} を ZIP に書き出す`, `Export v${v.version} as ZIP`)
                      : uiText(`v${v.version} をダウンロード`, `Download v${v.version} ZIP`)}
                    onClick={() => void run(() => exportArchive(v.version))}
                  >
                    {localApp ? uiText('ZIP 書き出し', 'Export ZIP') : 'ZIP'}
                  </button>
                </div>
              </li>
            ))}
          </ol>

          {versions.length >= 2 ? (
            <details className="version-compare-details">
              <summary>{uiText('保存版どうしを比較', 'Compare two saved versions')}</summary>
              <div className="version-compare">
                <label>
                  {uiText('比較元', 'Compare from')}
                  <select
                    aria-label={uiText('比較元', 'Compare from')}
                    value={from}
                    onChange={(e) => { setFrom(e.target.value); setDiff(null); }}
                  >
                    <option value="">{uiText('バージョンを選択', 'Select a version')}</option>
                    {versions.map((v) => (
                      <option key={v.version} value={v.version}>v{v.version} · {v.message}</option>
                    ))}
                  </select>
                </label>
                <label>
                  {uiText('比較先', 'Compare to')}
                  <select
                    aria-label={uiText('比較先', 'Compare to')}
                    value={to}
                    onChange={(e) => { setTo(e.target.value); setDiff(null); }}
                  >
                    <option value="working">{uiText('現在の作業', 'Current work')}</option>
                    {versions.map((v) => (
                      <option key={v.version} value={v.version}>v{v.version} · {v.message}</option>
                    ))}
                  </select>
                </label>
                <button
                  type="button"
                  disabled={busy || !from}
                  onClick={() => void run(() => loadDiff(from, to))}
                >
                  {uiText('差分を見る', 'View changes')}
                </button>
              </div>
            </details>
          ) : null}
        </div>
      ) : null}

      {diff ? (
        <div className="version-diff">
          <div className="version-diff-header">
            <h3>
              v{diff.from} → {diff.to === null ? uiText('現在の作業', 'Current work') : `v${diff.to}`} · {diff.files.length} {uiText('ファイル変更', 'Changed files')}
            </h3>
            <button type="button" onClick={() => setDiff(null)}>{uiText('閉じる', 'Close')}</button>
          </div>
          {diff.files.length === 0 ? (
            <p className="hint">{uiText('差分はありません。', 'No differences found.')}</p>
          ) : (
            diff.files.map((f) => (
              <details key={f.path}>
                <summary>{f.kind} · {f.path}</summary>
                <div className="version-diff-columns">
                  <div>
                    <h4>{uiText('比較元', 'Base version')}</h4>
                    <pre>{f.before ?? uiText('（なし）', '(none)')}</pre>
                  </div>
                  <div>
                    <h4>{uiText('比較先', 'Target')}</h4>
                    <pre>{f.after ?? uiText('（なし）', '(none)')}</pre>
                  </div>
                </div>
              </details>
            ))
          )}
          {!readOnly && diff.to === null ? (
            <div className="version-restore">
              <p>
                {uiText(
                  `v${diff.from} を復元すると、現在の未保存の作業も自動で一版保存し、復元結果を新しい保存版として残します。`,
                  `Restoring v${diff.from} automatically saves your current unsaved work first and records the restored state as a new version.`,
                )}
              </p>
              <button type="button" disabled={busy} onClick={() => void run(restore)}>
                {uiText(`v${diff.from} を復元して新しい版にする`, `Restore v${diff.from} as new version`)}
              </button>
            </div>
          ) : null}
        </div>
      ) : null}

      <div className="version-archive-section">
        <h3>{localApp ? uiText('外部へ書き出し（ZIP）', 'Export archive (ZIP)') : uiText('プロジェクトのダウンロード', 'Download project')}</h3>
        <div className="version-archive-actions">
          <button
            type="button"
            disabled={busy || !history?.current_hash}
            onClick={() => void run(() => exportArchive())}
          >
            <WorkspaceIcon name={localApp ? 'upload' : 'download'} size={15} />
            <span>
              {localApp
                ? uiText('現在のプロジェクトを ZIP に書き出す', 'Export current project as ZIP')
                : uiText('現在のプロジェクトをダウンロード (ZIP)', 'Download current project (ZIP)')}
            </span>
          </button>
          <label className="version-archive-option">
            <input
              type="checkbox"
              checked={includeHistory}
              onChange={(e) => setIncludeHistory(e.target.checked)}
            />
            <span>{uiText('全バージョン履歴を同梱', 'Include full version history')}</span>
          </label>
        </div>
        <p className="hint">
          {localApp
            ? uiText(
              'Git 管理や他環境への受け渡し用に ZIP ファイルへ書き出します。3Dモデルと出典資料の実ファイルは含まず、参照情報を保存します。',
              'Exports a ZIP archive for Git management or sharing with another environment. References to 3D models and source documents are included.',
            )
            : uiText(
              'PC アプリへの取り込みや Git 管理に使える ZIP をダウンロードします。3Dモデルと出典資料の実ファイルは含まず、参照情報を保存します。',
              'Downloads a ZIP archive for the desktop app or Git. References to 3D models and source documents are included.',
            )}
        </p>
      </div>
    </section>
  );
}
