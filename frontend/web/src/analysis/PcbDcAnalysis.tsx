import { localized } from '../common/catalog';
import { useLocalizedMessage, useText } from '../common/language';
import { useCallback, useEffect, useRef, useState } from 'react';
import { apiError } from '../common/projectTransfer';
import './dc-analysis.css';
import { desktopComputer, type AnalysisExecution } from './AnalysisRunner';
import { rememberAnalysisResult } from './analysisResults';

type Layer = { layer: string; copper_um: number | null; z_mm: number | null };
type Load = { id: string; pad_key: string; current_a: number; min_voltage_v: number | null };
type Case = { id: string; name: string; net: string; source: { pad_key: string; voltage_v: number } | null; loads: Load[]; layers: Layer[]; temperature_c: number | null; via_plating_um: number | null; mesh_step_mm: number | null };
type Pad = { key: string; refdes: string; component_path: string; pin: string; side: string; x: number; y: number; net: string | null };
type Conditions = { execution?: AnalysisExecution; revision: string; fingerprint: string; cases: Case[]; pads: Pad[]; copper_layers: string[] };
type Cell = { loss_w: number; layer_index: number; contours: number[][][]; voltage_v: number | null; drop_mv: number | null; current_density_a_mm2: number | null; floating: boolean; ideal_contact?: boolean };
type TerminalResult = { id?: string; pad_key: string; current_a: number; voltage_v: number; drop_mv?: number; below_limit?: boolean; nonpositive_voltage?: boolean };
export type DcReport = { case: Case; status: 'estimated' | 'unverified' | 'failed'; revision: string; fingerprint: string; reason?: string; note?: string; layers: string[]; refinement?: { loads: Array<{ load_id: string; coarse_drop_mv: number; fine_drop_mv: number; difference_mv: number; relative_difference: number }>; within_tolerance: boolean }; result: null | { source: TerminalResult; loads: TerminalResult[]; cells: Cell[]; barrels: Array<{ id: string; current_a: number; drop_mv: number }>; warnings: string[]; mesh_step_mm: number; nodes: number; iterations: number; max_kcl_residual_a: number; copper_loss_w: number; power_balance_error_w: number } };
const format = (v: number) => Number(v.toPrecision(5)).toString();
export type DcJob = { id: string; extension: string; status: string; stale?: boolean; result?: DcReport | null; error?: string | null; fingerprint: string; revision: string; parameters: { case_id: string } };
const stable = (value: unknown): string => JSON.stringify(value, (_key, v: unknown) => v && typeof v === 'object' && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort(([a], [b]) => a.localeCompare(b))) : v);
const numberOrNull = (s: string) => s.trim() && Number.isFinite(Number(s)) ? Number(s) : null;

export function usePcbDcAnalysis(projectId: string, designKey: string, flushPendingWrite: () => Promise<void>) {
  const uiText = useText();
  const [conditions, setConditions] = useState<Conditions | null>(null);
  const [draft, setDraft] = useState<Case | null>(null);
  const [dirty, setDirty] = useState(false);
  const [job, setJob] = useState<DcJob | null>(null);
  const [report, setReport] = useState<DcReport | null>(null);
  const [error, setError] = useState('');
  const [notice, setNotice] = useLocalizedMessage();
  const [busy, setBusy] = useState(false);
  const [metric, setMetric] = useState<'drop_mv' | 'current_density_a_mm2' | 'voltage_v' | 'loss_w'>('drop_mv');
  const [layer, setLayer] = useState('front_copper');
  const [visible, setVisible] = useState(true);
  const [opened, setOpened] = useState(false);
  const sequence = useRef(0);
  const mounted = useRef(true);
  const identity = useRef({ projectId, generation: 0 });
  if (identity.current.projectId !== projectId) { identity.current = { projectId, generation: identity.current.generation + 1 }; sequence.current++; }
  const generation = identity.current.generation;
  const active = () => mounted.current && identity.current.generation === generation;
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}/board/dc-analysis`;
  useEffect(() => { mounted.current = true; setConditions(null); setDraft(null); setReport(null); setJob(null); setDirty(false); setBusy(false); setError(''); setNotice(''); setVisible(false); return () => { mounted.current = false; sequence.current++; }; }, [projectId]);
  useEffect(() => { sequence.current++; setJob(null); setReport((old) => { if (old) setNotice(localized('ui.the_design_changed_reload_the_settings_and')); return null; }); }, [designKey]);
  const load = useCallback(async () => {
    const token = ++sequence.current;
    const response = await fetch(base);
    if (!response.ok) throw await apiError(response);
    const data = await response.json() as Conditions;
    if (!active() || token !== sequence.current) return;
    setConditions(data); setDraft(data.cases[0] ?? null); setDirty(false); setReport(null); setJob(null); setNotice('');
  }, [base, generation]);
  useEffect(() => { if (opened && !conditions) void load().catch((e: Error) => { if (active()) setError(e.message); }); }, [opened, conditions, load, designKey]);
  // A server-side edit or shared geometry change also invalidates a result when
  // no local canvas action occurred. The fingerprint includes used geometry.
  useEffect(() => {
    if (!report) return;
    let cancelled = false;
    const timer = window.setInterval(() => {
      void fetch(base).then(async (r) => { if (!r.ok) throw await apiError(r); return await r.json() as Conditions; }).then((d) => {
        if (!cancelled && d.fingerprint !== report.fingerprint) { sequence.current++; setReport(null); setNotice(localized('ui.the_design_or_library_on_the_server')); }
      }).catch(() => { if (!cancelled) { sequence.current++; setReport(null); setNotice(localized('ui.the_result_is_hidden_because_its_validity')); } });
    }, 5000);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [report, base]);
  function edit(next: Case) { sequence.current++; setJob(null); setDraft(next); setDirty(true); setReport(null); setNotice(localized('ui.settings_changed_run_the_analysis_again')); }
  function choose(id: string) { sequence.current++; setJob(null); setDraft(conditions?.cases.find((c) => c.id === id) ?? null); setDirty(false); setReport(null); setNotice(''); }
  function addCase() {
    edit({ id: `dc-${Date.now()}`, name: uiText('ui.dc_case'), net: '', source: null, loads: [], layers: (conditions?.copper_layers ?? []).map((layer) => ({ layer, copper_um: null, z_mm: null })), temperature_c: null, via_plating_um: null, mesh_step_mm: null });
  }
  async function run(action: () => Promise<void>) { setBusy(true); setError(''); try { await action(); } catch (e) { if (active()) setError(e instanceof Error ? e.message : String(e)); } finally { if (active()) setBusy(false); } }
  async function save() {
    if (!draft || !conditions) return;
    const token = ++sequence.current;
    const cases = [...conditions.cases.filter((c) => c.id !== draft.id), draft];
    const response = await fetch(base, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ expected_revision: conditions.revision, cases }) });
    if (!response.ok) throw await apiError(response);
    const data = await response.json() as { revision: string; cases: Case[] };
    if (!active() || token !== sequence.current) return;
    setConditions({ ...conditions, revision: data.revision, cases: data.cases }); setDraft(data.cases.find((c) => c.id === draft.id) ?? null); setDirty(false); setNotice(localized('ui.settings_saved'));
    return { ...conditions, revision: data.revision, cases: data.cases };
  }
  async function analyze(saveDirty = false) {
    if (!draft || !conditions || (dirty && !saveDirty)) return;
    let expectedConditions = conditions;
    let expectedDraft = draft;
    if (dirty && saveDirty) {
      const updated = await save();
      if (!updated || !active()) return;
      const nextDraft = updated.cases.find(c => c.id === draft.id);
      if (!nextDraft) return;
      expectedConditions = updated;
      expectedDraft = nextDraft;
    }
    // Finish canvas autosave before snapshotting conditions and solving.
    await flushPendingWrite();
    if (!active()) return;
    const before = await fetch(base);
    if (!before.ok) throw await apiError(before);
    const saved = await before.json() as Conditions;
    if (!active()) return;
    const savedCase = saved.cases.find((c) => c.id === expectedDraft.id);
    if (saved.revision !== expectedConditions.revision || stable(savedCase) !== stable(expectedDraft)) {
      setConditions(saved); setDraft(savedCase ?? saved.cases[0] ?? null); setDirty(false); setReport(null);
      setNotice(localized('ui.the_saved_settings_or_design_changed_review')); return;
    }
    const token = ++sequence.current; setReport(null); setNotice('');
    const response = await fetch(`${base}/${encodeURIComponent(expectedDraft.id)}/analyze`, { method: 'POST' });
    if (!response.ok) throw await apiError(response);
    if (response.status === 202) {
      const queued = await response.json() as { id: string };
      if (!active() || sequence.current !== token) return;
      await selectJob(queued.id, token);
      return;
    }
    const result = await response.json() as DcReport;
    if (!active() || sequence.current !== token) return;
    // A completed response must still match the latest server snapshot.
    const current = await fetch(base);
    if (!current.ok) throw await apiError(current);
    const latest = await current.json() as Conditions;
    if (!active() || sequence.current !== token) return;
    if (latest.fingerprint !== result.fingerprint || stable(latest.cases.find((c) => c.id === expectedDraft.id)) !== stable(expectedDraft)) { setNotice(localized('ui.the_design_changed_during_analysis_run_it')); return; }
    setVisible(result.status === 'estimated'); setLayer(result.layers[0] ?? 'front_copper'); setReport(result);
  }
  async function selectJob(id: string, token = ++sequence.current): Promise<DcJob | null> {
    const response = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/analysis/jobs/${encodeURIComponent(id)}`);
    if (!response.ok) throw await apiError(response);
    const next = await response.json() as DcJob;
    if (!active() || sequence.current !== token) return null;
    if (next.extension !== 'dc-current-voltage') throw new Error(uiText('ui.this_result_is_not_a_dc_current'));
    setJob(next); setReport(null);
    rememberAnalysisResult(projectId, { id, extension: next.extension });
    if (next.stale) { setNotice(localized('ui.the_design_changed_run_the_analysis_again')); return next; }
    if (next.status === 'succeeded' && next.result) {
      const current = await fetch(base);
      if (!current.ok) throw await apiError(current);
      const latest = await current.json() as Conditions;
      if (!active() || sequence.current !== token) return null;
      if (latest.fingerprint !== next.fingerprint || stable(latest.cases.find(c => c.id === next.parameters.case_id)) !== stable(next.result.case)) {
        setNotice(localized('ui.the_design_or_settings_changed_run_the')); return null;
      }
      setReport(next.result); setVisible(next.result.status === 'estimated');
      setLayer(next.result.layers[0] ?? 'front_copper');
      setDraft(latest.cases.find(c => c.id === next.parameters.case_id) ?? null); setDirty(false);
      setNotice(localized('ui.dc_analysis_completed_on_your_computer'));
    } else if (next.status === 'failed') setError(next.error || uiText('ui.analysis_failed_on_your_computer'));
    else if (next.status === 'queued') setNotice(conditions?.execution?.mode === 'desktop' ? localized('ui.waiting_for_computation_to_start') : localized('ui.waiting_for_the_computer_to_connect_and'));
    else if (next.status === 'running') setNotice(localized('ui.running_dc_analysis_on_your_computer', (conditions?.execution?.mode === 'desktop' ? desktopComputer() : 'PC')));
    else setNotice(localized('ui.analysis_cancelled'));
    return next;
  }
  useEffect(() => {
    if (!job || !['queued', 'running'].includes(job.status)) return;
    const token = sequence.current;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      if (!cancelled && sequence.current === token) void selectJob(job.id, token).catch(e => { if (!cancelled && active()) setError(String(e.message ?? e)); });
    }, 1500);
    return () => { cancelled = true; window.clearTimeout(timer); };
  }, [job, base]);
  async function cancelJob() {
    if (!job) return;
    const response = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/analysis/jobs/${encodeURIComponent(job.id)}/cancel`, { method: 'POST' });
    if (!response.ok) throw await apiError(response);
    await selectJob(job.id);
  }
  return { projectId, job, chooseJob: (id: string) => selectJob(id), cancelJob: () => run(cancelJob), conditions, draft, dirty, report, error, notice, busy, metric, setMetric, layer, setLayer, visible, setVisible, opened, setOpened, edit, choose, addCase, load: () => run(load), save: () => run(async () => { await save(); }), analyze: () => run(() => analyze()), saveAndAnalyze: () => run(() => analyze(true)) };
}
type State = ReturnType<typeof usePcbDcAnalysis>;

function Numeric({ label, value, onChange }: { label: string; value: number | null; onChange: (v: number | null) => void }) {
  const uiText = useText();
  return <label>{label}<input type="number" step="any" value={value ?? ''} onChange={(e) => onChange(numberOrNull(e.target.value))} placeholder={uiText('ui.not_set')} /></label>;
}
export function PcbDcPanel({ state: s, autoSave = false }: { state: State; autoSave?: boolean }) {
  const uiText = useText();
  const c = s.draft;
  const pads = s.conditions?.pads.filter((p) => p.net === c?.net) ?? [];
  const padOptions = <><option value="">{uiText('ui.select_a_physical_pad')}</option>{pads.map((p) => <option key={p.key} value={p.key}>{p.refdes}.{p.pin} · {p.side} ({format(p.x / 10)}, {format(p.y / 10)}) mm · {p.component_path}</option>)}</>;
  const padName = (key: string) => { const p = s.conditions?.pads.find((p) => p.key === key); return p ? `${p.refdes}.${p.pin} (${p.side})` : uiText('ui.missing_pad'); };
  return <details className="pcb-dc-panel" open={s.opened} onToggle={(e) => s.setOpened(e.currentTarget.open)}>
    <summary>{uiText('ui.dc_current_and_voltage_drop')}</summary>
    <details><summary>{uiText('ui.dc_model_assumptions')}</summary><p>{uiText('ui.specify_one_voltage_source_and_constant_current')}</p><p>{uiText('ui.copper_resistivity_is_1_7241_10_m')}</p></details>
    {s.error ? <p role="alert">{s.error}</p> : null}{s.notice ? <p role="status">{s.notice}</p> : null}
    {s.job && ['queued', 'running'].includes(s.job.status) && <button type="button" disabled={s.busy} onClick={() => void s.cancelJob()}>{uiText('ui.cancel_dc_analysis')}</button>}
    <div className="pcb-dc-actions"><button type="button" disabled={s.busy} onClick={() => void s.load()}>{uiText('ui.reload_settings')}</button><button type="button" disabled={s.busy || !s.conditions} onClick={s.addCase}>{uiText('ui.new_analysis_case')}</button></div>
    <label>{uiText('ui.saved_case')}<select value={c?.id ?? ''} disabled={s.busy} onChange={(e) => s.choose(e.target.value)}><option value="">{uiText('ui.select_a_case')}</option>{s.conditions?.cases.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</select></label>
    {c ? <fieldset disabled={s.busy}><legend>{uiText('ui.source_and_load_settings')}</legend>
      <label>{uiText('ui.case_name')}<input value={c.name} onChange={(e) => s.edit({ ...c, name: e.target.value })} /></label>
      <label>{uiText('ui.net_to_analyze')}<select value={c.net} onChange={(e) => s.edit({ ...c, net: e.target.value, source: null, loads: [] })}><option value="">{uiText('ui.select_a_net')}</option>{[...new Set(s.conditions?.pads.map((p) => p.net).filter((n): n is string => Boolean(n)))].sort().map((n) => <option key={n}>{n}</option>)}</select></label>
      <label>{uiText('ui.source_pad')}<select value={c.source?.pad_key ?? ''} onChange={(e) => s.edit({ ...c, source: { pad_key: e.target.value, voltage_v: c.source?.voltage_v ?? 0 } })}>{padOptions}</select></label>
      <Numeric label={uiText('ui.source_voltage_v')} value={c.source?.voltage_v ?? null} onChange={(v) => s.edit({ ...c, source: { pad_key: c.source?.pad_key ?? '', voltage_v: v ?? 0 } })} />
      {c.loads.map((l, i) => <fieldset key={l.id}><legend>{uiText('ui.load')} {i + 1}</legend><label>{uiText('ui.load_pad')}<select value={l.pad_key} onChange={(e) => s.edit({ ...c, loads: c.loads.map((item, j) => j === i ? { ...item, pad_key: e.target.value } : item) })}>{padOptions}</select></label><Numeric label={uiText('ui.load_0_current_a', i + 1)} value={l.current_a} onChange={(v) => s.edit({ ...c, loads: c.loads.map((item, j) => j === i ? { ...item, current_a: v ?? 0 } : item) })} /><Numeric label={uiText('ui.load_0_minimum_voltage_v_optional', i + 1)} value={l.min_voltage_v} onChange={(v) => s.edit({ ...c, loads: c.loads.map((item, j) => j === i ? { ...item, min_voltage_v: v } : item) })} /><button type="button" onClick={() => s.edit({ ...c, loads: c.loads.filter((_, j) => j !== i) })}>{uiText('ui.remove_this_load')}</button></fieldset>)}
      <button type="button" onClick={() => s.edit({ ...c, loads: [...c.loads, { id: `load-${Date.now()}`, pad_key: '', current_a: 0, min_voltage_v: null }] })}>{uiText('ui.add_load')}</button>
      <Numeric label={uiText('ui.fixed_copper_temperature_c')} value={c.temperature_c} onChange={(v) => s.edit({ ...c, temperature_c: v })} />
      {c.layers.map((l, i) => <fieldset key={l.layer}><legend>{l.layer}</legend><Numeric label={uiText('ui.0_copper_thickness_m', l.layer)} value={l.copper_um} onChange={(v) => s.edit({ ...c, layers: c.layers.map((item, j) => j === i ? { ...item, copper_um: v } : item) })} /><Numeric label={uiText('ui.0_elevation_mm', l.layer)} value={l.z_mm} onChange={(v) => s.edit({ ...c, layers: c.layers.map((item, j) => j === i ? { ...item, z_mm: v } : item) })} /></fieldset>)}
      <Numeric label={uiText('ui.via_and_pth_plating_thickness_m')} value={c.via_plating_um} onChange={(v) => s.edit({ ...c, via_plating_um: v })} />
      <Numeric label={uiText('ui.coarse_mesh_spacing_mm')} value={c.mesh_step_mm} onChange={(v) => s.edit({ ...c, mesh_step_mm: v })} />

      <button type="button" disabled={!s.dirty} onClick={() => void s.save()}>{uiText('ui.save_dc_case')}</button>
      <button type="button" data-analysis-run aria-label={uiText('ui.analyze_dc_distribution')} disabled={(!autoSave && s.dirty) || s.conditions?.execution?.mode === 'disabled' || !!s.job && ['queued', 'running'].includes(s.job.status)} onClick={() => void (autoSave ? s.saveAndAnalyze() : s.analyze())}>{s.busy ? uiText('ui.analyzing') : autoSave ? uiText('ui.run_analysis') : uiText('ui.analyze_dc_distribution')}</button>
    </fieldset> : null}
    {s.report ? <div className="pcb-dc-results" aria-label={uiText('ui.dc_analysis_results')}><h5>{s.report.status === 'estimated' ? uiText('ui.resistive_mesh_estimate') : uiText('ui.unverified_or_incomplete_analysis')}</h5>{s.report.reason ? <p role="alert">{s.report.reason}</p> : null}{s.report.note ? <p>{s.report.note}</p> : null}
      {s.report.result ? <><p>{s.report.result.nodes}{uiText('ui.nodes')} {s.report.result.mesh_step_mm} mm · {s.report.result.iterations}{uiText('ui.iterations')}</p><table><thead><tr><th>{uiText('ui.terminal')}</th><th>A</th><th>V</th><th>{uiText('ui.drop_mv')}</th></tr></thead><tbody>{[s.report.result.source, ...s.report.result.loads].map((t, i) => <tr key={t.pad_key}><th>{i === 0 ? uiText('ui.source') : t.id} {padName(t.pad_key)}</th><td>{format(t.current_a)}</td><td>{format(t.voltage_v)}</td><td>{format(t.drop_mv ?? 0)}{t.nonpositive_voltage ? uiText('ui.cannot_sustain_the_specified_load') : t.below_limit ? uiText('ui.below_minimum_voltage') : ''}</td></tr>)}</tbody></table>
      <p>{uiText('ui.copper_loss')} {format(s.report.result.copper_loss_w)} {uiText('ui.w_kcl_residual')} {format(s.report.result.max_kcl_residual_a)} {uiText('ui.a_power_balance_error')} {format(s.report.result.power_balance_error_w)} W</p>
      {s.report.result.warnings.map((w) => <p key={w} className="pcb-dc-warning">{w}</p>)}
      {s.report.refinement ? <details><summary>{uiText('ui.load_voltage_difference_between_coarse_and_fine')}</summary><p>{uiText('ui.tolerance_is_0_5_mv_or_5')}</p>{s.report.refinement.loads.map((l) => <p key={l.load_id}>{l.load_id}: {format(l.coarse_drop_mv)} → {format(l.fine_drop_mv)} {uiText('ui.mv_difference')} {format(l.difference_mv)} mV ({format(l.relative_difference * 100)}%)</p>)}</details> : null}
      <details><summary>{uiText('ui.via_and_pth_current')}</summary>{s.report.result.barrels.map((b, i) => <p key={i}>{b.id}: {format(b.current_a)} A / {format(b.drop_mv)} mV</p>)}</details>
      <label><input type="checkbox" checked={s.visible} onChange={(e) => s.setVisible(e.target.checked)} />{uiText('ui.show_on_board_2')}{s.report.status === 'unverified' ? uiText('ui.unverified_estimate') : ''}</label>
      <label>{uiText('ui.quantity')}<select value={s.metric} onChange={(e) => s.setMetric(e.target.value as State['metric'])}><option value="drop_mv">{uiText('ui.voltage_drop_mv')}</option><option value="current_density_a_mm2">{uiText('ui.in_plane_current_density_a_mm')}</option><option value="voltage_v">{uiText('ui.potential_v')}</option><option value="loss_w">{uiText('ui.local_loss_w_cell')}</option></select></label>
      <label>{uiText('ui.analysis_display_layer')}<select value={s.layer} onChange={(e) => s.setLayer(e.target.value)}>{s.report.layers.map((l) => <option key={l}>{l}</option>)}</select></label>
      <DcLegend state={s} />
      </> : null}</div> : null}
  </details>;
}
function scale(s: State): [number, number] {
  const values = s.report?.result?.cells.filter((c) => s.report!.layers[c.layer_index] === s.layer).map((c) => c[s.metric]).filter((v): v is number => v !== null && Number.isFinite(v)) ?? [];
  return [s.metric === 'voltage_v' && values.length ? Math.min(...values) : 0, s.metric === 'voltage_v' && values.length ? Math.max(...values) : Math.max(0, ...values)];
}
function color(value: number, min: number, max: number) { return `hsl(${240 - Math.min(1, Math.max(0, (value - min) / (max - min || 1))) * 240} 90% 55%)`; }
export function DcLegend({ state: s }: { state: State }) {
  const uiText = useText(); const [min, max] = scale(s); return <div className="pcb-dc-legend"><div /><span>{format(min)} → {format(max)} {s.metric === 'drop_mv' ? 'mV' : s.metric === 'voltage_v' ? 'V' : s.metric === 'loss_w' ? 'W / cell' : 'A/mm²'}</span><small>{uiText('ui.gray_indicates_unanalyzed_areas')}</small></div>; }
export function PcbDcOverlay({ state: s }: { state: State }) {
  const uiText = useText();
  if (!s.visible || !s.report?.result) return null;
  const [min, max] = scale(s);
  return <g className="pcb-dc-heatmap" aria-label={uiText('ui.dc_distribution_heatmap')} pointerEvents="none">
    <g opacity={s.report.status === 'estimated' ? 0.75 : 0.4}>{s.report.result.cells.filter((c) => s.report!.layers[c.layer_index] === s.layer).map((c, i) => <path key={i} d={c.contours.map((p) => `M${p.map(([x, y]) => `${x},${y}`).join(' L')} Z`).join(' ')} fillRule="evenodd" fill={c.floating || c[s.metric] === null ? '#64748b' : color(c[s.metric]!, min, max)}><title>{c.floating ? uiText('ui.floating_copper_not_analyzed') : c[s.metric] === null ? uiText('ui.ideal_contacts_are_not_evaluated') : `${format(c[s.metric]!)} ${s.metric}`}</title></path>)}</g>
  </g>;
}
