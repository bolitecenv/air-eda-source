import { localized } from '../common/catalog';
import { useLocalizedMessage, useText } from '../common/language';
import { downloadJson } from '../common/downloadFiles';
import { Spectrum, type FieldPlane, type PortSample } from './TwoPortResult';
import { useEffect, useRef, useState } from 'react';
import { apiError } from '../common/projectTransfer';
import './emc-analysis.css';
import type { AnalysisExecution } from './AnalysisRunner';
import { rememberAnalysisResult, savedAnalysisResult } from './analysisResults';
import { EmcConvergence, defaultMeshStudy, meshCheckLabel, type MeshCheck, type MeshProgress, type MeshStudyOptions } from './EmcConvergence';
const EXTENSION = 'emc-radiation-openems';
type Layer = { layer: string; z_mm: number; copper_um: number };
type Port = { signal_net: string; reference_net: string; signal_layer: string; reference_layer: string; x_mm: number; y_mm: number; resistance_ohm: number; incident_power_w: number; aperture_mm?: number | null };
export type EmcParameters = { layers: Layer[]; dielectrics: { epsilon_r: number; conductivity_s_m: number }[]; port: Port; output_xy_mm?: [number,number] | null; frequencies_mhz: number[]; mesh_step_mm: number; air_padding_mm: number; distance_m: number; angular_step_deg: number; max_timesteps: number; end_criteria: number; via_plating_um: number; mesh_convergence?: MeshStudyOptions | null };
type Conditions = { revision: string; fingerprint: string; parameters: EmcParameters; worker_available: boolean; execution?: AnalysisExecution };
type Sample = PortSample & { frequency_mhz: number; peak_e_rms_v_m: number; peak_e_dbuv_m: number; peak_theta_deg: number; peak_phi_deg: number; radiated_power_w: number; accepted_power_w: number; radiation_efficiency: number; directivity_dbi: number; s11_db: number; e_rms_v_m: number[][]; pattern_power_relative_error: number };
type Report = { field_plane?: FieldPlane; status: string; distance_m: number; theta_deg: number[]; phi_deg: number[]; samples: Sample[]; warnings: string[]; mesh: { cells: number; min_step_mm: number }; convergence: { solver_log_tail: string; mesh_check?: MeshCheck } };
type Job = { id: string; extension: string; status: string; created: number; fingerprint: string; stale?: boolean; parameters?: EmcParameters; result?: Report; error?: string; progress?: MeshProgress };
const active = (j: Job | null) => !!j && ['queued', 'running'].includes(j.status);
const fmt = (n: number) => Number.isFinite(n) ? Number(n.toPrecision(5)).toString() : '—';
export function relativeFieldDb(value: number, peak: number) { return peak > 0 && value > 0 ? Math.max(-40, Math.min(0, 20 * Math.log10(value / peak))) : -40; }
function Field({ label, value, onChange }: { label: string; value: number; onChange: (v: number) => void }) {
  return <label>{label}<input type="number" step="any" value={Number.isFinite(value) ? value : ''} onChange={(e) => onChange(e.target.value === '' ? NaN : Number(e.target.value))} /></label>;
}
export function FarFieldPlot({ report: r, sample: s }: { report: Report; sample: Sample }) {
  const uiText = useText();
  const [hover, setHover] = useState('');
  const modal = useRef<HTMLDialogElement>(null);
  const plot = <svg viewBox="0 0 420 245" role="img" aria-label={uiText('ui.full_sphere_far_field_pattern')}>
      <text x="42" y="15">{uiText('ui.relative_electric_field_40_to_0_db')}</text>
      {r.theta_deg.map((theta, i) => r.phi_deg.map((phi, j) => {
        const v = s.e_rms_v_m[i][j]; const db = relativeFieldDb(v, s.peak_e_rms_v_m);
        const half = (r.theta_deg[1] ?? 10) / 2; const top = Math.max(0, theta - half); const bottom = Math.min(180, theta + half);
        return <rect key={`${i}-${j}`} x={42 + phi} y={30 + top} width={360 / r.phi_deg.length + 0.2} height={bottom - top + 0.2} fill={`hsl(${240 * -db / 40} 85% 50%)`} onMouseEnter={() => setHover(`θ ${theta}° / φ ${phi}° · ${fmt(v)} V/m RMS`)}><title>{`θ ${theta}° / φ ${phi}°: ${fmt(v)} V/m RMS`}</title></rect>;
      }))}
      {[0, 90, 180].map((n) => <text key={n} x="6" y={35 + n}>{n}°</text>)}
      {[0, 90, 180, 270, 360].map((n) => <text key={n} textAnchor="middle" x={42 + n} y="228">{n}°</text>)}
      <text x="208" y="244">φ</text>
    </svg>;
  return <figure className="pcb-emc-map">
    {plot}
    <button onClick={() => modal.current?.showModal()}>{uiText('ui.enlarge_far_field_map')}</button>
    <dialog ref={modal} className="pcb-emc-dialog" aria-label={uiText('ui.expanded_far_field_map')}>
      <button onClick={() => modal.current?.close()}>{uiText('ui.close')}</button>
      <h3>{s.frequency_mhz} {uiText('ui.mhz_distance')} {r.distance_m} m</h3>
      <p>{uiText('ui.peak_electric_field')} {fmt(s.peak_e_dbuv_m)} dBµV/m · {fmt(s.peak_e_rms_v_m)} V/m RMS</p>
      {plot}
      <p>{uiText('ui.is_measured_from_the_z_surface_normal')}<br />{meshCheckLabel(r.convergence.mesh_check, uiText)}{uiText('ui.emc_compliance_requires_a_separate_assessment')}</p>
    </dialog>
    <figcaption>{hover || uiText('ui.is_measured_from_the_z_surface_normal')}<br />{uiText('ui.distance')} {r.distance_m} {uiText('ui.m_each_frequency_uses_a_separate_single')}</figcaption>
  </figure>;
}
// The owning project workspace is keyed by project ID; outstanding responses are discarded
// on unmount. A design edit invalidates results immediately, before HTTP polling.
export function usePcbEmcAnalysis({ projectId, designKey, flushPendingWrite }: { projectId: string; designKey: string; flushPendingWrite: () => Promise<void> }) {
  const uiText = useText();
  const [opened, setOpened] = useState(false); const [conditions, setConditions] = useState<Conditions | null>(null);
  const [draft, setDraft] = useState<EmcParameters | null>(null); const [dirty, setDirty] = useState(false);
  const [jobs, setJobs] = useState<Job[]>([]); const [job, setJob] = useState<Job | null>(null);
  const [busy, setBusy] = useState(false); const [error, setError] = useState(''); const [notice, setNotice] = useLocalizedMessage();
  const [frequency, setFrequency] = useState(0); const [validatedKey, setValidatedKey] = useState<string | null>(null);
  const alive = useRef(true); const token = useRef(0); const key = useRef(designKey); key.current = designKey;
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}`;
  useEffect(() => { alive.current = true; return () => { alive.current = false; token.current++; }; }, []);
  useEffect(() => { setValidatedKey(null); }, [designKey]);
  async function request<T>(path: string, init?: RequestInit): Promise<T> { const response = await fetch(`${base}/analysis${path}`, init); if (!response.ok) throw await apiError(response); return response.json() as Promise<T>; }
  const body = (data: unknown, method = 'POST'): RequestInit => ({ method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(data) });
  async function action<T>(fn: () => Promise<T>): Promise<T | undefined> { setBusy(true); setError(''); try { return await fn(); } catch (e) { if (alive.current) setError(e instanceof Error ? e.message : String(e)); } finally { if (alive.current) setBusy(false); } }
  const getConditions = () => request<Conditions>(`/conditions?extension=${EXTENSION}`);
  async function load() { const [c, list] = await Promise.all([getConditions(), request<{ jobs: Job[] }>('/jobs')]); if (!alive.current) return; setConditions(c); setDraft(c.parameters); setDirty(false); setJobs(list.jobs.filter((j) => j.extension === EXTENSION)); setValidatedKey(null); }
  useEffect(() => { if (opened && !conditions) void action(load); }, [opened]);
  async function choose(id: string) {
    const t = ++token.current; setValidatedKey(null); await flushPendingWrite(); const before = key.current;
    const next = await request<Job>(`/jobs/${encodeURIComponent(id)}`);
    if (!alive.current || token.current !== t) return;
    if (next.id !== id || next.extension !== EXTENSION) throw new Error(uiText('ui.this_result_is_not_a_radiation_analysis'));
    setJob(next); setJobs((list) => [next, ...list.filter((j) => j.id !== next.id)]); setFrequency(0); if (next.parameters) setDraft(next.parameters); setDirty(false);
    if (key.current === before && !next.stale) setValidatedKey(before);
    rememberAnalysisResult(projectId, next);
    return next;
  }
  useEffect(() => {
    if (!active(job)) return; let stopped = false; let inFlight = false;
    const timer = window.setInterval(() => { if (inFlight || document.hidden) return; inFlight = true; const t = token.current;
      void request<{ jobs: Job[] }>('/jobs').then(async (list) => {
        if (stopped || !alive.current) return; setJobs(list.jobs.filter((j) => j.extension === EXTENSION));
        if (active(job)) { const next = await request<Job>(`/jobs/${job!.id}`); if (!stopped && alive.current && t === token.current) { setJob(next); if (next.stale) setValidatedKey(null); } }
      }).catch((e: Error) => { if (!stopped && alive.current) { setError(e.message); setValidatedKey(null); } }).finally(() => { inFlight = false; });
    }, 5000);
    return () => { stopped = true; window.clearInterval(timer); };
  }, [opened, job?.id, job?.status]);
  function edit(p: EmcParameters) { setDraft(p); setDirty(true); setValidatedKey(null); }
  async function saveOrRun(run: boolean) {
    if (!draft) return; await flushPendingWrite(); const before = key.current; const c = await getConditions();
    if (run && !(Number.isFinite(draft.port.aperture_mm) && draft.port.aperture_mm! >= 0.1 && draft.port.aperture_mm! <= 10)) throw new Error(uiText('ui.set_the_feed_face_side_length_between'));
    if (!alive.current || before !== key.current) throw new Error(uiText('ui.the_design_changed_run_the_analysis_again_2'));
    const data = { expected_revision: c.revision, expected_fingerprint: c.fingerprint, extension: EXTENSION, parameters: draft };
    if (run) { const queued = await request<{ id: string; reused?: boolean }>('/jobs', body(data)); if (alive.current) { await choose(queued.id); setNotice(queued.reused ? localized('ui.reused_a_job_with_the_same_design') : localized('ui.analysis_queued_with_a_snapshot_of_the')); } }
    else { await request('/conditions', body(data, 'PUT')); if (alive.current) { setDirty(false); setNotice(localized('ui.emc_settings_saved')); } }
  }
  function download() { if (job) downloadJson(job, `emc-${job.id}.json`); }
  const p = draft; const r = job?.result; const sample = r?.samples[frequency] ?? r?.samples[0];
  const valid = validatedKey === designKey && !dirty && !job?.stale;
  return { projectId, opened, setOpened, conditions, draft, dirty, jobs, job, busy, error, notice, frequency, setFrequency, valid, p, r, sample, edit,
    cancelSelection: () => { token.current++; }, load: () => action(load), choose: (id: string) => action(() => choose(id)),
    save: () => action(() => saveOrRun(false)), submit: () => action(() => saveOrRun(true)), download,
    cancel: () => action(async () => { if (!job) return; await request(`/jobs/${job.id}/cancel`, body({})); await choose(job.id); }),
    remove: () => action(async () => { if (!job) return; await request(`/jobs/${job.id}`, { method: 'DELETE' }); if (alive.current) { setJobs(list => list.filter(j => j.id !== job.id)); setJob(null); if (savedAnalysisResult(projectId)?.id === job.id) rememberAnalysisResult(projectId, null); } }),
  };
}
export type EmcState = ReturnType<typeof usePcbEmcAnalysis>;
export function PcbEmcPanel({ state: s }: { state: EmcState }) {
  const uiText = useText();
  const { opened, setOpened, conditions, dirty, jobs, job, busy, error, notice, frequency, setFrequency, valid, p, r, sample, edit, download } = s;
  return <details className="pcb-dc-panel pcb-emc-panel" open={opened} onToggle={(e) => setOpened(e.currentTarget.open)}>
    <summary>{uiText('ui.electromagnetic_analysis_settings')}</summary>
    <details><summary>{uiText('ui.radiation_model_assumptions')}</summary><p>{uiText('ui.fdtd_models_the_bare_board_with_perfectly')}</p></details>
    <button disabled={busy} onClick={() => void s.load()}>{uiText('ui.reload_emc_settings')}</button>
    {conditions?.execution?.mode === 'disabled' && <p role="alert">{uiText('ui.new_analyses_are_disabled')}</p>}
    <label>{uiText('ui.emc_analysis_history')}<select disabled={busy} value={job?.id ?? ''} onChange={(e) => e.target.value && void s.choose(e.target.value)}><option value="">{uiText('ui.select_a_result')}</option>{jobs.map((j) => <option key={j.id} value={j.id}>{new Date(j.created * 1000).toLocaleString(uiText('ui.en_us'))} · {j.status}</option>)}</select></label>
    {p && <fieldset disabled={busy}><legend>{uiText('ui.emc_settings')} {dirty ? uiText('ui.unsaved') : ''}</legend>
      <fieldset><legend>{uiText('ui.vertical_excitation_port')}</legend><p>{uiText('ui.enter_pcb_coordinates_where_the_signal_and')}</p>
        {(['signal_net', 'reference_net'] as const).map((k) => <label key={k}>{k === 'signal_net' ? uiText('ui.signal_net_name') : uiText('ui.reference_net_name')}<input value={p.port[k]} onChange={(e) => edit({ ...p, port: { ...p.port, [k]: e.target.value } })} /></label>)}
        {(['signal_layer', 'reference_layer'] as const).map((k) => <label key={k}>{k === 'signal_layer' ? uiText('ui.signal_layer') : uiText('ui.reference_layer')}<select value={p.port[k]} onChange={(e) => edit({ ...p, port: { ...p.port, [k]: e.target.value } })}>{p.layers.map((l) => <option key={l.layer}>{l.layer}</option>)}</select></label>)}
        {([['x_mm', uiText('ui.port_x_mm')], ['y_mm', uiText('ui.port_y_mm')], ['resistance_ohm', uiText('ui.reference_impedance')], ['incident_power_w', uiText('ui.incident_power_per_frequency_w')]] as const).map(([k, label]) => <Field key={k} label={label} value={p.port[k]} onChange={(v) => edit({ ...p, port: { ...p.port, [k]: v } })} />)}
        <Field label={uiText('ui.feed_face_side_length_mm')} value={p.port.aperture_mm ?? NaN} onChange={(v) => edit({ ...p, port: { ...p.port, aperture_mm: v } })} />
        <p>{uiText('ui.place_the_entire_square_feed_face_within')}</p>
        {p.port.aperture_mm == null && <p className="pcb-dc-warning">{uiText('ui.these_legacy_settings_use_a_zero_width')}</p>}
      </fieldset>
      <fieldset><legend>{uiText('ui.output_port')}</legend>
        <label><input type="checkbox" checked={!!p.output_xy_mm} onChange={e => edit({ ...p,
          output_xy_mm: e.target.checked ? [p.port.x_mm + 5, p.port.y_mm] : null,
          mesh_convergence: e.target.checked ? { ...(p.mesh_convergence ?? defaultMeshStudy), enabled: false } : p.mesh_convergence,
        })}/>{uiText('ui.calculate_two_port_transmission')}</label>
        {p.output_xy_mm && <>
          <p>{uiText('ui.uses_the_same_signal_and_reference_layers')} {p.port.resistance_ohm} {uiText('ui.termination')}</p>
          <Field label={uiText('ui.output_x_mm')} value={p.output_xy_mm[0]} onChange={x => edit({...p, output_xy_mm:[x,p.output_xy_mm![1]]})}/>
          <Field label={uiText('ui.output_y_mm')} value={p.output_xy_mm[1]} onChange={y => edit({...p, output_xy_mm:[p.output_xy_mm![0],y]})}/>
        </>}
      </fieldset>
      <fieldset><legend>{uiText('ui.frequencies_mhz_ascending_up_to_9')}</legend>{p.frequencies_mhz.map((f, i) => <div key={i}><Field label={uiText('ui.frequency_0_mhz', i + 1)} value={f} onChange={(v) => edit({ ...p, frequencies_mhz: p.frequencies_mhz.map((a, j) => j === i ? v : a) })} /><button disabled={p.frequencies_mhz.length === 1} onClick={() => edit({ ...p, frequencies_mhz: p.frequencies_mhz.filter((_, j) => j !== i) })}>{uiText('ui.remove_frequency')}</button></div>)}<button disabled={p.frequencies_mhz.length >= 9} onClick={() => edit({ ...p, frequencies_mhz: [...p.frequencies_mhz, p.frequencies_mhz[p.frequencies_mhz.length - 1] + 100] })}>{uiText('ui.add_frequency')}</button></fieldset>
      <fieldset><legend>{uiText('ui.layer_stack_and_dielectric')}</legend>{p.layers.map((l, i) => <div key={l.layer}><Field label={`${l.layer} z mm`} value={l.z_mm} onChange={(v) => edit({ ...p, layers: p.layers.map((a, j) => i === j ? { ...a, z_mm: v } : a) })} />{i < p.dielectrics.length && <><Field label={uiText('ui.relative_permittivity_to_next_layer_r')} value={p.dielectrics[i].epsilon_r} onChange={(v) => edit({ ...p, dielectrics: p.dielectrics.map((a, j) => j === i ? { ...a, epsilon_r: v } : a) })} /><Field label={uiText('ui.dielectric_conductivity_s_m')} value={p.dielectrics[i].conductivity_s_m} onChange={(v) => edit({ ...p, dielectrics: p.dielectrics.map((a, j) => j === i ? { ...a, conductivity_s_m: v } : a) })} /></>}</div>)}</fieldset>
      {([['mesh_step_mm', uiText('ui.initial_mesh_spacing_mm')], ['air_padding_mm', uiText('ui.air_margin_mm_outside_boundary_uses_pml')], ['distance_m', uiText('ui.far_field_distance_m')], ['max_timesteps', uiText('ui.maximum_time_steps')], ['end_criteria', uiText('ui.stopping_energy_ratio')], ['via_plating_um', uiText('ui.hole_plating_thickness_m')]] as const).filter(([k]) => k !== 'distance_m' || !p.output_xy_mm).map(([k, label]) => <Field key={k} label={label} value={p[k]} onChange={(v) => edit({ ...p, [k]: v })} />)}
      <label hidden={!!p.output_xy_mm}>{uiText('ui.angular_step')}<select value={p.angular_step_deg} onChange={(e) => edit({ ...p, angular_step_deg: Number(e.target.value) })}>{[5, 10, 15, 30].map((v) => <option key={v} value={v}>{v}°</option>)}</select></label>
      <fieldset hidden={!!p.output_xy_mm}><legend>{uiText('ui.automatic_mesh_convergence_check')}</legend>
        <label><input type="checkbox" checked={p.mesh_convergence?.enabled ?? false} onChange={(e) => edit({ ...p, mesh_convergence: { ...(p.mesh_convergence ?? defaultMeshStudy), enabled: e.target.checked } })} />{uiText('ui.compare_meshes_automatically')}</label>
        {p.mesh_convergence?.enabled && <>
          <label>{uiText('ui.maximum_refinement_levels')}<select value={p.mesh_convergence.max_levels} onChange={(e) => edit({ ...p, mesh_convergence: { ...p.mesh_convergence!, max_levels: Number(e.target.value) } })}>{[3, 4, 5, 6].map((v) => <option key={v} value={v}>{v} {uiText('ui.levels')}</option>)}</select></label>
          <label>{uiText('ui.refinement_factor')}<select value={p.mesh_convergence.refinement_factor} onChange={(e) => edit({ ...p, mesh_convergence: { ...p.mesh_convergence!, refinement_factor: Number(e.target.value) } })}>{[1.25, 1.5, 2].map((v) => <option key={v} value={v}>{v} {uiText('ui.value_4')}</option>)}</select></label>
          <Field label={uiText('ui.time_budget_in_seconds_300_0_plus', Math.min(43200, (conditions?.execution?.max_runtime_seconds ?? 43260) - 60))} value={p.mesh_convergence.time_budget_seconds ?? 1800} onChange={(v) => edit({ ...p, mesh_convergence: { ...p.mesh_convergence!, time_budget_seconds: v } })} />
          <details><summary>{uiText('ui.mesh_stopping_criteria')}</summary><p>{uiText('ui.stops_after_all_frequencies_pass_twice_in')}</p></details>
        </>}
      </fieldset>

      <div className="pcb-dc-actions"><button onClick={() => void s.save()}>{uiText('ui.save_emc_settings')}</button><button disabled={conditions?.execution?.mode === 'disabled'} data-analysis-run onClick={() => void s.submit()}>{p.output_xy_mm ? uiText('ui.run_two_port_analysis') : uiText('ui.run_radiation_analysis')}</button></div>
    </fieldset>}
    {error && <p role="alert">{error}</p>}{notice && <p>{notice}</p>}

    {job && <div aria-live="polite"><p>{uiText('ui.job')} {job.status}</p>{job.error && <p role="alert">{job.error}</p>}{active(job) && <button disabled={busy} onClick={() => void s.cancel()}>{uiText('ui.cancel_emc_analysis')}</button>}
      {active(job) && job.progress && <EmcConvergence progress={job.progress} />}
      {r && sample && <><EmcConvergence check={r.convergence.mesh_check} frequencyMhz={sample.frequency_mhz} />{!valid && <p role="alert">{uiText('ui.historical_result_for_an_earlier_design_or')}</p>}
        <label>{uiText('ui.result_frequency')}<select value={frequency} onChange={(e) => setFrequency(Number(e.target.value))}>{r.samples.map((s, i) => <option key={i} value={i}>{s.frequency_mhz} MHz</option>)}</select></label>
        {r.field_plane ? <Spectrum samples={r.samples} selected={frequency} select={setFrequency}/> : <><p>{uiText('ui.peak_electric_field')} {fmt(sample.peak_e_dbuv_m)} dBµV/m · {fmt(sample.peak_e_rms_v_m)} V/m RMS<br />{uiText('ui.direction')} {sample.peak_theta_deg}° / φ {sample.peak_phi_deg}{uiText('ui.distance_2')} {r.distance_m} m</p>
        <FarFieldPlot report={r} sample={sample} />
        <p>{uiText('ui.radiated_power_2')} {fmt(sample.radiated_power_w)} {uiText('ui.w_accepted_power')} {fmt(sample.accepted_power_w)} W<br />{uiText('ui.radiation_efficiency')} {fmt(sample.radiation_efficiency * 100)}{uiText('ui.directivity')} {fmt(sample.directivity_dbi)} dBi<br />S11 {fmt(sample.s11_db)} {uiText('ui.db_full_sphere_integration_error')} {fmt(sample.pattern_power_relative_error * 100)}%<br />{r.mesh.cells.toLocaleString(uiText('ui.en_us'))} {uiText('ui.cells_minimum_spacing')} {fmt(r.mesh.min_step_mm)} mm</p></>}
        {r.warnings.map((w) => <p className="pcb-dc-warning" key={w}>{w}</p>)}
        <details><summary>{uiText('ui.saved_settings_and_solver_diagnostics')}</summary><pre className="pcb-analysis-parameters">{JSON.stringify(job.parameters, null, 2)}{'\n'}{r.convergence.solver_log_tail}</pre></details><button onClick={download}>{uiText('ui.emc_settings_and_results_json')}</button>
      </>}
      {!active(job) && <button disabled={busy} onClick={() => void s.remove()}>{uiText('ui.delete_emc_job')}</button>}
    </div>}
  </details>;
}
