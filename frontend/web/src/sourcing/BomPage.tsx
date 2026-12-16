import { useLabel } from '../common/labels';
import { useErrorText, useText } from '../common/language';
import { downloadBlob } from '../common/downloadFiles';
import { useEffect, useMemo, useState } from 'react';

type Candidate = { id: string; mpn: string; manufacturer: string; package: string; tier: string; specification: string; source_url: string; reviewed_on: string; note: string };
type Method = 'jlcpcb' | 'hand' | 'not_assembled';
type Group = { value: string; footprint_ref: string; method: Method; exclusion_reason?: string | null; candidate_id: string | null; status: string; issue: string | null; members: { component_path: string; refdes: string; side: string }[]; candidate_ids: string[]; quantity_per_board: number };
type View = { project_id: string; revision: string; catalog_revision: string; board_quantity: number; groups: Group[]; summary: { selected: number; pending: number; hand: number; stale: number; orphaned: number; front_assembly: number; back_assembly: number; unplaced: number; assembly_service: string }; };

/// One way out of the page: a file the user downloads. `run` resolves to the
/// line shown after it finishes, or throws with the reason it could not.
export type BomExport = { label: string; run: () => Promise<string>; disabled?: boolean };

/// Where a group stands, derived from the local edit rather than the saved
/// status so the row reacts as soon as the picker changes.
type RowState = 'selected' | 'hand' | 'excluded' | 'stale' | 'candidates' | 'open';
const FILTERS: Array<RowState | 'all'> = ['all', 'open', 'candidates', 'stale', 'selected', 'hand', 'excluded'];

/// A mounting hole or wire land is not a purchased part. It leaves both the
/// BOM and the CPL, and the server refuses the exclusion without a reason.
function needsReason(group: Group): boolean {
  return group.method === 'not_assembled' && !group.exclusion_reason?.trim();
}

function rowState(group: Group): RowState {
  if (group.method === 'hand') return 'hand';
  if (group.method === 'not_assembled') return 'excluded';
  if (group.status === 'stale') return 'stale';
  if (group.candidate_id) return 'selected';
  return group.candidate_ids.length > 0 ? 'candidates' : 'open';
}

/// KiCad references carry their library: "Resistor_SMD:R_0603_1608Metric".
/// The library adds nothing a reader of the BOM needs; the full ref stays in the tooltip.
function shortFootprint(ref: string): string {
  return ref.includes(':') ? ref.slice(ref.indexOf(':') + 1) : ref;
}

function refList(group: Group): { shown: string; rest: number; full: string } {
  const refs = group.members.map((m) => m.refdes);
  const limit = 6;
  return { shown: refs.slice(0, limit).join(', '), rest: Math.max(0, refs.length - limit), full: refs.join(', ') };
}

async function request<T>(url: string, init?: RequestInit): Promise<T> {
  const response = await fetch(url, init);
  const value = await response.json();
  if (!response.ok) throw new Error(value.error || `HTTP ${response.status}`);
  return value as T;
}

export function BomPage({ projectId, exports, readOnly = false }: { projectId: string; exports: BomExport[]; readOnly?: boolean }) {
  const labelText = useLabel();
  const uiText = useText();
  const describeError = useErrorText();
  const STATE_LABEL: Record<RowState, string> = {
    open: uiText('候補なし', 'No candidates'),
    candidates: uiText('候補あり', 'Candidates'),
    stale: uiText('要再確認', 'Review required'),
    selected: uiText('選定済み','Selected'),
    hand: uiText('手はんだ','Hand solder'),
    excluded: uiText('実装対象外', 'Excluded'),
  };
  const [view, setView] = useState<View | null>(null);
  const [catalog, setCatalog] = useState<Candidate[]>([]);
  const [quantity, setQuantity] = useState(5);
  const [groups, setGroups] = useState<Group[]>([]);
  const [dirty, setDirty] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [message, setMessage] = useState('');
  const [reload, setReload] = useState(0);
  const [filter, setFilter] = useState<RowState | 'all'>('all');
  const [query, setQuery] = useState('');
  const url = `/api/v1/projects/${encodeURIComponent(projectId)}/sourcing`;

  useEffect(() => {
    const controller = new AbortController();
    setView(null); setError(''); setDirty(false);
    void Promise.all([
      request<View>(url, { signal: controller.signal }),
      request<{ items: Candidate[] }>('/api/v1/sourcing/catalog?limit=100', { signal: controller.signal }),
    ]).then(([v, c]) => {
      if (controller.signal.aborted) return;
      setView(v); setGroups(v.groups); setQuantity(v.board_quantity); setCatalog(c.items);
    }).catch((e: Error) => { if (!controller.signal.aborted) setError(e.message); });
    return () => controller.abort();
  }, [url, reload]);

  function edit(index: number, choice: string) {
    const method: Method = choice === 'hand' || choice === 'not_assembled' ? choice : 'jlcpcb';
    setGroups(rows => rows.map((r, i) => i === index ? { ...r, method, candidate_id: method !== 'jlcpcb' || choice === '' ? null : choice } : r));
    setDirty(true); setMessage('');
  }

  function editReason(index: number, reason: string) {
    setGroups(rows => rows.map((r, i) => i === index ? { ...r, exclusion_reason: reason } : r));
    setDirty(true); setMessage('');
  }

  async function save() {
    if (readOnly || !view) return;
    setBusy(true); setError(''); setMessage('');
    const payload = { expected_revision: view.revision, catalog_revision: view.catalog_revision, board_quantity: quantity,
      selections: groups.map(g => ({ component_paths: g.members.map(m => m.component_path), expected_value: g.value, expected_footprint: g.footprint_ref, method: g.method, candidate_id: g.candidate_id,
        ...(g.method === 'not_assembled' ? { exclusion_reason: g.exclusion_reason?.trim() } : {}) })) };
    try {
      const init = (apply: boolean): RequestInit => ({ method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ ...payload, apply }) });
      await request(url, init(false));
      await request(url, init(true));
      setMessage(uiText('選定を保存しました。', 'Selections saved.')); setDirty(false); setReload(n => n + 1);
    } catch (e) { setError(`${describeError((e as Error).message)} ${uiText('変更が競合した場合は再読込して選び直してください。', 'If there is a conflict, reload and select the parts again.')}`); }
    finally { setBusy(false); }
  }

  async function downloadJlcpcb(): Promise<string> {
    const result = await request<{ filename: string; content: string }>(`/api/v1/projects/${encodeURIComponent(projectId)}/export/jlcpcb-bom?draft=true`);
    downloadBlob(new Blob(['﻿', result.content], { type: 'text/csv;charset=utf-8' }), result.filename);
    return uiText(`${result.filename} を書き出しました（未選定の行は空欄）。`, `Exported ${result.filename}. Unselected rows are blank.`);
  }

  /// Gerber, BOM, CPL, pin-1 checklist and manifest for one revision, as a
  /// ZIP. A blocked package says why instead of downloading a partial one.
  async function downloadPackage(draft: boolean): Promise<string> {
    const response = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/export/jlcpcb-package?draft=${draft}&format=zip`);
    if (!response.ok) {
      const body = await response.json().catch(() => null) as { error?: string; blockers?: unknown } | null;
      throw new Error(`${body?.error ?? `HTTP ${response.status}`}${body?.blockers ? ` — ${JSON.stringify(body.blockers)}` : ''}`);
    }
    const name = /filename="([^"]+)"/.exec(response.headers.get('content-disposition') ?? '')?.[1] ?? `${projectId}-jlcpcb.zip`;
    downloadBlob(await response.blob(), name);
    return draft
      ? uiText(`${name} を書き出しました（ドラフト：発注には使えません）。`, `Exported ${name}. This draft cannot be used for ordering.`)
      : uiText(`${name} を書き出しました。README と assembly-checklist の未確認項目を確認してください。`, `Exported ${name}. Review outstanding items in the README and assembly checklist.`);
  }

  async function runExport(run: () => Promise<string>) {
    setBusy(true); setError(''); setMessage('');
    try { setMessage(await run()); }
    catch (e) { setError((e as Error).message); }
    finally { setBusy(false); }
  }

  const counts = useMemo(() => {
    const c: Record<RowState | 'all', number> = { all: groups.length, open: 0, candidates: 0, stale: 0, selected: 0, hand: 0, excluded: 0 };
    for (const g of groups) c[rowState(g)] += 1;
    return c;
  }, [groups]);

  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return groups
      .map((group, index) => ({ group, index }))
      .filter(({ group }) => filter === 'all' || rowState(group) === filter)
      .filter(({ group }) => !q
        || group.value.toLowerCase().includes(q)
        || group.footprint_ref.toLowerCase().includes(q)
        || group.members.some((m) => m.refdes.toLowerCase().includes(q)));
  }, [groups, filter, query]);

  const placedOn = (side: string) => groups.filter(g => g.method === 'jlcpcb').flatMap(g => g.members).filter(m => m.side === side).length;
  const front = placedOn('front'), back = placedOn('back'), unplaced = placedOn('unplaced');
  const handCount = groups.filter(g => g.method === 'hand').reduce((n, g) => n + g.members.length, 0);
  const decided = counts.selected + counts.hand + counts.excluded;
  const missingReason = groups.some(needsReason);
  const quantityValid = Number.isInteger(quantity) && quantity >= 1 && quantity <= 100000;
  const allExports: BomExport[] = [
    { label: 'JLCPCB BOM', run: downloadJlcpcb, disabled: !view || dirty },
    { label: uiText('JLCPCB 一式 (ZIP)', 'JLCPCB package (ZIP)'), run: () => downloadPackage(false), disabled: !view || dirty },
    { label: uiText('一式ドラフト', 'Draft package'), run: () => downloadPackage(true), disabled: !view || dirty },
    ...exports,
  ];

  return <div className="bom-page">
    <header className="bom-header">
      <div>
        <h2 className="bom-title">{uiText('部品表', 'Bill of materials')}</h2>
        <p className="bom-lede">{uiText('部品グループごとに JLCPCB の実装部品か手はんだかを選びます。数量は予備・実装ロスを含みません。', 'Choose JLCPCB assembly or hand soldering for each component group. Quantities exclude spares and assembly losses.')}</p>
      </div>
      <div className="bom-header-actions">
        <label className="bom-quantity">
          {uiText('基板', 'Board')}
          <input type="number" min="1" max="100000" value={quantity} onChange={e => { setQuantity(Number(e.target.value)); setDirty(true); }} disabled={readOnly || busy || !view} />
          {labelText('boards')}
        </label>
        {dirty ? <span className="bom-unsaved">{uiText('未保存の変更', 'Unsaved changes')}</span> : null}
        <button type="button" className="bom-save" onClick={() => void save()} disabled={readOnly || busy || !view || !dirty || !quantityValid || missingReason}
          title={missingReason ? uiText('実装対象外には理由が必要です', 'Enter a reason for excluding this part') : undefined}>{uiText('選定を保存', 'Save selections')}</button>
      </div>
    </header>

    {view ? <section className="bom-summary" aria-label={uiText('選定の進み具合', 'Selection progress')}>
      <div className="bom-progress">
        <div className="bom-progress-text">
          <strong>{decided}</strong> / {groups.length} {uiText('グループ決定', 'groups decided')}
          <span className="bom-progress-detail">{uiText('選定済み', 'Selected')} {counts.selected}{labelText('handSolder')} {counts.hand}{counts.excluded ? uiText(`・実装対象外 ${counts.excluded}`, ` · Excluded ${counts.excluded}`) : ''}</span>
        </div>
        <div className="bom-progress-bar" role="progressbar" aria-valuemin={0} aria-valuemax={groups.length} aria-valuenow={decided}>
          <span style={{ width: `${groups.length ? (counts.selected / groups.length) * 100 : 0}%` }} />
          <span className="bom-progress-hand" style={{ width: `${groups.length ? (counts.hand / groups.length) * 100 : 0}%` }} />
        </div>
      </div>
      <dl className="bom-facts">
        <div><dt>{uiText('実装', 'Assembly')}</dt><dd>{uiText('表', 'Front')} {front}{labelText('captionBack')} {back}{handCount ? uiText(`・手はんだ ${handCount}`, ` · Hand solder ${handCount}`) : ''}</dd></div>
        <div>
          <dt>{uiText('サービス', 'Service')}</dt>
          <dd>{front > 0 && back > 0
            ? <a href="https://jlcpcb.com/capabilities/pcb-assembly-capabilities" target="_blank" rel="noreferrer">{uiText('両面実装：Standard PCBA', 'Double-sided assembly: Standard PCBA')}</a>
            : uiText('片面実装', 'Single-sided assembly')}</dd>
        </div>
        {unplaced > 0 ? <div className="bom-fact-warn"><dt>{uiText('配置', 'Placement')}</dt><dd>{uiText('未確認', 'Unchecked')} {unplaced}</dd></div> : null}
      </dl>
      <div className="bom-exports" role="group" aria-label={uiText('出力', 'Export')}>
        <span className="bom-exports-label">{uiText('出力', 'Export')}</span>
        {allExports.map((item) => (
          <button key={item.label} type="button" onClick={() => void runExport(item.run)} disabled={busy || item.disabled}
            title={item.label === 'JLCPCB BOM' && dirty ? uiText('保存してから書き出せます', 'Save before exporting') : undefined}>
            {item.label}
          </button>
        ))}
      </div>
    </section> : null}

    {error && view ? <p role="alert" className="bom-alert bom-alert-error">
      {describeError(error)}
      <button type="button" onClick={() => { setReload(n => n + 1); setMessage(''); }} disabled={busy}>{uiText('再読込', 'Reload')}</button>
    </p> : null}
    {message ? <p role="status" className="bom-alert">{message}</p> : null}
    {view && view.summary.orphaned > 0 ? <p className="bom-alert bom-alert-warn">{labelText('selectionsForRemovedParts')} {view.summary.orphaned} {labelText('savingWillRemoveThem')}</p> : null}

    {!view ? <p role={error ? 'alert' : 'status'} className="bom-loading">
      {error ? uiText(`部品選定を読み込めませんでした（${describeError(error)}）。`, `Could not load selections (${describeError(error)}).`) : uiText('部品と実装面を確認中…', 'Checking parts and assembly sides…')}
      {error ? <button type="button" onClick={() => setReload(n => n + 1)}>{uiText('再読込', 'Reload')}</button> : null}
    </p> : <>
      <div className="bom-toolbar">
        <div className="bom-filters" role="tablist" aria-label={uiText('状態で絞り込み', 'Filter by status')}>
          {FILTERS.filter((f) => f === 'all' || counts[f] > 0).map((f) => (
            <button key={f} type="button" role="tab" aria-selected={filter === f}
              className={`bom-filter bom-filter-${f}${filter === f ? ' bom-filter-active' : ''}`}
              onClick={() => setFilter(f)}>
              {f === 'all' ? uiText('すべて', 'All') : STATE_LABEL[f]}<span>{counts[f]}</span>
            </button>
          ))}
        </div>
        <input className="bom-search" type="search" value={query} onChange={e => setQuery(e.target.value)} placeholder={uiText('参照・値・フットプリント', 'Reference, value or footprint')} aria-label={uiText('部品を検索', 'Search parts')} />
      </div>

      <div className="bom-table-wrap">
        <table className="bom-table">
          <thead><tr>
            <th className="bom-col-state"><span className="sr-only">{uiText('状態', 'Status')}</span></th>
            <th>{uiText('参照', 'Reference')}</th>
            <th>{uiText('値', 'Value')}</th>
            <th>{uiText('フットプリント', 'Footprints')}</th>
            <th>{uiText('実装部品', 'Assembly part')}</th>
            <th>{uiText('仕様', 'Specifications')}</th>
            <th className="bom-col-qty">{quantity}{labelText('captionBoards')}</th>
          </tr></thead>
          <tbody>{visible.map(({ group: g, index }) => {
            const state = rowState(g);
            const selected = catalog.find(c => c.id === g.candidate_id);
            const options = catalog.filter(c => g.candidate_ids.includes(c.id));
            const refs = refList(g);
            const search = `https://jlcpcb.com/parts/componentSearch?isSearch=true&searchTxt=${encodeURIComponent(g.value + ' ' + (options[0]?.package || shortFootprint(g.footprint_ref)))}`;
            return <tr key={g.members.map(m => m.component_path).join('|')} className={`bom-row bom-row-${state}`}>
              <td className="bom-col-state"><span className="bom-dot" title={STATE_LABEL[state]} /><span className="sr-only">{STATE_LABEL[state]}</span></td>
              <td className="bom-refs" title={refs.full}>{refs.shown}{refs.rest ? <span className="bom-refs-more">+{refs.rest}</span> : null}</td>
              <td className="bom-value">{g.value}</td>
              <td className="bom-footprint" title={g.footprint_ref}>{shortFootprint(g.footprint_ref)}</td>
              <td className="bom-pick"><div className="bom-pick-row">
                <label>
                  <span className="sr-only">{refs.full} {labelText('fittedComponents')}</span>
                  <select value={g.method !== 'jlcpcb' ? g.method : g.candidate_id || ''} disabled={readOnly || busy} onChange={e => edit(index, e.target.value)}>
                    <option value="">{options.length ? uiText(`未選定（候補 ${options.length}）`, `Not selected (candidates: ${options.length})`) : uiText('未選定（候補なし）', 'Not selected (no candidates)')}</option>
                    <option value="hand">{uiText('手はんだ', 'Hand solder')}</option>
                    <option value="not_assembled">{uiText('実装対象外（穴・電線ランドなど）', 'Exclude from assembly (holes, wire pads, etc.)')}</option>
                    {g.candidate_id && !options.some(c => c.id === g.candidate_id) && <option value={g.candidate_id}>{labelText('reviewRequired')}{g.candidate_id}</option>}
                    {options.map(c => <option key={c.id} value={c.id}>{c.id} · {c.mpn}</option>)}
                  </select>
                </label>
                {state === 'open' || state === 'candidates' ? <a href={search} target="_blank" rel="noreferrer">{uiText('JLCPCBで探す', 'Search JLCPCB')}</a> : null}
              </div></td>
              <td className="bom-spec">
                {g.method === 'hand' ? <span className="bom-muted">{uiText('JLCPCB の BOM から除外', 'Exclude from JLCPCB BOM')}</span>
                  : g.method === 'not_assembled' ? <label className="bom-reason">
                    <span className="bom-muted">{uiText('BOM・CPL から除外する理由', 'Reason for excluding from BOM and CPL')}</span>
                    <input type="text" value={g.exclusion_reason ?? ''} disabled={readOnly || busy} placeholder={uiText('例：M3 取付穴', 'e.g. M3 mounting hole')}
                      aria-invalid={needsReason(g) || undefined} onChange={e => editReason(index, e.target.value)} />
                  </label>
                  : state === 'stale' ? <span className="bom-warn-text">{labelText('theValueOrPackageHas')}</span>
                  : selected ? <>
                    <span className={`bom-tier${selected.tier === 'Basic' ? ' bom-tier-basic' : ''}`}>{selected.tier}</span>
                    <span>{selected.specification}</span>
                    <a href={selected.source_url} target="_blank" rel="noreferrer" title={selected.note || undefined}>{selected.manufacturer}</a>
                  </> : <span className="bom-muted">—</span>}
              </td>
              <td className="bom-col-qty"><strong>{g.quantity_per_board * quantity}</strong><small>{g.quantity_per_board}{labelText('captionBoard')}</small></td>
            </tr>;
          })}</tbody>
        </table>
        {visible.length === 0 ? <p className="bom-empty">{uiText('条件に合う部品はありません。', 'No matching parts.')}</p> : null}
      </div>

      <p className="bom-footnote">
        {labelText('stockAndPricesAreUnverified')} <a href="https://jlcpcb.com/help/article/jlcpcb-online-api-available-now" target="_blank" rel="noreferrer">{labelText('jLCPCBAPIAccess')}</a> {labelText('endNote')}
      </p>
    </>}
  </div>;
}
