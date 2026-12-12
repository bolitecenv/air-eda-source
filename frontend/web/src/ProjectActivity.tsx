import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { type Language, useLanguage, useText } from './common/language';
import { Modal } from './common/Modal';
import { WorkspaceIcon } from './project/WorkspaceIcon';
import { STREAM_OPEN_TIMEOUT_MS } from './project/projectSync';
import './styles/project-activity.css';

export type ActivityTarget = { kind: string; id: string; module_id?: string | null; removed?: boolean };
type Summary = { counts: Record<string, number>; targets: ActivityTarget[]; other_changes?: boolean };
type Entry = { seq: number; activity_id: string | null; title: string; source: string; created_at: number; summary: Summary };
type Group = { id: string; title: string; status: string; detail: string; created_at: number; updated_at: number };
type Ledger = { current_hash: string; current_sequence: number; groups: Group[]; entries: Entry[]; next_before: number | null };
type RecoveryTarget = { entry_id?: number; activity_id?: string; position: 'before' | 'after' };
type RecoveryPreview = { target: RecoveryTarget; title: string; current_hash: string; current_sequence: number; later_change_count: number; manual_change_count: number; summary: Summary };

type TimelineItem = {
  key: string;
  group: Group | null;
  entries: Entry[];
  order: number;
};

const statuses: Record<string, { ja: string; en: string }> = {
  running: { ja: '作業中', en: 'Running' },
  completed: { ja: '完了', en: 'Completed' },
  stopped: { ja: '停止', en: 'Stopped' },
  failed: { ja: '失敗', en: 'Failed' },
  interrupted: { ja: '中断', en: 'Interrupted' },
};
const kinds: Record<string, { ja: string; en: string }> = {
  part: { ja: '基板部品', en: 'Board parts' },
  component: { ja: '回路部品', en: 'Schematic parts' },
  trace: { ja: '配線', en: 'Traces' },
  via: { ja: 'ビア', en: 'Vias' },
  zone: { ja: '銅箔面', en: 'Copper zones' },
  outline: { ja: '基板外形', en: 'Board outline' },
};

function describe(summary: Summary, language: Language) {
  const counts = Object.entries(summary.counts).map(([kind, count]) => `${kinds[kind]?.[language] ?? kind} ${count}`);
  if (counts.length) return counts.join(language === 'en' ? ', ' : '、');
  return language === 'en' ? 'Updated connections, layout, or settings' : '接続・配置・設定を変更';
}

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
  for (const entry of [...run].reverse()) {
    for (const [kind, count] of Object.entries(entry.summary.counts)) counts[kind] = (counts[kind] ?? 0) + count;
    for (const target of entry.summary.targets) targets.set(`${target.kind}:${target.module_id ?? ''}:${target.id}`, target);
  }
  return { counts, targets: [...targets.values()], other_changes: run.some((entry) => entry.summary.other_changes) };
}

function primaryKind(item: TimelineItem, summary: Summary): string {
  if (item.group) return 'ai_group';
  let bestKind = '';
  let bestCount = 0;
  for (const [kind, count] of Object.entries(summary.counts)) {
    if (count > bestCount) { bestKind = kind; bestCount = count; }
  }
  if (bestKind) return bestKind;
  if (item.entries[0]?.source === 'ai') return 'ai_group';
  return 'edit';
}

function TimelineIcon({ kind }: { kind: string }) {
  const stroke = { fill: 'none', stroke: 'currentColor', strokeWidth: 1.6, strokeLinecap: 'round' as const, strokeLinejoin: 'round' as const };
  switch (kind) {
    case 'ai_group':
      return (
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <path d="M8 2 L9.5 6.5 L14 8 L9.5 9.5 L8 14 L6.5 9.5 L2 8 L6.5 6.5 Z" {...stroke} />
        </svg>
      );
    case 'trace':
      return (
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <circle cx="3.2" cy="12.5" r="1.6" {...stroke} />
          <circle cx="12.8" cy="3.5" r="1.6" {...stroke} />
          <path d="M4.5 11.2 L7.5 8.2 H10.5 L11.7 4.9" {...stroke} />
        </svg>
      );
    case 'via':
      return (
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <circle cx="8" cy="8" r="5" {...stroke} />
          <circle cx="8" cy="8" r="2" fill="currentColor" />
        </svg>
      );
    case 'part':
      return (
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <rect x="4.5" y="4.5" width="7" height="7" rx="1" {...stroke} />
          <path d="M6.5 2 V4.5 M9.5 2 V4.5 M6.5 11.5 V14 M9.5 11.5 V14 M2 6.5 H4.5 M2 9.5 H4.5 M11.5 6.5 H14 M11.5 9.5 H14" {...stroke} />
        </svg>
      );
    case 'component':
      return (
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <path d="M1.5 8 H4 L5.2 5.2 L7.2 10.8 L9.2 5.2 L11.2 10.8 L12.2 8 H14.5" {...stroke} />
        </svg>
      );
    case 'zone':
      return (
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <rect x="2.5" y="2.5" width="11" height="11" rx="1.5" {...stroke} />
          <path d="M3 10 L10 3 M6 13 L13 6" {...stroke} strokeWidth="1.2" />
        </svg>
      );
    case 'outline':
      return (
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <path d="M3 3 H11 L13 5 V13 H3 Z" {...stroke} />
        </svg>
      );
    default:
      return (
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <path d="M3 11.5 L10.8 3.7 L12.3 5.2 L4.5 13 H3 Z" {...stroke} />
        </svg>
      );
  }
}

async function read<T>(response: Response): Promise<T> {
  const body = await response.json() as T & { error?: string };
  if (!response.ok) throw new Error(body.error ?? `HTTP ${response.status}`);
  return body;
}

type Props = {
  readOnly?: boolean;
  projectId: string;
  onProjectChanged: () => Promise<void> | void;
  onFocus: (targets: ActivityTarget[]) => void;
  expanded: boolean;
  onExpandedChange: (open: boolean) => void;
};

export function ProjectActivity({ projectId, onProjectChanged, onFocus, expanded, onExpandedChange, readOnly = false }: Props) {
  const language = useLanguage();
  const uiText = useText();
  const uiTextRef = useRef(uiText);
  uiTextRef.current = uiText;
  const [ledger, setLedger] = useState<Ledger | null>(null);
  const [connected, setConnected] = useState(false);
  const [polling, setPolling] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [preview, setPreview] = useState<RecoveryPreview | null>(null);
  const [follow, setFollow] = useState(false);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [showSubEntries, setShowSubEntries] = useState(false);
  const followRef = useRef(false);
  const focusRef = useRef(onFocus);
  const lastEntry = useRef<number | null>(null);
  const trackRef = useRef<HTMLDivElement>(null);
  const rootRef = useRef<HTMLElement>(null);
  focusRef.current = onFocus;
  followRef.current = follow;
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}/activity`;
  const requestNumber = useRef(0);

  const load = useCallback(async (signal?: AbortSignal) => {
    const number = ++requestNumber.current;
    const data = await read<Ledger>(await fetch(base, { signal }));
    if (signal?.aborted || number !== requestNumber.current) return;
    if (!Array.isArray(data.entries) || !Array.isArray(data.groups)) {
      throw new Error(uiTextRef.current(
        '作業履歴を取得できません。サーバーの接続・バージョンを確認してください。',
        'Could not load activity history. Check server connection and version.',
      ));
    }
    const latest = data.entries[0];
    const grew = latest && lastEntry.current !== null && latest.seq > lastEntry.current;
    if (grew && latest.source === 'ai' && followRef.current) {
      focusRef.current(latest.summary.targets.filter((t) => !t.removed));
    }
    lastEntry.current = latest?.seq ?? 0;
    setLedger((current) => {
      if (!current) return data;
      const overlap = data.entries.some((entry) => current.entries.some((old) => old.seq === entry.seq));
      return {
        ...data,
        entries: [...data.entries, ...current.entries.filter((old) => !data.entries.some((entry) => entry.seq === old.seq))].sort((a, b) => b.seq - a.seq),
        next_before: overlap ? current.next_before : data.next_before,
      };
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
    let openTimer: number | null = window.setTimeout(() => { openTimer = null; events.close(); poll(); }, STREAM_OPEN_TIMEOUT_MS);
    events.onopen = () => {
      setConnected(true);
      if (openTimer !== null) { window.clearTimeout(openTimer); openTimer = null; }
      reload();
      if (fallback !== null) { window.clearInterval(fallback); fallback = null; }
      setPolling(false);
    };
    events.onerror = () => {
      setConnected(false);
      poll();
    };
    reload();
    return () => {
      controller.abort();
      events.close();
      if (timer !== null) window.clearTimeout(timer);
      if (openTimer !== null) window.clearTimeout(openTimer);
      if (fallback !== null) window.clearInterval(fallback);
    };
  }, [projectId, load, expanded, follow]);

  // Close the timeline detail popover when clicking outside or pressing Escape.
  useEffect(() => {
    if (!selectedKey) return;
    const onPointerDown = (event: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(event.target as Node)) {
        setSelectedKey(null);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !preview) {
        setSelectedKey(null);
      }
    };
    window.addEventListener('mousedown', onPointerDown);
    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('mousedown', onPointerDown);
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [selectedKey, preview]);

  async function run(action: () => Promise<void>) {
    setBusy(true); setError(''); setNotice('');
    try { await action(); } catch (e) { setError((e as Error).message); } finally { setBusy(false); }
  }
  async function stop(group: Group) {
    await read(await fetch(`${base}/${encodeURIComponent(group.id)}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        status: 'stopped',
        detail: uiText('停止しました。反映済みの変更は保存されています。', 'Stopped. Applied changes have been saved.'),
      }),
    }));
    await load();
    setNotice(uiText('停止しました。反映済みの変更は残しています。', 'Stopped. Applied changes were kept.'));
  }
  async function review(target: RecoveryTarget) {
    setPreview(null);
    const data = await read<RecoveryPreview>(await fetch(`${base}/restore-preview`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(target),
    }));
    setPreview(data);
  }
  async function restore() {
    if (!preview) return;
    const response = await fetch(`${base}/restore`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ ...preview.target, expected_hash: preview.current_hash, expected_sequence: preview.current_sequence }),
    });
    if (!response.ok) { setPreview(null); await read(response); return; }
    await read(response);
    setPreview(null);
    setSelectedKey(null);
    await onProjectChanged();
    await load();
    setNotice(uiText('復元しました。復元前の状態も履歴に残しています。', 'Restored. The previous state was also kept in history.'));
  }
  async function older() {
    if (!ledger?.next_before) return;
    const data = await read<Ledger>(await fetch(`${base}?before=${ledger.next_before}`));
    setLedger((current) => current ? {
      ...current,
      entries: [...current.entries, ...data.entries.filter((e) => !current.entries.some((old) => old.seq === e.seq))],
      next_before: data.next_before,
    } : data);
  }

  // Chronological oldest -> newest (left -> right) like Fusion 360's bottom timeline.
  const timelineItems = useMemo<TimelineItem[]>(() => {
    if (!ledger) return [];
    const list: TimelineItem[] = [
      ...ledger.groups.map((g) => {
        const entries = ledger.entries.filter((e) => e.activity_id === g.id);
        const order = entries.length ? Math.max(...entries.map((e) => e.seq)) : g.created_at;
        return { key: `group:${g.id}`, group: g, entries, order };
      }),
      ...manualRuns(ledger.entries, (e) => Boolean(e.activity_id) && ledger.groups.some((g) => g.id === e.activity_id)).map((entries) => ({
        key: `run:${entries[entries.length - 1].seq}`,
        group: null,
        entries,
        order: entries[0].seq,
      })),
    ];
    return list.sort((a, b) => {
      if (a.group?.status === 'running' && b.group?.status !== 'running') return 1;
      if (b.group?.status === 'running' && a.group?.status !== 'running') return -1;
      return a.order - b.order;
    });
  }, [ledger]);

  // Keep the latest icons scrolled into view on the right end when history grows.
  const latestOrder = timelineItems.length ? timelineItems[timelineItems.length - 1].order : 0;
  useEffect(() => {
    if (!expanded || !trackRef.current) return;
    trackRef.current.scrollLeft = trackRef.current.scrollWidth;
  }, [expanded, latestOrder]);

  const running = ledger?.groups.filter((g) => g.status === 'running') ?? [];
  const sourceLabel = (source: string) => source === 'ai'
    ? 'AI'
    : source === 'user'
      ? uiText('手動', 'Manual')
      : source === 'system'
        ? uiText('自動', 'Auto')
        : 'API';
  const clock = (seconds: number) => new Date(seconds * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

  const selectedItem = timelineItems.find((item) => item.key === selectedKey) ?? null;
  const selectedSummary = selectedItem ? runSummary(selectedItem.entries) : null;

  const syncStatusLabel = running.length
    ? uiText('AI作業中', 'AI working')
    : connected
      ? uiText('同期中', 'Synced')
      : polling
        ? uiText('同期中（定期確認）', 'Synced (polling)')
        : uiText('再接続中', 'Reconnecting');

  return (
    <>
    <aside
      ref={rootRef}
      id="project-activity-panel"
      hidden={!expanded}
      className={`project-activity project-activity-timeline ${expanded ? '' : 'project-activity-collapsed'}`}
      aria-label={uiText('作業履歴', 'Activity history')}
    >
      {expanded ? (
        <>
          <div className="activity-bar-left">
            <span
              className={`activity-sync-dot ${running.length ? 'is-running' : connected ? 'is-connected' : polling ? 'is-polling' : 'is-reconnecting'}`}
              title={syncStatusLabel}
              role="status"
              aria-label={syncStatusLabel}
            />
            <span className="activity-bar-title">{uiText('履歴', 'History')}</span>
            <span className="activity-bar-count">{timelineItems.length}</span>
            {ledger?.next_before ? (
              <button
                type="button"
                className="activity-older-btn"
                disabled={busy}
                title={uiText('以前の変更を読み込む', 'Load earlier changes')}
                aria-label={uiText('以前の変更を読み込む', 'Load earlier changes')}
                onClick={() => void run(older)}
              >
                «
              </button>
            ) : null}
          </div>

          <div
            ref={trackRef}
            className="activity-timeline-track"
            role="list"
            aria-label={uiText('作業履歴タイムライン', 'Activity timeline')}
          >
            {!ledger ? (
              <span className="activity-track-empty">{uiText('履歴を読み込み中…', 'Loading history…')}</span>
            ) : timelineItems.length === 0 ? (
              <span className="activity-track-empty">{uiText('編集するとここにアイコンで履歴が並びます', 'Edits will appear here as timeline icons')}</span>
            ) : (
              <>
                <span className="activity-rail-line" aria-hidden="true" />
                {timelineItems.map((item) => {
                  const summary = runSummary(item.entries);
                  const kind = primaryKind(item, summary);
                  const newest = item.entries[0];
                  const title = item.group ? item.group.title : newest?.title ?? uiText('編集', 'Edit');
                  const time = item.group ? clock(item.group.updated_at) : newest ? clock(newest.created_at) : '';
                  const isSelected = selectedKey === item.key;
                  const countBadge = item.entries.length > 1 ? item.entries.length : null;
                  const sourceClass = item.group || newest?.source === 'ai'
                    ? 'is-ai'
                    : newest?.source === 'system'
                      ? 'is-system'
                      : 'is-user';
                  const stateClass = item.group ? `is-state-${item.group.status}` : '';
                  return (
                    <button
                      key={item.key}
                      type="button"
                      role="listitem"
                      className={`activity-node ${sourceClass} ${stateClass} activity-kind-${kind} ${isSelected ? 'is-selected' : ''}`}
                      aria-pressed={isSelected}
                      title={`${title} (${time}) — ${describe(summary, language)}`}
                      onClick={() => {
                        setShowSubEntries(false);
                        setSelectedKey((cur) => (cur === item.key ? null : item.key));
                      }}
                    >
                      <TimelineIcon kind={kind} />
                      {countBadge ? <span className="activity-node-badge">×{countBadge}</span> : null}
                      {item.group?.status === 'running' ? <span className="activity-node-pulse" aria-hidden="true" /> : null}
                    </button>
                  );
                })}
                <span className="activity-end-marker" title={uiText('現在の最新状態', 'Current latest state')} aria-hidden="true" />
              </>
            )}
          </div>

          <div className="activity-bar-right">
            {error ? <span className="activity-bar-msg activity-bar-error" role="alert" title={error}>{error}</span> : null}
            {!error && notice ? <span className="activity-bar-msg activity-bar-notice" role="status" title={notice}>{notice}</span> : null}
            <button
              type="button"
              className={`activity-icon-btn ${follow ? 'is-active' : ''}`}
              aria-pressed={follow}
              title={follow ? uiText('AIの変更箇所を追従中（クリックで解除）', 'Following AI changes (click to stop)') : uiText('AIの変更箇所を追従', 'Follow AI changes')}
              onClick={() => setFollow((v) => !v)}
            >
              <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
                <circle cx="8" cy="8" r="5" fill="none" stroke="currentColor" strokeWidth="1.5" />
                <circle cx="8" cy="8" r="1.8" fill="currentColor" />
              </svg>
              <span>{uiText('追従', 'Follow')}</span>
            </button>
            <button
              type="button"
              className="activity-icon-btn activity-close-btn"
              aria-label={uiText('作業履歴を閉じる', 'Close activity history')}
              title={uiText('作業履歴を閉じる', 'Close activity history')}
              onClick={() => { setSelectedKey(null); onExpandedChange(false); }}
            >
              ✕
            </button>
          </div>

          {selectedItem && selectedSummary ? (
            <div className="activity-popover" role="dialog" aria-label={uiText('作業履歴の詳細', 'Activity details')}>
              <div className="activity-popover-head">
                <span className={`activity-popover-icon activity-kind-${primaryKind(selectedItem, selectedSummary)}`}>
                  <TimelineIcon kind={primaryKind(selectedItem, selectedSummary)} />
                </span>
                <div className="activity-popover-titles">
                  <strong>
                    {selectedItem.group ? selectedItem.group.title : selectedItem.entries[0]?.title}
                    {selectedItem.entries.length > 1 ? <span className="activity-run-count">×{selectedItem.entries.length}</span> : null}
                  </strong>
                  <div className="activity-popover-meta">
                    <span className="activity-source">
                      {selectedItem.group ? 'AI' : sourceLabel(selectedItem.entries[0]?.source ?? 'user')}
                    </span>
                    {selectedItem.group ? (
                      <span className={`activity-state activity-state-${selectedItem.group.status}`}>
                        {statuses[selectedItem.group.status]?.[language] ?? selectedItem.group.status}
                      </span>
                    ) : null}
                    {selectedItem.entries.length > 0 ? (
                      <time dateTime={new Date(selectedItem.entries[0].created_at * 1000).toISOString()}>
                        {clock(selectedItem.entries[selectedItem.entries.length - 1].created_at) === clock(selectedItem.entries[0].created_at)
                          ? clock(selectedItem.entries[0].created_at)
                          : `${clock(selectedItem.entries[selectedItem.entries.length - 1].created_at)}–${clock(selectedItem.entries[0].created_at)}`}
                      </time>
                    ) : null}
                  </div>
                </div>
                <button type="button" className="activity-popover-close" aria-label={uiText('詳細を閉じる', 'Close details')} onClick={() => setSelectedKey(null)}>✕</button>
              </div>

              {selectedItem.group?.detail ? <p className="activity-detail">{selectedItem.group.detail}</p> : null}
              <p className="activity-counts">{describe(selectedSummary, language)}</p>

              <div className="activity-popover-actions">
                {selectedSummary.targets.some((t) => !t.removed && ['part', 'component', 'trace', 'via'].includes(t.kind)) ? (
                  <button type="button" onClick={() => onFocus(selectedSummary.targets.filter((t) => !t.removed))}>
                    {uiText('変更箇所を見る', 'Focus changes')}
                  </button>
                ) : null}
                {selectedItem.group ? (
                  <>
                    {selectedItem.group.status === 'running' ? (
                      <button type="button" disabled={readOnly || busy} onClick={() => void run(() => stop(selectedItem.group!))}>
                        {uiText('停止', 'Stop')}
                      </button>
                    ) : null}
                    <button type="button" disabled={readOnly || busy} onClick={() => void run(() => review({ activity_id: selectedItem.group!.id, position: 'before' }))}>
                      {uiText('作業開始前へ戻す', 'Restore before start')}
                    </button>
                  </>
                ) : selectedItem.entries.length > 0 ? (
                  <>
                    <button
                      type="button"
                      disabled={readOnly || busy}
                      onClick={() => void run(() => review({ entry_id: selectedItem.entries[selectedItem.entries.length - 1].seq, position: 'before' }))}
                    >
                      {uiText('この変更の前へ', 'Before this change')}
                    </button>
                    <button
                      type="button"
                      disabled={readOnly || busy}
                      onClick={() => void run(() => review({ entry_id: selectedItem.entries[0].seq, position: 'after' }))}
                    >
                      {uiText('反映後へ', 'After applied')}
                    </button>
                  </>
                ) : null}
                {selectedItem.entries.length > 1 ? (
                  <button type="button" aria-expanded={showSubEntries} onClick={() => setShowSubEntries((v) => !v)}>
                    {showSubEntries ? uiText('内訳を閉じる', 'Hide breakdown') : uiText(`内訳 (${selectedItem.entries.length})`, `Details (${selectedItem.entries.length})`)}
                  </button>
                ) : null}
              </div>

              {showSubEntries && selectedItem.entries.length > 1 ? (
                <ol className="activity-popover-sublist">
                  {selectedItem.entries.map((entry) => (
                    <li key={entry.seq} className="activity-sub-entry">
                      <div className="activity-sub-head">
                        <span>{entry.title}</span>
                        <time dateTime={new Date(entry.created_at * 1000).toISOString()}>{clock(entry.created_at)}</time>
                      </div>
                      <p className="activity-counts">{describe(entry.summary, language)}</p>
                      <div className="activity-entry-actions">
                        {entry.summary.targets.some((t) => !t.removed && ['part', 'component', 'trace', 'via'].includes(t.kind)) ? (
                          <button type="button" onClick={() => onFocus(entry.summary.targets.filter((t) => !t.removed))}>{uiText('変更箇所', 'Focus')}</button>
                        ) : null}
                        <button type="button" disabled={readOnly || busy} onClick={() => void run(() => review({ entry_id: entry.seq, position: 'before' }))}>{uiText('前へ', 'Before')}</button>
                        <button type="button" disabled={readOnly || busy} onClick={() => void run(() => review({ entry_id: entry.seq, position: 'after' }))}>{uiText('後へ', 'After')}</button>
                      </div>
                    </li>
                  ))}
                </ol>
              ) : null}
            </div>
          ) : null}
        </>
      ) : null}

      {preview ? (
        <Modal title={uiText('戻す範囲を確認', 'Confirm restore scope')} onClose={() => { if (!busy) setPreview(null); }} className="activity-restore-dialog">
          <div className="activity-restore-content">
            <h4>
              {uiText(
                `${preview.title}の${preview.target.position === 'before' ? '開始前' : '反映後'}へ戻します`,
                `Restore to ${preview.target.position === 'before' ? 'before' : 'after'} "${preview.title}"`,
              )}
            </h4>
            <p>{describe(preview.summary, language)}</p>
            <p>
              {uiText(
                `この時点から後の変更 ${preview.later_change_count} 件をまとめて戻します。`,
                `This will revert ${preview.later_change_count} subsequent change(s) from this point.`,
              )}
            </p>
            {preview.manual_change_count > 0 ? (
              <p className="activity-manual-warning">
                {uiText(
                  `手動・APIによる変更 ${preview.manual_change_count} 件も戻す範囲に含まれます。`,
                  `${preview.manual_change_count} manual/API change(s) are also included in this restore.`,
                )}
              </p>
            ) : null}
            <p>{uiText('実行中のAI作業は停止します。現在の状態も履歴に残るため、復元をやり直せます。', 'Running AI tasks will be stopped. The current state remains in history so you can undo the restore.')}</p>
            <div className="actions">
              <button type="button" disabled={readOnly || busy} onClick={() => void run(restore)}>{uiText('この状態へ戻す', 'Restore this state')}</button>
              <button type="button" disabled={busy} onClick={() => setPreview(null)}>{uiText('キャンセル', 'Cancel')}</button>
            </div>
          </div>
        </Modal>
      ) : null}
    </aside>
    {!expanded ? (
      <button
        type="button"
        className="activity-reopen-pill"
        aria-controls="project-activity-panel"
        aria-expanded={false}
        title={uiText('作業履歴タイムラインを表示', 'Show activity timeline')}
        onClick={() => onExpandedChange(true)}
      >
        <WorkspaceIcon name="history" size={14} />
        <span>{uiText('履歴', 'History')}</span>
      </button>
    ) : null}
    </>
  );
}
