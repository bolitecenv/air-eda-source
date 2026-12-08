import { useCallback, useEffect, useRef, useState } from 'react';
import { Modal } from './common/Modal';
import { STREAM_OPEN_TIMEOUT_MS } from './project/projectSync';
import './styles/project-activity.css';

export type ActivityTarget = { kind: string; id: string; module_id?: string | null; removed?: boolean };
type Summary = { counts: Record<string, number>; targets: ActivityTarget[]; other_changes?: boolean };
type Entry = { seq: number; activity_id: string | null; title: string; source: string; created_at: number; summary: Summary };
type Group = { id: string; title: string; status: string; detail: string; created_at: number; updated_at: number };
type Ledger = { current_hash: string; current_sequence: number; groups: Group[]; entries: Entry[]; next_before: number | null };
type RecoveryTarget = { entry_id?: number; activity_id?: string; position: 'before' | 'after' };
type RecoveryPreview = { target: RecoveryTarget; title: string; current_hash: string; current_sequence: number; later_change_count: number; manual_change_count: number; summary: Summary };
const statuses: Record<string, string> = { running: '作業中', completed: '完了', stopped: '停止', failed: '失敗', interrupted: '中断' };
const kinds: Record<string, string> = { part: '基板部品', component: '回路部品', trace: '配線', via: 'ビア', zone: '銅箔面', outline: '基板外形' };
function describe(summary: Summary) {
  const counts = Object.entries(summary.counts).map(([kind, count]) => `${kinds[kind] ?? kind} ${count}`);
  return counts.length ? counts.join('、') : '接続・配置・設定を変更';
}
/// Manual edits of one kind made back to back (the clicks of a hand-routed
/// track, a burst of undos) read as one row. The ledger keeps every entry, and
/// each stays reachable by opening the row.
const RUN_GAP_SECONDS = 120;
function manualRuns(entries: Entry[], grouped: (entry: Entry) => boolean): Entry[][] {
  const sorted = [...entries].sort((a, b) => b.seq - a.seq);
  const runs: Entry[][] = [];
  let run: Entry[] | null = null;
  sorted.forEach((entry, index) => {
    if (grouped(entry)) { run = null; return; }
    const newer = sorted[index - 1];
    const continues = run !== null && newer === run[run.length - 1]
      && entry.source === 'user' && newer.source === 'user'
      && entry.title === newer.title
      && newer.created_at - entry.created_at <= RUN_GAP_SECONDS;
    if (continues && run) run.push(entry);
    else { run = [entry]; runs.push(run); }
  });
  return runs;
}
function runSummary(run: Entry[]): Summary {
  const counts: Record<string, number> = {};
  const targets = new Map<string, ActivityTarget>();
  // Oldest first, so a target's latest state (removed or not) wins.
  for (const entry of [...run].reverse()) {
    for (const [kind, count] of Object.entries(entry.summary.counts)) counts[kind] = (counts[kind] ?? 0) + count;
    for (const target of entry.summary.targets) targets.set(`${target.kind}:${target.module_id ?? ''}:${target.id}`, target);
  }
  return { counts, targets: [...targets.values()], other_changes: run.some((entry) => entry.summary.other_changes) };
}
async function read<T>(response: Response): Promise<T> {
  const body = await response.json() as T & { error?: string };
  if (!response.ok) throw new Error(body.error ?? `HTTP ${response.status}`);
  return body;
}

type Props = { readOnly?: boolean; projectId: string; onProjectChanged: () => Promise<void> | void; onFocus: (targets: ActivityTarget[]) => void; expanded: boolean; onExpandedChange: (open: boolean) => void };
export function ProjectActivity({ projectId, onProjectChanged, onFocus, expanded, onExpandedChange, readOnly = false }: Props) {
  const [ledger, setLedger] = useState<Ledger | null>(null);
  const [connected, setConnected] = useState(false);
  const [polling, setPolling] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [preview, setPreview] = useState<RecoveryPreview | null>(null);
  const [follow, setFollow] = useState(false);
  /// Collapsed rows the user opened, by the seq of the run's oldest entry
  /// (stable while newer edits join the run).
  const [openRuns, setOpenRuns] = useState<Set<number>>(new Set());
  const followRef = useRef(false);
  const focusRef = useRef(onFocus);
  const lastEntry = useRef<number | null>(null);
  focusRef.current = onFocus;
  followRef.current = follow;
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}/activity`;
  const requestNumber = useRef(0);
  const load = useCallback(async (signal?: AbortSignal) => {
    const number = ++requestNumber.current;
    const data = await read<Ledger>(await fetch(base, { signal }));
    if (signal?.aborted || number !== requestNumber.current) return;
    if (!Array.isArray(data.entries) || !Array.isArray(data.groups)) throw new Error('作業履歴を取得できません。サーバーの接続・バージョンを確認してください。');
    const latest = data.entries[0];
    if (latest && lastEntry.current !== null && latest.seq > lastEntry.current && latest.source === 'ai' && followRef.current) {
      focusRef.current(latest.summary.targets.filter((t) => !t.removed));
    }
    lastEntry.current = latest?.seq ?? 0;
    setLedger((current) => {
      if (!current) return data;
      const overlap = data.entries.some((entry) => current.entries.some((old) => old.seq === entry.seq));
      return { ...data, entries: [...data.entries, ...current.entries.filter((old) => !data.entries.some((entry) => entry.seq === old.seq))].sort((a, b) => b.seq - a.seq), next_before: overlap ? current.next_before : data.next_before };
    });
    setError('');
  }, [base]);

  useEffect(() => {
    if (!expanded && !follow) return;
    const controller = new AbortController();
    let timer: number | null = null;
    let fallback: number | null = null;
    const reload = () => {
      if (controller.signal.aborted || timer !== null) return;
      timer = window.setTimeout(() => {
        timer = null;
        void load(controller.signal).catch((e: Error) => { if (!controller.signal.aborted) setError(e.message); });
      }, 180);
    };
    const events = new EventSource(`/api/v1/projects/${encodeURIComponent(projectId)}/events`);
    events.addEventListener('activity', reload);
    events.addEventListener('revision', reload);
    const poll = () => { setPolling(true); if (fallback === null) fallback = window.setInterval(reload, 3000); };
    // A stream that never opens raises no error (the production web server
    // holds its response back): stop waiting on it and poll instead.
    let openTimer: number | null = window.setTimeout(() => { openTimer = null; events.close(); poll(); }, STREAM_OPEN_TIMEOUT_MS);
    events.onopen = () => {
      setConnected(true);
      if (openTimer !== null) { window.clearTimeout(openTimer); openTimer = null; }
      reload(); // Recover durable history after every reconnect, including gaps.
      if (fallback !== null) { window.clearInterval(fallback); fallback = null; }
      setPolling(false);
    };
    events.onerror = () => {
      setConnected(false);
      poll();
    };
    reload();
    return () => {
      controller.abort(); events.close();
      if (timer !== null) window.clearTimeout(timer);
      if (openTimer !== null) window.clearTimeout(openTimer);
      if (fallback !== null) window.clearInterval(fallback);
    };
  }, [projectId, load, expanded, follow]);

  const run_ = (action: () => Promise<void>) => run(action);
  async function run(action: () => Promise<void>) {
    setBusy(true); setError(''); setNotice('');
    try { await action(); } catch (e) { setError((e as Error).message); } finally { setBusy(false); }
  }
  async function stop(group: Group) {
    await read(await fetch(`${base}/${encodeURIComponent(group.id)}`, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ status: 'stopped', detail: '停止しました。反映済みの変更は保存されています。' }) }));
    await load(); setNotice('停止しました。反映済みの変更は残しています。');
  }
  async function review(target: RecoveryTarget) {
    setPreview(null);
    const data = await read<RecoveryPreview>(await fetch(`${base}/restore-preview`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(target) }));
    setPreview(data);
  }
  async function restore() {
    if (!preview) return;
    const response = await fetch(`${base}/restore`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ ...preview.target, expected_hash: preview.current_hash, expected_sequence: preview.current_sequence }) });
    if (!response.ok) { setPreview(null); await read(response); return; }
    await read(response);
    setPreview(null);
    await onProjectChanged(); await load();
    setNotice('復元しました。復元前の状態も履歴に残しています。');
  }
  async function older() {
    if (!ledger?.next_before) return;
    const data = await read<Ledger>(await fetch(`${base}?before=${ledger.next_before}`));
    setLedger((current) => current ? { ...current, entries: [...current.entries, ...data.entries.filter((e) => !current.entries.some((old) => old.seq === e.seq))], next_before: data.next_before } : data);
  }
  const running = ledger?.groups.filter((g) => g.status === 'running') ?? [];
  function entryView(entry: Entry) {
    return <li className="activity-entry" key={entry.seq}>
      <div className="activity-entry-heading"><span className="activity-source">{entry.source === 'ai' ? 'AI' : entry.source === 'user' ? '手動' : entry.source === 'system' ? '自動' : 'API'}</span><time dateTime={new Date(entry.created_at * 1000).toISOString()}>{new Date(entry.created_at * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}</time></div>
      <p className="activity-entry-title">{entry.title}</p>
      <p className="activity-counts">{describe(entry.summary)}</p>
      <div className="activity-entry-actions">
        {entry.summary.targets.some((t) => !t.removed && ['part', 'component', 'trace', 'via'].includes(t.kind)) ? <button type="button" onClick={() => onFocus(entry.summary.targets.filter((t) => !t.removed))}>変更箇所を見る</button> : null}
        <button type="button" disabled={readOnly || busy} onClick={() => void run(() => review({ entry_id: entry.seq, position: 'before' }))}>この変更の前へ</button>
        <button type="button" disabled={readOnly || busy} onClick={() => void run(() => review({ entry_id: entry.seq, position: 'after' }))}>反映後へ</button>
      </div>
    </li>;
  }
  const sourceLabel = (source: string) => source === 'ai' ? 'AI' : source === 'user' ? '手動' : source === 'system' ? '自動' : 'API';
  const clock = (seconds: number) => new Date(seconds * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  function runView(run: Entry[]) {
    const newest = run[0], oldest = run[run.length - 1];
    const summary = runSummary(run);
    const open = openRuns.has(oldest.seq);
    const visible = summary.targets.filter((t) => !t.removed);
    return <li className="activity-entry activity-run" key={`run-${oldest.seq}`}>
      <div className="activity-entry-heading"><span className="activity-source">{sourceLabel(newest.source)}</span><time dateTime={new Date(newest.created_at * 1000).toISOString()}>{clock(oldest.created_at) === clock(newest.created_at) ? clock(newest.created_at) : `${clock(oldest.created_at)}–${clock(newest.created_at)}`}</time></div>
      <p className="activity-entry-title">{newest.title} <span className="activity-run-count">×{run.length}</span></p>
      <p className="activity-counts">{describe(summary)}</p>
      <div className="activity-entry-actions">
        {visible.some((t) => ['part', 'component', 'trace', 'via'].includes(t.kind)) ? <button type="button" onClick={() => onFocus(visible)}>変更箇所を見る</button> : null}
        <button type="button" disabled={readOnly || busy} onClick={() => void run_(() => review({ entry_id: oldest.seq, position: 'before' }))}>この一連の前へ</button>
        <button type="button" disabled={readOnly || busy} onClick={() => void run_(() => review({ entry_id: newest.seq, position: 'after' }))}>反映後へ</button>
        <button type="button" aria-expanded={open} onClick={() => setOpenRuns((current) => { const next = new Set(current); if (next.has(oldest.seq)) next.delete(oldest.seq); else next.add(oldest.seq); return next; })}>{open ? '内訳を閉じる' : `内訳を表示（${run.length}件）`}</button>
      </div>
      {open ? <ol className="activity-entries activity-run-entries">{run.map(entryView)}</ol> : null}
    </li>;
  }
  // Interleave groups and ungrouped edits by their newest entry, so a manual
  // edit is never visually swallowed by the surrounding AI work.
  const items = ledger ? [
    ...ledger.groups.map((g) => ({ group: g, entries: ledger.entries.filter((e) => e.activity_id === g.id), order: Math.max(0, ...ledger.entries.filter((e) => e.activity_id === g.id).map((e) => e.seq)) })),
    ...manualRuns(ledger.entries, (e) => Boolean(e.activity_id) && ledger.groups.some((g) => g.id === e.activity_id)).map((entries) => ({ group: null, entries, order: entries[0].seq })),
  ].sort((a, b) => (a.group?.status === 'running' ? -1 : b.group?.status === 'running' ? 1 : b.order - a.order)) : [];
  return <aside id="project-activity-panel" hidden={!expanded} className={`project-activity ${expanded ? '' : 'project-activity-collapsed'}`} aria-label="作業履歴">
    <div className="activity-header"><button type="button" aria-label="作業履歴を閉じる" title="作業履歴を閉じる" onClick={() => onExpandedChange(false)}>作業履歴 <span aria-hidden="true">×</span> {running.length ? <span className="activity-running-dot" aria-label="AI作業中" /> : null}</button><span className={`activity-connection ${connected ? 'is-connected' : ''}`} role="status">{connected ? '同期中' : polling ? '同期中（定期確認）' : '再接続中'}</span></div>
    {expanded ? <>
      <div className="activity-settings"><p>変更は順次反映・自動保存されます。</p><label><input type="checkbox" checked={follow} onChange={(e) => setFollow(e.target.checked)} />AIの変更箇所を追従</label></div>
      {error ? <p className="activity-error" role="alert">{error}</p> : null}
      {notice ? <p className="activity-notice" role="status">{notice}</p> : null}
      <div className="activity-feed">
        {!ledger ? <p className="activity-empty">作業履歴を読み込んでいます。</p> : !items.length ? <div className="activity-empty"><p>ここからの変更を記録します。</p><p>AIの作業と手動編集が並び、各変更の前後へ戻せます。</p></div> : null}
        {items.map((item) => item.group ? <section className="activity-group" key={item.group.id}>
          <div className="activity-group-heading"><strong>{item.group.title}</strong><span className={`activity-state activity-state-${item.group.status}`}>{statuses[item.group.status] ?? item.group.status}</span></div>
          {item.group.detail ? <p className="activity-detail" aria-live="polite">{item.group.detail}</p> : null}
          <div className="activity-group-actions">{item.group.status === 'running' ? <button type="button" disabled={readOnly || busy} onClick={() => void run(() => stop(item.group!))}>停止</button> : null}<button type="button" disabled={readOnly || busy} onClick={() => void run(() => review({ activity_id: item.group!.id, position: 'before' }))}>作業開始前へ戻す</button></div>
          <ol className="activity-entries">{item.entries.map(entryView)}</ol>
        </section> : <ol className="activity-entries activity-manual" key={`entry-${item.entries[item.entries.length - 1].seq}`}>{item.entries.length > 1 ? runView(item.entries) : item.entries.map(entryView)}</ol>)}
        {ledger?.next_before ? <button className="activity-older" type="button" disabled={busy} onClick={() => void run(older)}>以前の変更を読み込む</button> : null}
      </div>
    </> : null}
    {preview ? <Modal title="戻す範囲を確認" onClose={() => { if (!busy) setPreview(null); }} className="activity-restore-dialog">
      <div className="activity-restore-content"><h4>{preview.title}の{preview.target.position === 'before' ? '開始前' : '反映後'}へ戻します</h4><p>{describe(preview.summary)}</p><p>この時点から後の変更 {preview.later_change_count} 件をまとめて戻します。</p>{preview.manual_change_count > 0 ? <p className="activity-manual-warning">手動・APIによる変更 {preview.manual_change_count} 件も戻す範囲に含まれます。</p> : null}<p>実行中のAI作業は停止します。現在の状態も履歴に残るため、復元をやり直せます。</p><div className="actions"><button type="button" disabled={readOnly || busy} onClick={() => void run(restore)}>この状態へ戻す</button><button type="button" disabled={busy} onClick={() => setPreview(null)}>キャンセル</button></div></div>
    </Modal> : null}
  </aside>;
}
