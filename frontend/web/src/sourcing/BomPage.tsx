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

export function BomPage({
  projectId,
  exports,
  readOnly = false,
  guest = false,
  onRequireAuth,
}: {
  projectId: string;
  exports: BomExport[];
  readOnly?: boolean;
  guest?: boolean;
  onRequireAuth?: (opts?: { reason?: string; next?: string }) => void;
}) {
  const labelText = useLabel();
  const uiText = useText();
  const describeError = useErrorText();
  const STATE_LABEL: Record<RowState, string> = {
    open: uiText('ui.no_candidates'),
    candidates: uiText('ui.candidates'),
    stale: uiText('ui.review_required'),
    selected: uiText('ui.selected'),
    hand: uiText('ui.hand_solder'),
    excluded: uiText('ui.excluded'),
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
      setMessage(uiText('ui.selections_saved')); setDirty(false); setReload(n => n + 1);
    } catch (e) { setError(`${describeError((e as Error).message)} ${uiText('ui.if_there_is_a_conflict_reload_and')}`); }
    finally { setBusy(false); }
  }

  async function downloadJlcpcb(): Promise<string> {
    const result = await request<{ filename: string; content: string }>(`/api/v1/projects/${encodeURIComponent(projectId)}/export/jlcpcb-bom?draft=true`);
    downloadBlob(new Blob(['﻿', result.content], { type: 'text/csv;charset=utf-8' }), result.filename);
    return uiText('ui.exported_0_unselected_rows_are_blank', result.filename);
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
      ? uiText('ui.exported_0_this_draft_cannot_be_used', name)
      : uiText('ui.exported_0_review_outstanding_items_in_the', name);
  }

  async function runExport(run: () => Promise<string>) {
    if (guest && onRequireAuth) {
      onRequireAuth({ reason: uiText('ui.sign_in_to_export') });
      return;
    }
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
    { label: uiText('ui.jlcpcb_package_zip'), run: () => downloadPackage(false), disabled: !view || dirty },
    { label: uiText('ui.draft_package'), run: () => downloadPackage(true), disabled: !view || dirty },
    ...exports,
  ];

  return <div className="bom-page">
    <header className="bom-header">
      <div>
        <h2 className="bom-title">{uiText('ui.bill_of_materials')}</h2>
        <p className="bom-lede">{uiText('ui.choose_jlcpcb_assembly_or_hand_soldering_for')}</p>
      </div>
      <div className="bom-header-actions">
        <label className="bom-quantity">
          {uiText('ui.board')}
          <input type="number" min="1" max="100000" value={quantity} onChange={e => { setQuantity(Number(e.target.value)); setDirty(true); }} disabled={readOnly || busy || !view} />
          {labelText('boards')}
        </label>
        {dirty ? <span className="bom-unsaved">{uiText('ui.unsaved_changes_2')}</span> : null}
        <button type="button" className="bom-save" onClick={() => void save()} disabled={readOnly || busy || !view || !dirty || !quantityValid || missingReason}
          title={missingReason ? uiText('ui.enter_a_reason_for_excluding_this_part') : undefined}>{uiText('ui.save_selections')}</button>
      </div>
    </header>

    {view ? <section className="bom-summary" aria-label={uiText('ui.selection_progress')}>
      <div className="bom-progress">
        <div className="bom-progress-text">
          <strong>{decided}</strong> / {groups.length} {uiText('ui.groups_decided')}
          <span className="bom-progress-detail">{uiText('ui.selected')} {counts.selected}{labelText('handSolder')} {counts.hand}{counts.excluded ? uiText('ui.excluded_0', counts.excluded) : ''}</span>
        </div>
        <div className="bom-progress-bar" role="progressbar" aria-valuemin={0} aria-valuemax={groups.length} aria-valuenow={decided}>
          <span style={{ width: `${groups.length ? (counts.selected / groups.length) * 100 : 0}%` }} />
          <span className="bom-progress-hand" style={{ width: `${groups.length ? (counts.hand / groups.length) * 100 : 0}%` }} />
        </div>
      </div>
      <dl className="bom-facts">
        <div><dt>{uiText('ui.assembly')}</dt><dd>{uiText('ui.front_2')} {front}{labelText('captionBack')} {back}{handCount ? uiText('ui.hand_solder_0', handCount) : ''}</dd></div>
        <div>
          <dt>{uiText('ui.service')}</dt>
          <dd>{front > 0 && back > 0
            ? <a href="https://jlcpcb.com/capabilities/pcb-assembly-capabilities" target="_blank" rel="noreferrer">{uiText('ui.double_sided_assembly_standard_pcba')}</a>
            : uiText('ui.single_sided_assembly')}</dd>
        </div>
        {unplaced > 0 ? <div className="bom-fact-warn"><dt>{uiText('ui.placement')}</dt><dd>{uiText('ui.unchecked')} {unplaced}</dd></div> : null}
      </dl>
      <div className="bom-exports" role="group" aria-label={uiText('ui.export')}>
        <span className="bom-exports-label">{uiText('ui.export')}</span>
        {allExports.map((item) => (
          <button key={item.label} type="button" onClick={() => void runExport(item.run)} disabled={busy || item.disabled}
            title={item.label === 'JLCPCB BOM' && dirty ? uiText('ui.save_before_exporting') : undefined}>
            {item.label}
          </button>
        ))}
      </div>
    </section> : null}

    {error && view ? <p role="alert" className="bom-alert bom-alert-error">
      {describeError(error)}
      <button type="button" onClick={() => { setReload(n => n + 1); setMessage(''); }} disabled={busy}>{uiText('ui.reload_2')}</button>
    </p> : null}
    {message ? <p role="status" className="bom-alert">{message}</p> : null}
    {view && view.summary.orphaned > 0 ? <p className="bom-alert bom-alert-warn">{labelText('selectionsForRemovedParts')} {view.summary.orphaned} {labelText('savingWillRemoveThem')}</p> : null}

    {!view ? <p role={error ? 'alert' : 'status'} className="bom-loading">
      {error ? uiText('ui.could_not_load_selections_0', describeError(error)) : uiText('ui.checking_parts_and_assembly_sides')}
      {error ? <button type="button" onClick={() => setReload(n => n + 1)}>{uiText('ui.reload_2')}</button> : null}
    </p> : <>
      <div className="bom-toolbar">
        <div className="bom-filters" role="tablist" aria-label={uiText('ui.filter_by_status')}>
          {FILTERS.filter((f) => f === 'all' || counts[f] > 0).map((f) => (
            <button key={f} type="button" role="tab" aria-selected={filter === f}
              className={`bom-filter bom-filter-${f}${filter === f ? ' bom-filter-active' : ''}`}
              onClick={() => setFilter(f)}>
              {f === 'all' ? uiText('ui.all') : STATE_LABEL[f]}<span>{counts[f]}</span>
            </button>
          ))}
        </div>
        <input className="bom-search" type="search" value={query} onChange={e => setQuery(e.target.value)} placeholder={uiText('ui.reference_value_or_footprint')} aria-label={uiText('ui.search_parts')} />
      </div>

      <div className="bom-table-wrap">
        <table className="bom-table">
          <thead><tr>
            <th className="bom-col-state"><span className="sr-only">{uiText('ui.status')}</span></th>
            <th>{uiText('ui.reference_2')}</th>
            <th>{uiText('ui.value_5')}</th>
            <th>{uiText('ui.footprints')}</th>
            <th>{uiText('ui.assembly_part')}</th>
            <th>{uiText('ui.specifications')}</th>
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
                    <option value="">{options.length ? uiText('ui.not_selected_candidates_0', options.length) : uiText('ui.not_selected_no_candidates')}</option>
                    <option value="hand">{uiText('ui.hand_solder')}</option>
                    <option value="not_assembled">{uiText('ui.exclude_from_assembly_holes_wire_pads_etc')}</option>
                    {g.candidate_id && !options.some(c => c.id === g.candidate_id) && <option value={g.candidate_id}>{labelText('reviewRequired')}{g.candidate_id}</option>}
                    {options.map(c => <option key={c.id} value={c.id}>{c.id} · {c.mpn}</option>)}
                  </select>
                </label>
                {state === 'open' || state === 'candidates' ? <a href={search} target="_blank" rel="noreferrer">{uiText('ui.search_jlcpcb')}</a> : null}
              </div></td>
              <td className="bom-spec">
                {g.method === 'hand' ? <span className="bom-muted">{uiText('ui.exclude_from_jlcpcb_bom')}</span>
                  : g.method === 'not_assembled' ? <label className="bom-reason">
                    <span className="bom-muted">{uiText('ui.reason_for_excluding_from_bom_and_cpl')}</span>
                    <input type="text" value={g.exclusion_reason ?? ''} disabled={readOnly || busy} placeholder={uiText('ui.e_g_m3_mounting_hole')}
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
        {visible.length === 0 ? <p className="bom-empty">{uiText('ui.no_matching_parts')}</p> : null}
      </div>

      <p className="bom-footnote">
        {labelText('stockAndPricesAreUnverified')} <a href="https://jlcpcb.com/help/article/jlcpcb-online-api-available-now" target="_blank" rel="noreferrer">{labelText('jLCPCBAPIAccess')}</a> {labelText('endNote')}
      </p>
    </>}
  </div>;
}
