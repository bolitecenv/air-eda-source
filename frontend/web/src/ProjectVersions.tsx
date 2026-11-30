import { useCallback, useEffect, useState } from 'react';
import { apiError, downloadProject } from './common/projectTransfer';
import './styles/project-versions.css';

type Version = { version: number; parent: number | null; created_at: number; message: string; content_hash: string };
type History = { versions: Version[]; current_hash: string | null; has_changes: boolean; snapshot_error: string | null };
type Diff = { from: number; to: number | null; current_hash: string; files: Array<{ path: string; kind: string; before: string | null; after: string | null }> };

type WorkingCopy = { project_id: string; source_project_id: string; base_version: number; base_hash: string; applied_version: number | null; applied_review?: { applied_at: number; source_version: Version; copy_version: Version; source_hash: string; copy_hash: string; acknowledge_issues: boolean; validation: { source: Checks; candidate: Checks } } | null };
type CopyList = { working_copy: WorkingCopy | null; copies: WorkingCopy[]; applications: Array<NonNullable<WorkingCopy['applied_review']> & { working_copy_id: string }> };
type Issue = { code: string; message: string; severity: string; hint?: string };
type Checks = Record<'validation' | 'board_design_check' | 'signal_integrity', { issues: Issue[]; pairs?: unknown[] }>;
type CopyReview = { review_token: string; working_copy: WorkingCopy; source_hash: string; copy_hash: string; can_apply: boolean; conflict: string | null; files: Diff['files']; validation: { source: Checks; candidate: Checks }; requires_issue_acknowledgement: boolean };
const checkNames = { validation: 'ERC / DRC', board_design_check: '基板設計チェック', signal_integrity: '差動信号・実接続チェック' } as const;

export function ProjectVersions({ projectId, readOnly = false }: { projectId: string; readOnly?: boolean }) {
  const [history, setHistory] = useState<History | null>(null);
  const [message, setMessage] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [includeHistory, setIncludeHistory] = useState(false);
  const [from, setFrom] = useState('');
  const [to, setTo] = useState('working');
  const [diff, setDiff] = useState<Diff | null>(null);
  const [copies, setCopies] = useState<CopyList>({ working_copy: null, copies: [], applications: [] });
  const [copyId, setCopyId] = useState('');
  const [copyBase, setCopyBase] = useState('');
  const [copyReview, setCopyReview] = useState<CopyReview | null>(null);
  const [acknowledgeIssues, setAcknowledgeIssues] = useState(false);
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}`;
  const load = useCallback(async () => {
    const response = await fetch(`${base}/versions`);
    if (!response.ok) throw await apiError(response);
    setHistory(await response.json() as History);
    if (readOnly) return;
    const copyResponse = await fetch(`${base}/working-copies`);
    if (!copyResponse.ok) throw await apiError(copyResponse);
    const copyList = await copyResponse.json() as Partial<CopyList>;
    setCopies({ working_copy: copyList.working_copy ?? null, copies: copyList.copies ?? [], applications: copyList.applications ?? [] });
  }, [base, readOnly]);
  useEffect(() => { let active = true; void load().catch((e: Error) => { if (active) setError(e.message); }); return () => { active = false; }; }, [load]);

  async function run(action: () => Promise<void>) {
    setBusy(true); setError(''); setNotice('');
    try { await action(); } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  }
  async function save() {
    const response = await fetch(`${base}/versions`, { method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ message, expected_hash: history?.current_hash }) });
    if (!response.ok) { await load(); throw await apiError(response); }
    setMessage(''); setDiff(null); await load(); setNotice('バージョンを保存しました。');
  }
  async function compare() {
    const query = to === 'working' ? '' : `?to=${to}`;
    const response = await fetch(`${base}/versions/${from}/diff${query}`);
    if (!response.ok) throw await apiError(response);
    setDiff(await response.json() as Diff);
  }
  async function restore() {
    if (!diff || diff.to !== null) return;
    const response = await fetch(`${base}/versions/${diff.from}/restore`, { method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ expected_hash: diff.current_hash }) });
    if (!response.ok) { setDiff(null); await load(); throw await apiError(response); }
    // All editor caches (including pinned symbols/footprints) must adopt the restored version.
    window.location.reload();
  }
  async function createCopy() {
    const response = await fetch(`${base}/versions/${copyBase}/working-copies`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ project_id: copyId.trim() }) });
    if (!response.ok) throw await apiError(response);
    setCopyId(''); await load(); setNotice('作業コピーを作成しました。コピーを開いて編集してください。');
  }
  async function reviewCopy(id: string) {
    setCopyReview(null); setAcknowledgeIssues(false);
    const response = await fetch(`/api/v1/projects/${encodeURIComponent(id)}/working-copy/review`, { method: 'POST' });
    if (!response.ok) throw await apiError(response);
    setCopyReview(await response.json() as CopyReview);
  }
  async function applyCopy() {
    if (!copyReview) return;
    const response = await fetch(`/api/v1/projects/${encodeURIComponent(copyReview.working_copy.project_id)}/working-copy/apply`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ review_token: copyReview.review_token, acknowledge_issues: acknowledgeIssues }) });
    if (!response.ok) { setCopyReview(null); await load(); throw await apiError(response); }
    window.location.href = `${window.location.pathname}?project=${encodeURIComponent(copyReview.working_copy.source_project_id)}&view=versions`;
  }
  return <section className="panel project-versions" aria-labelledby="project-versions-title">
    <div className="version-heading"><h2 id="project-versions-title">バージョンとダウンロード</h2>
      <button type="button" disabled={busy} onClick={() => void run(async () => { setDiff(null); setCopyReview(null); await load(); })}>履歴を更新</button></div>
    <p className="hint">設計と使用部品の定義を一緒に保存します。共有ライブラリーの変更は保存済みの定義に反映されません。</p>
    <div className="actions">
      <button type="button" disabled={busy || !history?.current_hash} onClick={() => void run(() => downloadProject(projectId, undefined, includeHistory))}>現在のプロジェクトをダウンロード</button>
      <label><input type="checkbox" checked={includeHistory} onChange={(e) => setIncludeHistory(e.target.checked)} />全バージョン履歴を同梱</label>
    </div>
    <p className="hint">ZIP を展開すると Git で管理できます。3Dモデルと出典資料の実ファイルは含まず、参照情報を保存します。</p>
    {error ? <p role="alert" className="version-error">{error}</p> : null}
    {history?.snapshot_error ? <p role="alert" className="version-error">保存に必要な定義を確認してください: {history.snapshot_error}</p> : null}
    {notice ? <p role="status">{notice}</p> : null}
    {!readOnly && <form className="version-save" onSubmit={(e) => { e.preventDefault(); void run(save); }}>
      <label>保存コメント<input value={message} maxLength={600} onChange={(e) => setMessage(e.target.value)} placeholder="例: 電源回路の配線完了" /></label>
      <button type="submit" disabled={readOnly || busy || !history?.current_hash || !message.trim()}>バージョンを保存</button>
    </form>}
    <p className="hint">{history ? history.has_changes ? '最新の保存版から変更があります。' : '現在の内容は最新の保存版と一致しています。' : '履歴を読み込み中…'}</p>
    {history?.versions.length ? <>
      <ol className="version-list">{history.versions.map((v) => <li key={v.version}>
        <div><strong>v{v.version} · {v.message}</strong><span>{new Date(v.created_at * 1000).toLocaleString()} · {v.content_hash.slice(0, 12)}</span></div>
        <button type="button" disabled={busy} aria-label={`v${v.version} をダウンロード`} onClick={() => void run(() => downloadProject(projectId, v.version))}>ZIP</button>
        <button type="button" disabled={busy} onClick={() => { setFrom(String(v.version)); setTo('working'); setDiff(null); }}>比較元に選択</button>
      </li>)}</ol>
      <div className="version-compare">
        <label>比較元<select aria-label="比較元" value={from} onChange={(e) => { setFrom(e.target.value); setDiff(null); }}><option value="">バージョンを選択</option>{history.versions.map((v) => <option key={v.version} value={v.version}>v{v.version} · {v.message}</option>)}</select></label>
        <label>比較先<select aria-label="比較先" value={to} onChange={(e) => { setTo(e.target.value); setDiff(null); }}><option value="working">現在の作業</option>{history.versions.map((v) => <option key={v.version} value={v.version}>v{v.version}</option>)}</select></label>
        <button type="button" disabled={busy || !from} onClick={() => void run(compare)}>差分を見る</button>
      </div>
    </> : history ? <p>まだ保存したバージョンはありません。</p> : null}
    {!readOnly && <div className="working-copies">
      <h3>別案を隔離する作業コピー</h3>
      <p className="hint">通常のAI作業は本体へ逐次反映され、作業履歴から戻せます。別案を試す場合は保存版から独立したコピーを作り、差分を確認して本体へ反映できます。</p>
      {copies.working_copy ? <p>このプロジェクトは <a href={`?project=${encodeURIComponent(copies.working_copy.source_project_id)}&view=versions`}>{copies.working_copy.source_project_id}</a> の v{copies.working_copy.base_version} から作った作業コピーです。{copies.working_copy.applied_version !== null ? `本体の v${copies.working_copy.applied_version} に反映済みです。` : <button type="button" disabled={readOnly || busy} onClick={() => void run(() => reviewCopy(projectId))}>この作業コピーの差分と検証を見る</button>}</p> : null}
      {[...(copies.working_copy?.applied_review ? [{ ...copies.working_copy.applied_review, working_copy_id: copies.working_copy.project_id }] : []), ...copies.applications].map((record) => <details className="version-diff" key={`${record.working_copy_id}-${record.source_version.version}`}><summary>{record.working_copy_id} の反映記録</summary><p>{new Date(record.applied_at * 1000).toLocaleString()} · 本体 v{record.source_version.version} / コピー v{record.copy_version.version}</p><p>残る検証事項の確認: {record.acknowledge_issues ? '確認済み' : '対象なし'}。製造リリースではありません。</p><pre>{JSON.stringify(record, null, 2)}</pre></details>)}
      {!readOnly && <form className="version-save" onSubmit={(e) => { e.preventDefault(); void run(createCopy); }}>
        <label>作業コピーの起点版<select value={copyBase} onChange={(e) => setCopyBase(e.target.value)}><option value="">保存版を選択</option>{history?.versions.map((v) => <option key={v.version} value={v.version}>v{v.version} · {v.message}</option>)}</select></label>
        <label>作業コピーの新しいID<input value={copyId} maxLength={200} onChange={(e) => setCopyId(e.target.value)} placeholder="例: my-board-agent-1" /></label>
        <button type="submit" disabled={readOnly || busy || !copyBase || !copyId.trim()}>作業コピーを作成</button>
      </form>}
      {copies.copies.length ? <ul className="version-list">{copies.copies.map((c) => <li key={c.project_id}><div><a href={`?project=${encodeURIComponent(c.project_id)}&view=versions`}>{c.project_id} を開く</a><span>起点 v{c.base_version} · {c.applied_version === null ? '未反映' : `本体 v${c.applied_version} に反映済み`}</span></div>{c.applied_version === null ? <button type="button" disabled={readOnly || busy} onClick={() => void run(() => reviewCopy(c.project_id))}>差分と検証を見る</button> : null}</li>)}</ul> : null}
      {copyReview ? <div className="version-diff" aria-label="作業コピーのレビュー">
        <h4>{copyReview.working_copy.project_id} → {copyReview.working_copy.source_project_id} · {copyReview.files.length} ファイル変更</h4>
        <p className="hint">起点 v{copyReview.working_copy.base_version} からの差分です。設計全体を反映し、両方に保存版を残します。コピーは残り、再反映はできません。</p>
        {copyReview.conflict ? <p role="alert">競合: {copyReview.conflict}</p> : null}
        {copyReview.files.map((f) => <details key={f.path}><summary>{f.kind} · {f.path}</summary><div className="version-diff-columns"><div><h4>起点版</h4><pre>{f.before ?? '（なし）'}</pre></div><div><h4>作業コピー</h4><pre>{f.after ?? '（なし）'}</pre></div></div></details>)}
        <table><caption>AIR-eda 検証結果（検出事項数）</caption><thead><tr><th>チェック</th><th>現在の本体</th><th>作業コピー</th></tr></thead><tbody>{Object.entries(checkNames).map(([name, label]) => <tr key={name}><th>{label}</th><td>{copyReview.validation.source[name as keyof Checks].issues.length}</td><td>{copyReview.validation.candidate[name as keyof Checks].issues.length}</td></tr>)}</tbody></table>
        {(['source', 'candidate'] as const).map((side) => <details key={side}><summary>{side === 'source' ? '現在の本体' : '作業コピー'}の検証詳細</summary>{Object.entries(checkNames).map(([name, label]) => <div key={name}><h4>{label}</h4>{copyReview.validation[side][name as keyof Checks].issues.length ? <ul>{copyReview.validation[side][name as keyof Checks].issues.map((issue, i) => <li key={i}><strong>{issue.severity} · {issue.code}</strong>: {issue.message}{issue.hint ? <p>{issue.hint}</p> : null}</li>)}</ul> : <p>検出事項なし</p>}{name === 'signal_integrity' ? <pre>{JSON.stringify(copyReview.validation[side].signal_integrity.pairs ?? [], null, 2)}</pre> : null}</div>)}</details>)}
        <p>反映は設計の保存・共有のための操作です。製造準備完了を意味しません。Gerber出力の検証ゲートは別途必要です。</p>
        {copyReview.requires_issue_acknowledgement ? <label><input type="checkbox" checked={acknowledgeIssues} onChange={(e) => setAcknowledgeIssues(e.target.checked)} />残る検証事項を確認し、未完了の設計として反映する</label> : null}
        <button type="button" disabled={readOnly || busy || !copyReview.can_apply || (copyReview.requires_issue_acknowledgement && !acknowledgeIssues)} onClick={() => void run(applyCopy)}>確認した作業コピーを本体へ反映</button>
      </div> : null}
    </div>}
    {diff ? <div className="version-diff">
      <h3>v{diff.from} → {diff.to === null ? '現在の作業' : `v${diff.to}`} · {diff.files.length} ファイル変更</h3>
      {diff.files.map((f) => <details key={f.path}><summary>{f.kind} · {f.path}</summary><div className="version-diff-columns"><div><h4>比較元</h4><pre>{f.before ?? '（なし）'}</pre></div><div><h4>比較先</h4><pre>{f.after ?? '（なし）'}</pre></div></div></details>)}
      {!readOnly && diff.to === null ? <div className="version-restore"><p>v{diff.from} を復元すると、現在の未保存の作業も自動で一版保存し、復元結果を新しいバージョンとして残します。</p>
        <button type="button" disabled={busy} onClick={() => void run(restore)}>v{diff.from} を復元して新しい版にする</button></div> : null}
    </div> : null}
  </section>;
}
