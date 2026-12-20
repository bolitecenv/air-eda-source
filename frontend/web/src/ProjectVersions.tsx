import { type TextLookup } from './common/catalog';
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

function diffKindLabel(kind: string, uiText: TextLookup): string {
  switch (kind) {
    case 'added':
      return uiText('ui.added');
    case 'removed':
    case 'deleted':
      return uiText('ui.removed');
    case 'modified':
    case 'changed':
      return uiText('ui.modified');
    default:
      return kind;
  }
}

export function ProjectVersions({
  projectId,
  readOnly = false,
  guest = false,
  onRequireAuth,
}: {
  projectId: string;
  readOnly?: boolean;
  guest?: boolean;
  onRequireAuth?: (opts?: { reason?: string; next?: string }) => void;
}) {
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
    setNotice(uiText('ui.saved_a_new_version'));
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
    if (guest && onRequireAuth) {
      onRequireAuth({ reason: uiText('ui.sign_in_to_export') });
      return;
    }
    const result = await downloadProject(projectId, version, version === undefined ? includeHistory : false);
    if (!result.saved) return;
    if (localApp) {
      setNotice(result.path
        ? uiText('ui.exported_zip_0', result.path)
        : uiText('ui.exported_zip'));
    }
  }

  const selected = versions.find((v) => v.version === selectedVersion) ?? versions[0] ?? null;
  const showWorkingNode = !readOnly || Boolean(history?.has_changes);
  const graphRows = buildVersionGraph(versions, showWorkingNode, Boolean(history?.has_changes));
  const locale = uiText('ui.en_2');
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
          <h2 id="project-versions-title">{uiText('ui.versions')}</h2>
          <p className="hint">
            {uiText('ui.save_design_milestones_along_with_their_part')}
          </p>
        </div>
        <div className={`version-status-pill ${statusTone}`}>
          <span className="version-status-dot" aria-hidden="true" />
          <span>
            {!history
              ? uiText('ui.loading')
              : versions.length === 0
                ? uiText('ui.no_versions')
                : history.has_changes
                  ? uiText('ui.uncommitted_changes')
                  : uiText('ui.up_to_date_v_0', versions[0].version)}
          </span>
        </div>
      </header>

      {error ? <p role="alert" className="version-banner version-banner-error">{error}</p> : null}
      {history?.snapshot_error ? (
        <p role="alert" className="version-banner version-banner-error">
          {uiText('ui.check_part_definitions_before_saving_0', history.snapshot_error)}
        </p>
      ) : null}
      {notice ? <p role="status" className="version-banner version-banner-notice">{notice}</p> : null}

      <div className="version-flow-layout">
        <div className="version-graph-pane">
          <div className="version-pane-header">
            <span className="version-pane-title">{uiText('ui.version_graph')}</span>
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
                      {uiText('ui.wip')}
                    </span>
                    <span className="version-working-caption">
                      {!history
                        ? uiText('ui.checking_working_tree')
                        : history.has_changes
                          ? uiText('ui.changes_since_last_version')
                          : versions.length > 0
                            ? uiText('ui.clean_working_tree')
                            : uiText('ui.ready_for_initial_version')}
                    </span>
                    {history?.current_hash ? (
                      <code className="version-hash-pill">{history.current_hash.slice(0, 8)}</code>
                    ) : null}
                  </div>
                  {!readOnly ? (
                    <form className="version-save-inline" onSubmit={(e) => { e.preventDefault(); void run(save); }}>
                      <input
                        aria-label={uiText('ui.version_note')}
                        value={message}
                        maxLength={600}
                        onChange={(e) => setMessage(e.target.value)}
                        placeholder={uiText('ui.e_g_completed_power_routing')}
                      />
                      <button
                        type="submit"
                        className="version-btn version-btn-primary"
                        disabled={readOnly || busy || !history?.current_hash || !message.trim()}
                      >
                        {uiText('ui.save_version')}
                      </button>
                    </form>
                  ) : null}
                </div>
              </li>
            ) : null}

            {history && versions.length === 0 ? (
              <li className="version-empty-row">
                <div className="version-empty-card">
                  {uiText('ui.no_versions_saved_yet_save_a_milestone')}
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

        <aside className="version-inspector-pane" aria-label={uiText('ui.version_inspector')}>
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
                    {uiText('ui.parent_v_0', selected.parent)}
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
                  {uiText('ui.compare_with_current')}
                </button>
                {selected.parent !== null ? (
                  <button
                    type="button"
                    className="version-btn"
                    disabled={busy}
                    onClick={() => void run(() => loadDiff(String(selected.parent), String(selected.version)))}
                  >
                    {uiText('ui.diff_vs_v_0', selected.parent)}
                  </button>
                ) : null}
                <button
                  type="button"
                  className="version-btn"
                  disabled={busy}
                  aria-label={localApp
                    ? uiText('ui.export_v_0_as_zip', selected.version)
                    : uiText('ui.download_v_0_zip', selected.version)}
                  onClick={() => void run(() => exportArchive(selected.version))}
                >
                  {localApp ? uiText('ui.export_zip') : 'ZIP'}
                </button>
              </div>
            </section>
          ) : null}

          {diff ? (
            <section className="version-card version-diff">
              <div className="version-diff-header">
                <div className="version-diff-title">
                  <h3>
                    v{diff.from} → {diff.to === null ? uiText('ui.current_work') : `v${diff.to}`}
                  </h3>
                  <span className="version-count-pill">
                    {diff.files.length} {uiText('ui.changed_files')}
                  </span>
                </div>
                <button type="button" className="version-btn" onClick={() => setDiff(null)}>
                  {uiText('ui.close')}
                </button>
              </div>
              {diff.files.length === 0 ? (
                <p className="hint">{uiText('ui.no_differences_found')}</p>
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
                          <h4>{uiText('ui.base_version')}</h4>
                          <pre>{f.before ?? uiText('ui.none')}</pre>
                        </div>
                        <div>
                          <h4>{uiText('ui.target')}</h4>
                          <pre>{f.after ?? uiText('ui.none')}</pre>
                        </div>
                      </div>
                    </details>
                  ))}
                </div>
              )}
              {!readOnly && diff.to === null ? (
                <div className="version-restore">
                  <p>
                    {uiText('ui.restoring_v_0_automatically_saves_your_current', diff.from)}
                  </p>
                  <button type="button" className="version-btn" disabled={busy} onClick={() => void run(restore)}>
                    {uiText('ui.restore_v_0_as_new_version', diff.from)}
                  </button>
                </div>
              ) : null}
            </section>
          ) : null}

          {versions.length >= 2 ? (
            <section className="version-card">
              <details className="version-compare-details">
                <summary>{uiText('ui.compare_two_saved_versions')}</summary>
                <div className="version-compare">
                  <label>
                    <span>{uiText('ui.compare_from')}</span>
                    <select
                      aria-label={uiText('ui.compare_from')}
                      value={from}
                      onChange={(e) => { setFrom(e.target.value); setDiff(null); }}
                    >
                      <option value="">{uiText('ui.select_a_version')}</option>
                      {versions.map((v) => (
                        <option key={v.version} value={v.version}>v{v.version} · {v.message}</option>
                      ))}
                    </select>
                  </label>
                  <label>
                    <span>{uiText('ui.compare_to')}</span>
                    <select
                      aria-label={uiText('ui.compare_to')}
                      value={to}
                      onChange={(e) => { setTo(e.target.value); setDiff(null); }}
                    >
                      <option value="working">{uiText('ui.current_work')}</option>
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
                    {uiText('ui.view_changes')}
                  </button>
                </div>
              </details>
            </section>
          ) : null}

          <section className="version-card version-archive-section">
            <h3>{localApp ? uiText('ui.export_archive_zip') : uiText('ui.download_project')}</h3>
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
                    ? uiText('ui.export_current_project_as_zip')
                    : uiText('ui.download_current_project_zip')}
                </span>
              </button>
              <label className="version-archive-option">
                <input
                  type="checkbox"
                  checked={includeHistory}
                  onChange={(e) => setIncludeHistory(e.target.checked)}
                />
                <span>{uiText('ui.include_full_version_history')}</span>
              </label>
            </div>
            <p className="hint">
              {localApp
                ? uiText('ui.exports_a_zip_archive_for_git_management')
                : uiText('ui.downloads_a_zip_archive_for_the_desktop')}
            </p>
          </section>
        </aside>
      </div>
    </section>
  );
}
