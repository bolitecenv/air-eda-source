import { localized } from '../common/catalog';
import { useLocalizedMessage, useText } from '../common/language';
import { downloadJson } from '../common/downloadFiles';
import { useEffect, useRef, useState } from 'react';
import { apiError } from '../common/projectTransfer';
import { rememberAnalysisResult, localizedResultAdapter, savedAnalysisResult } from './analysisResults';
import './dc-analysis.css';
import type { AnalysisExecution } from './AnalysisRunner';

type Layer = { layer: string; z_mm: number; copper_um: number };
type Source = { id: string; layer: string; power_w: number; x_mm: number; y_mm: number; width_mm: number; height_mm: number };
export type AnalysisParameters = { dc_case_ids: string[]; layers: Layer[]; ambient_c: number; top_h_w_m2k: number; bottom_h_w_m2k: number; dielectric_k_xy: number; dielectric_k_z: number; copper_k: number; via_plating_um: number; mesh_step_mm: number; sources: Source[] };
type Conditions = { revision: string; fingerprint: string; parameters: AnalysisParameters; worker_available: boolean; execution?: AnalysisExecution; dc_cases: { id: string; name: string; net: string; temperature_c: number | null; layers: Layer[]; via_plating_um: number | null }[]; extensions: { extensions: { id: string; name: string; version: string }[] } };
type Cell = { layer_index: number; contours: number[][][]; temperature_c?: number; loss_w?: number };
type Report = { status: string; layers: string[]; cells: Cell[]; max_temperature_c: number; min_temperature_c: number; generated_w: number; rejected_w: number; energy_balance_error_w: number; nodes: number; mesh_step_mm: number; refinement: { within_tolerance: boolean; peak_difference_c: number; mean_difference_c: number }; warnings: string[]; dc_reports: { layers: string[]; result: { cells: Cell[]; copper_loss_w: number } }[] };
export type AnalysisJob = { id: string; extension: string; extension_version?: string; fingerprint: string; revision: string; status: string; created: number; stale?: boolean; parameters?: AnalysisParameters; result?: Report | null; error?: string | null };
const activeJob = (job: AnalysisJob | null) => !!job && ['queued', 'running'].includes(job.status);
const fmt = (n: number) => Number.isFinite(n) ? Number(n.toPrecision(5)).toString() : '—';
export function analysisOverlayIsCurrent(job: AnalysisJob | null, validatedKey: string | null, designKey: string, dirty: boolean) {
  return !!job && job.status === 'succeeded' && !job.stale && validatedKey === designKey && !dirty;
}
export function analysisColor(value: number, min: number, max: number) { return `hsl(${240 * (1 - Math.max(0, Math.min(1, max - min > Math.max(1e-6, Math.abs(max) * 1e-10) ? (value - min) / (max - min) : 0.5)))} 90% 50%)`; }

export function usePcbThermalAnalysis(projectId: string, designKey: string, flushPendingWrite: () => Promise<void>) {
  const uiText = useText();
  const [opened, setOpened] = useState(false);
  const [conditions, setConditions] = useState<Conditions | null>(null);
  const [draft, setDraft] = useState<AnalysisParameters | null>(null);
  const [dirty, setDirty] = useState(false);
  const [extension, setExtension] = useState('thermal-steady-2d5');
  const [jobs, setJobs] = useState<AnalysisJob[]>([]);
  const [job, setJob] = useState<AnalysisJob | null>(null);
  const [validatedKey, setValidatedKey] = useState<string | null>(null);
  const [visible, setVisible] = useState(true);
  const [layer, setLayer] = useState('front_copper');
  const [error, setError] = useState('');
  const [notice, setNotice] = useLocalizedMessage();
  const [busy, setBusy] = useState(false);
  const identity = useRef({ projectId, designKey, epoch: 0 });
  if (identity.current.projectId !== projectId) identity.current = { projectId, designKey, epoch: identity.current.epoch + 1 };
  identity.current.designKey = designKey;
  const epoch = identity.current.epoch;
  const mounted = useRef(true);
  const selection = useRef(0);
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}`;
  const valid = () => mounted.current && identity.current.epoch === epoch;
  async function request<T>(path: string, init?: RequestInit): Promise<T> {
    const response = await fetch(`${base}/analysis${path}`, init); if (!response.ok) throw await apiError(response); return response.json() as Promise<T>;
  }
  const post = (body: unknown): RequestInit => ({ method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  async function action<T>(fn: () => Promise<T>): Promise<T | undefined> { setBusy(true); setError(''); try { return await fn(); } catch (e) { if (valid()) setError(e instanceof Error ? e.message : String(e)); } finally { if (valid()) setBusy(false); } }
  async function load() {
    const [c, list] = await Promise.all([request<Conditions>('/conditions'), request<{ jobs: AnalysisJob[] }>('/jobs')]);
    if (!valid()) return;
    setConditions(c); setDraft(c.parameters); setDirty(false); setJobs(list.jobs.filter((j) => ['dc-loss', 'thermal-steady-2d5'].includes(j.extension))); setValidatedKey(null); setNotice(localized('ui.saved_settings_loaded'));
  }
  useEffect(() => { mounted.current = true; setConditions(null); setDraft(null); setDirty(false); setJob(null); setJobs([]); setValidatedKey(null); setError(''); setNotice(''); setBusy(false); selection.current++; return () => { mounted.current = false; selection.current++; }; }, [projectId]);
  useEffect(() => { setValidatedKey(null); }, [designKey]);
  useEffect(() => { if (opened && !conditions) void action(load); }, [opened, projectId]);
  async function choose(id: string) {
    const token = ++selection.current; setValidatedKey(null);
    await flushPendingWrite(); if (!valid() || token !== selection.current) return;
    const key = identity.current.designKey;
    const next = await request<AnalysisJob>(`/jobs/${encodeURIComponent(id)}`);
    if (!valid() || token !== selection.current) return;
    if (next.id !== id || !['thermal-steady-2d5', 'dc-loss'].includes(next.extension)) throw new Error(uiText('ui.this_result_is_not_a_thermal_or'));
    setJob(next); setExtension(next.extension); setVisible(!next.result || next.result.status === 'estimated');
    if (next.parameters) { setDraft(next.parameters); setDirty(false); }
    if (key === identity.current.designKey && !next.stale) setValidatedKey(key);
    rememberAnalysisResult(projectId, next);
    return next;
  }
  useEffect(() => {
    if (!activeJob(job)) return;
    let cancelled = false; let inFlight = false;
    const timer = window.setInterval(() => {
      if (inFlight || document.hidden) return; inFlight = true;
      const key = identity.current.designKey; const token = selection.current;
      void request<{ jobs: AnalysisJob[] }>('/jobs').then(async (list) => {
        if (cancelled || !valid()) return;
        setJobs(list.jobs.filter((j) => ['dc-loss', 'thermal-steady-2d5'].includes(j.extension)));
        if (activeJob(job)) {
          const summary = list.jobs.find((j) => j.id === job!.id);
          if (summary && summary.status !== job!.status) {
            const next = await request<AnalysisJob>(`/jobs/${job!.id}`);
            if (cancelled || !valid() || selection.current !== token) return;
            setJob(next);
            if (next.result && next.result.status !== 'estimated') setVisible(false);
            // A local edit during the request invalidates the displayed geometry.
            if (key === identity.current.designKey && !next.stale && validatedKey === key) setValidatedKey(key);
            else setValidatedKey(null);
          }
        }
      }).catch((e: Error) => { if (!cancelled && valid()) { setValidatedKey(null); setError(e.message); } }).finally(() => { inFlight = false; });
    }, 5000);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [opened, projectId, job?.id, job?.status, validatedKey]);
  function edit(p: AnalysisParameters) { setDraft(p); setDirty(true); setVisible(false); setValidatedKey(null); }
  async function save() {
    if (!draft) return;
    await flushPendingWrite(); if (!valid()) return;
    const current = await request<Conditions>('/conditions'); if (!valid()) return;
    await request('/conditions', { ...post({ expected_revision: current.revision, parameters: draft }), method: 'PUT' });
    if (valid()) { setConditions({ ...current, parameters: draft }); setDirty(false); setValidatedKey(null); setNotice(localized('ui.analysis_settings_saved')); }
  }
  async function submit() {
    if (!draft) return;
    await flushPendingWrite(); if (!valid()) return;
    const key = identity.current.designKey;
    const current = await request<Conditions>('/conditions'); if (!valid() || key !== identity.current.designKey) return;
    const queued = await request<{ id: string; reused?: boolean }>('/jobs', post({ expected_revision: current.revision, expected_fingerprint: current.fingerprint, extension, parameters: draft }));
    if (!valid()) return;
    selection.current++; const next = await request<AnalysisJob>(`/jobs/${queued.id}`);
    if (!valid()) return;
    setJob(next); setJobs((old) => [next, ...old.filter((j) => j.id !== next.id)]); setDirty(false); setVisible(true); setConditions(current); setValidatedKey(key === identity.current.designKey && !next.stale ? key : null); setNotice(queued.reused ? localized('ui.reused_a_job_with_the_same_design') : localized('ui.analysis_queued_with_a_snapshot_of_the'));
    rememberAnalysisResult(projectId, next);
  }
  async function cancel() { if (!job) return; await request(`/jobs/${job.id}/cancel`, post({})); await choose(job.id); }
  async function remove() { if (!job) return; await request(`/jobs/${job.id}`, { method: 'DELETE' }); if (valid()) { if (savedAnalysisResult(projectId)?.id === job.id) rememberAnalysisResult(projectId, null); setJobs((old) => old.filter((j) => j.id !== job.id)); setJob(null); setValidatedKey(null); } }
  function download() { if (job) downloadJson(job, `analysis-${job.id}.json`); }
  const current = analysisOverlayIsCurrent(job, validatedKey, designKey, dirty);
  return { projectId, opened, setOpened, conditions, draft, edit, dirty, extension, setExtension, jobs, job, current, visible, setVisible, layer, setLayer, busy, error, notice, cancelSelection: () => { selection.current++; setVisible(false); }, load: () => action(load), save: () => action(save), submit: () => action(submit), choose: (id: string) => action(() => choose(id)), cancel: () => action(cancel), remove: () => action(remove), download };
}
type State = ReturnType<typeof usePcbThermalAnalysis>;
function Field({ label, value, change }: { label: string; value: number; change: (n: number) => void }) { return <label>{label}<input type="number" step="any" value={Number.isFinite(value) ? value : ''} onChange={(e) => change(e.target.value === '' ? NaN : Number(e.target.value))} /></label>; }
export function thermalOverlayData(s: State) {
  const r = s.job?.result;
  if (!r) return { cells: [] as Cell[], min: 0, max: 0, unit: '°C' };
  const thermal = s.job?.extension === 'thermal-steady-2d5';
  const cells = thermal ? r.cells.filter((c) => r.layers[c.layer_index] === s.layer) : r.dc_reports.flatMap((r) => r.result.cells.filter((c) => r.layers[c.layer_index] === s.layer));
  const values = cells.map((c) => thermal ? c.temperature_c! : c.loss_w!);
  return { cells, min: values.length ? Math.min(...values) : 0, max: values.length ? Math.max(...values) : 0, unit: thermal ? '°C' : 'W / cell' };
}
export function PcbThermalPanel({ state: s }: { state: State }) {
  const uiText = useText();
  const statusLabel: Record<string, string> = { queued: uiText('ui.queued_2'), running: uiText('ui.running_2'), succeeded: uiText('ui.completed'), failed: uiText('ui.failed'), cancelled: uiText('ui.cancelled_2') };
  const p = s.draft; const r = s.job?.result; const data = thermalOverlayData(s);
  const change = (key: keyof AnalysisParameters, value: number) => p && s.edit({ ...p, [key]: value });
  return <details className="pcb-dc-panel pcb-thermal-panel" open={s.opened} onToggle={(e) => s.setOpened(e.currentTarget.open)}>
    <summary>{uiText('ui.dc_loss_and_thermal_analysis')}</summary>
    <details><summary>{uiText('ui.thermal_model_assumptions')}</summary><p>{uiText('ui.computes_the_steady_state_board_temperature_enter')}</p><p>{uiText('ui.heat_sources_use_dc_losses_at_a')}</p></details>
    <button disabled={s.busy} onClick={() => void s.load()}>{uiText('ui.reload_analysis_settings')}</button>
    {s.conditions?.execution?.mode === 'disabled' && <p role="alert">{uiText('ui.new_analyses_are_disabled')}</p>}
    <label>{uiText('ui.analysis_history')}<select value={s.job?.id ?? ''} disabled={s.busy} onChange={(e) => e.target.value && void s.choose(e.target.value)}><option value="">{uiText('ui.select_a_result')}</option>{s.jobs.map((j) => <option key={j.id} value={j.id}>{new Date(j.created * 1000).toLocaleString(uiText('ui.en_us'))} · {localizedResultAdapter(j.extension, uiText)?.name ?? j.extension} · {statusLabel[j.status] ?? j.status}</option>)}</select></label>
    {p && <fieldset disabled={s.busy}>
      <legend>{uiText('ui.analysis_settings')} {s.dirty ? uiText('ui.unsaved') : ''}</legend>
      <label>{uiText('ui.analysis_target')}<select value={s.extension} onChange={(e) => s.setExtension(e.target.value)}>{s.conditions?.extensions.extensions.filter((e) => ['dc-loss', 'thermal-steady-2d5'].includes(e.id)).map((e) => <option key={e.id} value={e.id}>{localizedResultAdapter(e.id, uiText)?.name ?? e.name}</option>)}</select></label>
      <fieldset><legend>{uiText('ui.dc_loss_inputs')}</legend><p>{uiText('ui.save_the_source_and_loads_in_dc')}</p>
        {s.conditions?.dc_cases.map((c) => <label key={c.id}><input type="checkbox" checked={p.dc_case_ids.includes(c.id)} onChange={(e) => s.edit({ ...p, dc_case_ids: e.target.checked ? [...p.dc_case_ids, c.id] : p.dc_case_ids.filter((id) => id !== c.id) })} />{c.name} / {c.net} / {c.temperature_c ?? uiText('ui.not_set')} °C</label>)}
        {p.dc_case_ids.length > 0 && <button onClick={() => { const c = s.conditions?.dc_cases.find((c) => c.id === p.dc_case_ids[0]); if (c && c.layers.every((l) => l.z_mm != null && l.copper_um != null) && c.via_plating_um != null) s.edit({ ...p, layers: c.layers, via_plating_um: c.via_plating_um }); }}>{uiText('ui.copy_layer_stack_from_selected_dc_case')}</button>}
      </fieldset>
      <Field label={uiText('ui.ambient_temperature_c')} value={p.ambient_c} change={(v) => change('ambient_c', v)} />
      <Field label={uiText('ui.top_convection_w_m_k')} value={p.top_h_w_m2k} change={(v) => change('top_h_w_m2k', v)} />
      <Field label={uiText('ui.bottom_convection_w_m_k')} value={p.bottom_h_w_m2k} change={(v) => change('bottom_h_w_m2k', v)} />
      <Field label={uiText('ui.in_plane_substrate_thermal_conductivity_w_m')} value={p.dielectric_k_xy} change={(v) => change('dielectric_k_xy', v)} />
      <Field label={uiText('ui.through_plane_substrate_thermal_conductivity_w_m')} value={p.dielectric_k_z} change={(v) => change('dielectric_k_z', v)} />
      <Field label={uiText('ui.copper_thermal_conductivity_w_m_k')} value={p.copper_k} change={(v) => change('copper_k', v)} />
      <Field label={uiText('ui.hole_plating_thickness_m')} value={p.via_plating_um} change={(v) => change('via_plating_um', v)} />
      <Field label={uiText('ui.coarse_mesh_spacing_mm_also_tested_at')} value={p.mesh_step_mm} change={(v) => change('mesh_step_mm', v)} />
      <fieldset><legend>{uiText('ui.layer_stack_copper_center_elevation')}</legend>{p.layers.map((l, i) => <div key={l.layer}><strong>{l.layer}</strong><Field label={`${l.layer} z mm`} value={l.z_mm} change={(z_mm) => s.edit({ ...p, layers: p.layers.map((a, j) => i === j ? { ...a, z_mm } : a) })} /><Field label={uiText('ui.0_copper_thickness_m', l.layer)} value={l.copper_um} change={(copper_um) => s.edit({ ...p, layers: p.layers.map((a, j) => i === j ? { ...a, copper_um } : a) })} /></div>)}</fieldset>
      <fieldset><legend>{uiText('ui.component_heat_transferred_to_the_board')}</legend><p>{uiText('ui.enter_the_rectangle_center_in_absolute_pcb')}</p>
        {p.sources.map((source, i) => <fieldset key={source.id}><legend>{source.id}</legend>
          <label>{uiText('ui.heat_source_layer')}<select value={source.layer} onChange={(e) => s.edit({ ...p, sources: p.sources.map((a, j) => i === j ? { ...a, layer: e.target.value } : a) })}>{p.layers.map((l) => <option key={l.layer}>{l.layer}</option>)}</select></label>
          {([['power_w', uiText('ui.heat_transferred_to_board_w')], ['x_mm', uiText('ui.center_x_mm')], ['y_mm', uiText('ui.center_y_mm')], ['width_mm', uiText('ui.width_mm')], ['height_mm', uiText('ui.height_mm')]] as const).map(([key, label]) => <Field key={key} label={label} value={source[key]} change={(v) => s.edit({ ...p, sources: p.sources.map((a, j) => i === j ? { ...a, [key]: v } : a) })} />)
          }<button onClick={() => s.edit({ ...p, sources: p.sources.filter((_, j) => i !== j) })}>{uiText('ui.remove_heat_source')}</button>
        </fieldset>)}
        <button onClick={() => s.edit({ ...p, sources: [...p.sources, { id: `heat-${Date.now()}`, layer: p.layers[0]?.layer ?? 'front_copper', power_w: 0.1, x_mm: 0, y_mm: 0, width_mm: 2, height_mm: 2 }] })}>{uiText('ui.add_heat_source')}</button>
      </fieldset>
      <div className="pcb-dc-actions"><button onClick={() => void s.save()}>{uiText('ui.save_analysis_settings')}</button><button disabled={s.conditions?.execution?.mode === 'disabled'} data-analysis-run onClick={() => void s.submit()}>{uiText('ui.run_analysis_job')}</button></div>
    </fieldset>}
    {s.error && <p role="alert">{s.error}</p>}{s.notice && <p>{s.notice}</p>}

    {s.job && <div className="pcb-analysis-result" aria-live="polite"><p>{uiText('ui.job')} {statusLabel[s.job.status] ?? s.job.status} · {s.job.extension}</p>
      {activeJob(s.job) && <button disabled={s.busy} onClick={() => void s.cancel()}>{uiText('ui.cancel_analysis')}</button>}
      {s.job.error && <p role="alert">{s.job.error}</p>}
      {r && <>
        <p>{r.status === 'estimated' ? uiText('ui.estimate_within_mesh_comparison_limits') : uiText('ui.unverified_result_check_the_mesh_and_model')}</p>
        {!s.current && <p className="pcb-dc-warning">{uiText('ui.board_overlay_hidden_because_the_design_or')}</p>}
        {s.job.extension === 'thermal-steady-2d5' ? <><p>{uiText('ui.maximum')} {fmt(r.max_temperature_c)} {uiText('ui.c_minimum')} {fmt(r.min_temperature_c)} °C</p><p>{uiText('ui.generated')} {fmt(r.generated_w)} {uiText('ui.w_rejected')} {fmt(r.rejected_w)} W<br />{uiText('ui.heat_balance_error')} {fmt(r.energy_balance_error_w)} W</p><p>{uiText('ui.peak_temperature_change_after_refinement')} {fmt(r.refinement.peak_difference_c)} °C<br />{r.nodes} {uiText('ui.nodes')} {fmt(r.mesh_step_mm)} mm</p>{r.warnings.map((w) => <p className="pcb-dc-warning" key={w}>{w}</p>)}</> : <p>{uiText('ui.total_dc_loss')} {fmt(r.dc_reports.reduce((a, r) => a + r.result.copper_loss_w, 0))} W</p>}
        <label>{uiText('ui.display_layer')}<select value={s.layer} onChange={(e) => s.setLayer(e.target.value)}>{s.job.parameters?.layers.map((l) => <option key={l.layer}>{l.layer}</option>)}</select></label>
        <label><input type="checkbox" checked={s.visible} disabled={!s.current} onChange={(e) => s.setVisible(e.target.checked)} />{r.status === 'estimated' ? uiText('ui.show_on_pcb') : uiText('ui.show_unverified_estimate_on_pcb')}</label>
        {s.visible && s.current && <div className="pcb-dc-legend"><div /><span>{fmt(data.min)} → {fmt(data.max)} {data.unit}</span></div>}

        <details><summary>{uiText('ui.settings_saved_with_this_result')}</summary><pre className="pcb-analysis-parameters">{JSON.stringify(s.job.parameters, null, 2)}</pre></details>
        <button onClick={s.download}>{uiText('ui.settings_and_results_json')}</button>
      </>}
      {!activeJob(s.job) && <button disabled={s.busy} onClick={() => void s.remove()}>{uiText('ui.delete_this_job')}</button>}
    </div>}
  </details>;
}
export function PcbThermalOverlay({ state: s }: { state: State }) {
  const uiText = useText();
  if (!s.current || !s.visible || !s.job?.result) return null;
  const data = thermalOverlayData(s); const thermal = s.job.extension === 'thermal-steady-2d5';
  return <g className="pcb-thermal-overlay" pointerEvents="none" opacity={s.job.result.status === 'estimated' ? 0.72 : 0.4} aria-label={thermal ? uiText('ui.pcb_temperature_distribution') : uiText('ui.pcb_loss_distribution')}>{data.cells.map((c, i) => <path key={i} d={c.contours.map((p) => `M${p.map(([x, y]) => `${x},${y}`).join(' L')} Z`).join(' ')} fillRule="evenodd" fill={analysisColor(thermal ? c.temperature_c! : c.loss_w!, data.min, data.max)} />)}</g>;
}
