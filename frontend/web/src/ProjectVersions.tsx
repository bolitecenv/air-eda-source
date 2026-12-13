import { useCallback, useEffect, useState } from 'react';
import { useText } from './common/language';
import { apiError, downloadProject } from './common/projectTransfer';
import { WorkspaceIcon } from './project/WorkspaceIcon';
import { buildVersionGraph, type VersionSummary } from './versionGraph';
import './styles/project-versions.css';

type History = { versions: VersionSummary[]; current_hash: string | null; has_changes: boolean; snapshot_error: string | null };
type Diff = { from: number; to: number | null; current_hash: string; files: Array<{ path: string; kind: string; before: string | null; after: string | null }> };

function isLocalRuntime(): boolean {
  const hasDesktopBridge = typeof window !== 'undefined'
    && Boolean((window as Window & { airDesktop?: unknown }).airDesktop);
  return hasDesktopBridge || import.meta.env.MODE === 'oss';
}

function diffKindLabel(kind: string, uiText: (ja: string, en: string) => string): string {
  switch (kind) {
    case 'added':
      return uiText('追加', 'added');
    case 'removed':
    case 'deleted':
      return uiText('削除', 'removed');
    case 'modified':
    case 'changed':
      return uiText('変更', 'modified');
    default:
      return kind;
  }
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
  const [selectedVersion, setSelectedVersion] = useState<number | null>(null);
  const [from, setFrom] = useState('');
  const [to, setTo] = useState('working');
  const [diff, setDiff] = useState<Diff | null>(null);
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}`;

  const load = useCallback(async () => {
    const response = await fetch(`${base}/versions`);
    if (!response.ok) throw await apiError(response);
    const nextHistory = await response.json() as History;
    setHistory(nextHistory);
    return nextHistory;
  }, [base]);

  useEffect(() => {
    let active = true;
    void load().catch((e: Error) => { if (active) setError(e.message); });
    return () => { active = false; };
  }, [load]);

  const versions = history?.versions ?? [];

  useEffect(() => {
    if (versions.length === 0) {
      if (selectedVersion !== null) setSelectedVersion(null);
      return;
    }
    if (selectedVersion === null || !versions.some((v) => v.version === selectedVersion)) {
      setSelectedVersion(versions[0].version);
    }
  }, [versions, selectedVersion]);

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
    const updated = await load();
    if (updated.versions.length > 0) {
      setSelectedVersion(updated.versions[0].version);
    }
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

  const selected = versions.find((v) => v.version === selectedVersion) ?? versions[0] ?? null;
  const showWorkingNode = !readOnly || Boolean(history?.has_changes);
  const graphRows = buildVersionGraph(versions, showWorkingNode, Boolean(history?.has_changes));
  const locale = uiText('ja-JP', 'en');
  const statusTone = !history
    ? 'is-empty'
    : versions.length === 0
      ? 'is-empty'
      : history.has_changes
        ? 'is-dirty'
        : 'is-clean';

  return (
    <section className="panel project-versions" aria-labelledby="project-versions-title">
      <header className="version-header">
        <div className="version-heading-copy">
          <h2 id="project-versions-title">{uiText('保存版', 'Versions')}</h2>
          <p className="hint">
            {uiText(
              '設計と使用部品の定義を節目として保存します。共有ライブラリーの変更は保存済みの版に反映されません。',
              'Save design milestones along with their part definitions. Later library edits do not alter saved versions.',
            )}
          </p>
        </div>
        <div className={`version-status-pill ${statusTone}`}>
          <span className="version-status-dot" aria-hidden="true" />
          <span>
            {!history
              ? uiText('読み込み中…', 'Loading…')
              : versions.length === 0
                ? uiText('保存版なし', 'No versions')
                : history.has_changes
                  ? uiText('未保存の変更あり', 'Uncommitted changes')
                  : uiText(`最新と一致 · v${versions[0].version}`, `Up to date · v${versions[0].version}`)}
          </span>
        </div>
      </header>

      {error ? <p role="alert" className="version-banner version-banner-error">{error}</p> : null}
      {history?.snapshot_error ? (
        <p role="alert" className="version-banner version-banner-error">
          {uiText(`保存に必要な定義を確認してください: ${history.snapshot_error}`, `Check part definitions before saving: ${history.snapshot_error}`)}
        </p>
      ) : null}
      {notice ? <p role="status" className="version-banner version-banner-notice">{notice}</p> : null}

      <div className="version-flow-layout">
        <div className="version-graph-pane">
          <div className="version-pane-header">
            <span className="version-pane-title">{uiText('コミット履歴', 'Version graph')}</span>
            <span className="version-count-pill">{versions.length}</span>
          </div>

          <ol className="version-graph-list">
            {showWorkingNode ? (
              <li className="version-graph-row version-graph-row-working">
                <div className="version-graph-lane" aria-hidden="true">
                  {versions.length > 0 ? <span className="version-graph-line-below is-dashed" /> : null}
                  <span className={`version-node-dot is-working ${history?.has_changes ? 'is-dirty' : 'is-clean'}`} />
                </div>
                <div className={`version-working-card ${history?.has_changes ? 'is-dirty' : 'is-clean'}`}>
                  <div className="version-working-head">
                    <span className={`version-working-badge ${history?.has_changes ? 'is-dirty' : 'is-clean'}`}>
                      {uiText('現在の作業', 'WIP')}
                    </span>
                    <span className="version-working-caption">
                      {!history
                        ? uiText('作業ツリーを確認中…', 'Checking working tree…')
                        : history.has_changes
                          ? uiText('最新の保存版から変更があります', 'Changes since last version')
                          : versions.length > 0
                            ? uiText('最新の保存版と一致しています', 'Clean working tree')
                            : uiText('最初の節目を保存できます', 'Ready for initial version')}
                    </span>
                    {history?.current_hash ? (
                      <code className="version-hash-pill">{history.current_hash.slice(0, 8)}</code>
                    ) : null}
                  </div>
                  {!readOnly ? (
                    <form className="version-save-inline" onSubmit={(e) => { e.preventDefault(); void run(save); }}>
                      <input
                        aria-label={uiText('保存コメント', 'Version note')}
                        value={message}
                        maxLength={600}
                        onChange={(e) => setMessage(e.target.value)}
                        placeholder={uiText('例: 電源回路の配線完了', 'e.g. Completed power routing')}
                      />
                      <button
                        type="submit"
                        className="version-btn version-btn-primary"
                        disabled={readOnly || busy || !history?.current_hash || !message.trim()}
                      >
                        {uiText('保存版を作成', 'Save version')}
                      </button>
                    </form>
                  ) : null}
                </div>
              </li>
            ) : null}

            {history && versions.length === 0 ? (
              <li className="version-empty-row">
                <div className="version-empty-card">
                  {uiText(
                    'まだ保存版はありません。区切りがついたタイミングで上の欄から保存できます。',
                    'No versions saved yet. Save a milestone whenever your design reaches a good checkpoint.',
                  )}
                </div>
              </li>
            ) : null}

            {graphRows.map((row) => {
              const v = row.version;
              const isSelected = selected?.version === v.version;
              return (
                <li key={v.version} className={`version-graph-row ${isSelected ? 'is-selected' : ''}`}>
                  <div className="version-graph-lane" aria-hidden="true">
                    {row.hasLineAbove ? (
                      <span className={`version-graph-line-above ${row.lineAboveDashed ? 'is-dashed' : ''}`} />
                    ) : null}
                    {row.hasLineBelow ? <span className="version-graph-line-below" /> : null}
                    <span
                      className={[
                        'version-node-dot',
                        row.isHead ? 'is-head' : '',
                        row.isRoot ? 'is-root' : '',
                        isSelected ? 'is-selected' : '',
                      ].filter(Boolean).join(' ')}
                    />
                  </div>
                  <button
                    type="button"
                    className={`version-node-card ${isSelected ? 'is-selected' : ''}`}
                    aria-pressed={isSelected}
                    onClick={() => setSelectedVersion(v.version)}
                  >
                    <div className="version-node-top">
                      <div className="version-node-badges">
                        <span className={`version-badge ${row.isHead ? 'is-head' : ''}`}>v{v.version}</span>
                        {row.isHead ? <span className="version-head-pill">HEAD</span> : null}
                        {row.nonLinearParent !== null ? (
                          <span className="version-parent-pill">← v{row.nonLinearParent}</span>
                        ) : null}
                      </div>
                      <div className="version-node-meta">
                        <code className="version-hash-pill">{v.content_hash.slice(0, 8)}</code>
                        <time dateTime={new Date(v.created_at * 1000).toISOString()}>
                          {new Date(v.created_at * 1000).toLocaleString(locale)}
                        </time>
                      </div>
                    </div>
                    <p className="version-node-message">{v.message}</p>
                  </button>
                </li>
              );
            })}
          </ol>
        </div>

        <aside className="version-inspector-pane" aria-label={uiText('バージョンの詳細', 'Version inspector')}>
          {selected ? (
            <section className="version-card version-detail-card">
              <div className="version-detail-top">
                <div className="version-node-badges">
                  <span className={`version-badge ${selected.version === versions[0]?.version ? 'is-head' : ''}`}>
                    v{selected.version}
                  </span>
                  {selected.version === versions[0]?.version ? <span className="version-head-pill">HEAD</span> : null}
                  <code className="version-hash-pill">{selected.content_hash.slice(0, 12)}</code>
                </div>
                <time className="version-detail-time" dateTime={new Date(selected.created_at * 1000).toISOString()}>
                  {new Date(selected.created_at * 1000).toLocaleString(locale)}
                </time>
              </div>
              <h3 className="version-detail-message">{selected.message}</h3>
              {selected.parent !== null ? (
                <div className="version-detail-parent">
                  <button
                    type="button"
                    className="version-parent-link"
                    onClick={() => setSelectedVersion(selected.parent)}
                  >
                    {uiText(`親版: v${selected.parent}`, `Parent: v${selected.parent}`)}
                  </button>
                </div>
              ) : null}
              <div className="version-detail-actions">
                <button
                  type="button"
                  className="version-btn"
                  disabled={busy}
                  onClick={() => void run(() => loadDiff(String(selected.version), 'working'))}
                >
                  {uiText('現在と比較', 'Compare with current')}
                </button>
                {selected.parent !== null ? (
                  <button
                    type="button"
                    className="version-btn"
                    disabled={busy}
                    onClick={() => void run(() => loadDiff(String(selected.parent), String(selected.version)))}
                  >
                    {uiText(`v${selected.parent} と比較`, `Diff vs v${selected.parent}`)}
                  </button>
                ) : null}
                <button
                  type="button"
                  className="version-btn"
                  disabled={busy}
                  aria-label={localApp
                    ? uiText(`v${selected.version} を ZIP に書き出す`, `Export v${selected.version} as ZIP`)
                    : uiText(`v${selected.version} をダウンロード`, `Download v${selected.version} ZIP`)}
                  onClick={() => void run(() => exportArchive(selected.version))}
                >
                  {localApp ? uiText('ZIP 書き出し', 'Export ZIP') : 'ZIP'}
                </button>
              </div>
            </section>
          ) : null}

          {diff ? (
            <section className="version-card version-diff">
              <div className="version-diff-header">
                <div className="version-diff-title">
                  <h3>
                    v{diff.from} → {diff.to === null ? uiText('現在の作業', 'Current work') : `v${diff.to}`}
                  </h3>
                  <span className="version-count-pill">
                    {diff.files.length} {uiText('ファイル変更', 'Changed files')}
                  </span>
                </div>
                <button type="button" className="version-btn" onClick={() => setDiff(null)}>
                  {uiText('閉じる', 'Close')}
                </button>
              </div>
              {diff.files.length === 0 ? (
                <p className="hint">{uiText('差分はありません。', 'No differences found.')}</p>
              ) : (
                <div className="version-diff-files">
                  {diff.files.map((f) => (
                    <details key={f.path}>
                      <summary>
                        <span className={`version-diff-kind is-${f.kind}`}>{diffKindLabel(f.kind, uiText)}</span>
                        <span className="version-diff-path">{f.path}</span>
                      </summary>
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
                  ))}
                </div>
              )}
              {!readOnly && diff.to === null ? (
                <div className="version-restore">
                  <p>
                    {uiText(
                      `v${diff.from} を復元すると、現在の未保存の作業も自動で一版保存し、復元結果を新しい保存版として残します。`,
                      `Restoring v${diff.from} automatically saves your current unsaved work first and records the restored state as a new version.`,
                    )}
                  </p>
                  <button type="button" className="version-btn" disabled={busy} onClick={() => void run(restore)}>
                    {uiText(`v${diff.from} を復元して新しい版にする`, `Restore v${diff.from} as new version`)}
                  </button>
                </div>
              ) : null}
            </section>
          ) : null}

          {versions.length >= 2 ? (
            <section className="version-card">
              <details className="version-compare-details">
                <summary>{uiText('保存版どうしを比較', 'Compare two saved versions')}</summary>
                <div className="version-compare">
                  <label>
                    <span>{uiText('比較元', 'Compare from')}</span>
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
                    <span>{uiText('比較先', 'Compare to')}</span>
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
                    className="version-btn"
                    disabled={busy || !from}
                    onClick={() => void run(() => loadDiff(from, to))}
                  >
                    {uiText('差分を見る', 'View changes')}
                  </button>
                </div>
              </details>
            </section>
          ) : null}

          <section className="version-card version-archive-section">
            <h3>{localApp ? uiText('外部へ書き出し（ZIP）', 'Export archive (ZIP)') : uiText('プロジェクトのダウンロード', 'Download project')}</h3>
            <div className="version-archive-actions">
              <button
                type="button"
                className="version-btn"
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
          </section>
        </aside>
      </div>
    </section>
  );
}
