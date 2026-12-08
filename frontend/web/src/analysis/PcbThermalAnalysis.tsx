import { useLocalizedMessage, useText } from '../common/language';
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
    setConditions(c); setDraft(c.parameters); setDirty(false); setJobs(list.jobs.filter((j) => ['dc-loss', 'thermal-steady-2d5'].includes(j.extension))); setValidatedKey(null); setNotice(['保存条件を読み込みました。', 'Saved settings loaded.']);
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
    if (next.id !== id || !['thermal-steady-2d5', 'dc-loss'].includes(next.extension)) throw new Error(uiText('この結果は温度・DC損失解析ではありません。', 'This result is not a thermal or DC loss analysis.'));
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
    if (valid()) { setConditions({ ...current, parameters: draft }); setDirty(false); setValidatedKey(null); setNotice(['解析条件を保存しました。', 'Analysis settings saved.']); }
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
    setJob(next); setJobs((old) => [next, ...old.filter((j) => j.id !== next.id)]); setDirty(false); setVisible(true); setConditions(current); setValidatedKey(key === identity.current.designKey && !next.stale ? key : null); setNotice(queued.reused ? ['同じ設計・条件のジョブを再利用しました。', 'Reused a job with the same design and settings.'] : ['設計と条件を固定して解析を受け付けました。', 'Analysis queued with a snapshot of the design and settings.']);
    rememberAnalysisResult(projectId, next);
  }
  async function cancel() { if (!job) return; await request(`/jobs/${job.id}/cancel`, post({})); await choose(job.id); }
  async function remove() { if (!job) return; await request(`/jobs/${job.id}`, { method: 'DELETE' }); if (valid()) { if (savedAnalysisResult(projectId)?.id === job.id) rememberAnalysisResult(projectId, null); setJobs((old) => old.filter((j) => j.id !== job.id)); setJob(null); setValidatedKey(null); } }
  function download() { if (!job) return; const url = URL.createObjectURL(new Blob([JSON.stringify(job, null, 2)], { type: 'application/json' })); const a = document.createElement('a'); a.href = url; a.download = `analysis-${job.id}.json`; a.click(); URL.revokeObjectURL(url); }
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
  const statusLabel: Record<string, string> = { queued: uiText('待機中', 'Queued'), running: uiText('計算中', 'Running'), succeeded: uiText('完了', 'Completed'), failed: uiText('失敗', 'Failed'), cancelled: uiText('中止', 'Cancelled') };
  const p = s.draft; const r = s.job?.result; const data = thermalOverlayData(s);
  const change = (key: keyof AnalysisParameters, value: number) => p && s.edit({ ...p, [key]: value });
  return <details className="pcb-dc-panel pcb-thermal-panel" open={s.opened} onToggle={(e) => s.setOpened(e.currentTarget.open)}>
    <summary>{uiText('DC損失・熱解析', 'DC loss and thermal analysis')}</summary>
    <details><summary>{uiText('熱モデルの前提', 'Thermal model assumptions')}</summary><p>{uiText('基板の定常温度を計算します。層厚・材料・対流係数には実際の値を入力してください。部品の接合温度、放射、気流、ヒートシンクは対象外です。', 'Computes the steady-state board temperature. Enter actual layer thicknesses, material properties and convection coefficients. The model excludes junction temperature, radiation, airflow and heat sinks.')}</p><p>{uiText('熱源には固定温度でのDC損失を使います。', 'Heat sources use DC losses at a fixed temperature.')}</p></details>
    <button disabled={s.busy} onClick={() => void s.load()}>{uiText('解析条件を再読込', 'Reload analysis settings')}</button>
    {s.conditions?.execution?.mode === 'disabled' && <p role="alert">{uiText('新規解析は無効です。', 'New analyses are disabled.')}</p>}
    <label>{uiText('解析履歴', 'Analysis history')}<select value={s.job?.id ?? ''} disabled={s.busy} onChange={(e) => e.target.value && void s.choose(e.target.value)}><option value="">{uiText('結果を選択', 'Select a result')}</option>{s.jobs.map((j) => <option key={j.id} value={j.id}>{new Date(j.created * 1000).toLocaleString(uiText('ja-JP', 'en-US'))} · {localizedResultAdapter(j.extension, uiText)?.name ?? j.extension} · {statusLabel[j.status] ?? j.status}</option>)}</select></label>
    {p && <fieldset disabled={s.busy}>
      <legend>{uiText('解析条件', 'Analysis settings')} {s.dirty ? uiText('· 未保存', '· Unsaved') : ''}</legend>
      <label>{uiText('計算対象', 'Analysis target')}<select value={s.extension} onChange={(e) => s.setExtension(e.target.value)}>{s.conditions?.extensions.extensions.filter((e) => ['dc-loss', 'thermal-steady-2d5'].includes(e.id)).map((e) => <option key={e.id} value={e.id}>{localizedResultAdapter(e.id, uiText)?.name ?? e.name}</option>)}</select></label>
      <fieldset><legend>{uiText('DC損失入力', 'DC loss inputs')}</legend><p>{uiText('先に「DC解析」で電源・負荷を保存します。各ネット1条件。戻り経路は別途指定してください。', 'Save the source and loads in DC analysis first. Select one case per net and specify the return path separately.')}</p>
        {s.conditions?.dc_cases.map((c) => <label key={c.id}><input type="checkbox" checked={p.dc_case_ids.includes(c.id)} onChange={(e) => s.edit({ ...p, dc_case_ids: e.target.checked ? [...p.dc_case_ids, c.id] : p.dc_case_ids.filter((id) => id !== c.id) })} />{c.name} / {c.net} / {c.temperature_c ?? uiText('未設定', 'Not set')} °C</label>)}
        {p.dc_case_ids.length > 0 && <button onClick={() => { const c = s.conditions?.dc_cases.find((c) => c.id === p.dc_case_ids[0]); if (c && c.layers.every((l) => l.z_mm != null && l.copper_um != null) && c.via_plating_um != null) s.edit({ ...p, layers: c.layers, via_plating_um: c.via_plating_um }); }}>{uiText('選択DC条件の層構成をコピー', 'Copy layer stack from selected DC case')}</button>}
      </fieldset>
      <Field label={uiText('周囲温度 °C', 'Ambient temperature (°C)')} value={p.ambient_c} change={(v) => change('ambient_c', v)} />
      <Field label={uiText('表面対流 W/(m²·K)', 'Top convection (W/(m²·K))')} value={p.top_h_w_m2k} change={(v) => change('top_h_w_m2k', v)} />
      <Field label={uiText('裏面対流 W/(m²·K)', 'Bottom convection (W/(m²·K))')} value={p.bottom_h_w_m2k} change={(v) => change('bottom_h_w_m2k', v)} />
      <Field label={uiText('基板材 面内熱伝導率 W/(m·K)', 'In-plane substrate thermal conductivity (W/(m·K))')} value={p.dielectric_k_xy} change={(v) => change('dielectric_k_xy', v)} />
      <Field label={uiText('基板材 層間熱伝導率 W/(m·K)', 'Through-plane substrate thermal conductivity (W/(m·K))')} value={p.dielectric_k_z} change={(v) => change('dielectric_k_z', v)} />
      <Field label={uiText('銅 熱伝導率 W/(m·K)', 'Copper thermal conductivity (W/(m·K))')} value={p.copper_k} change={(v) => change('copper_k', v)} />
      <Field label={uiText('穴のめっき厚 µm', 'Hole plating thickness (µm)')} value={p.via_plating_um} change={(v) => change('via_plating_um', v)} />
      <Field label={uiText('粗メッシュ mm（比較用に半分でも計算）', 'Coarse mesh spacing (mm, also tested at half spacing)')} value={p.mesh_step_mm} change={(v) => change('mesh_step_mm', v)} />
      <fieldset><legend>{uiText('層構成 · 銅箔中心の z', 'Layer stack · copper center elevation')}</legend>{p.layers.map((l, i) => <div key={l.layer}><strong>{l.layer}</strong><Field label={`${l.layer} z mm`} value={l.z_mm} change={(z_mm) => s.edit({ ...p, layers: p.layers.map((a, j) => i === j ? { ...a, z_mm } : a) })} /><Field label={uiText(`${l.layer} 銅厚 µm`, `${l.layer} copper thickness (µm)`)} value={l.copper_um} change={(copper_um) => s.edit({ ...p, layers: p.layers.map((a, j) => i === j ? { ...a, copper_um } : a) })} /></div>)}</fieldset>
      <fieldset><legend>{uiText('基板へ入る部品発熱', 'Component heat transferred to the board')}</legend><p>{uiText('矩形中心はPCB絶対座標 mm。部品の総消費電力ではなく、基板へ伝わる電力を入力します。', 'Enter the rectangle center in absolute PCB coordinates (mm) and the power transferred into the board, which can differ from total component dissipation.')}</p>
        {p.sources.map((source, i) => <fieldset key={source.id}><legend>{source.id}</legend>
          <label>{uiText('発熱層', 'Heat source layer')}<select value={source.layer} onChange={(e) => s.edit({ ...p, sources: p.sources.map((a, j) => i === j ? { ...a, layer: e.target.value } : a) })}>{p.layers.map((l) => <option key={l.layer}>{l.layer}</option>)}</select></label>
          {([['power_w', uiText('基板への発熱 W', 'Heat transferred to board (W)')], ['x_mm', uiText('中心 X mm', 'Center X (mm)')], ['y_mm', uiText('中心 Y mm', 'Center Y (mm)')], ['width_mm', uiText('幅 mm', 'Width (mm)')], ['height_mm', uiText('高さ mm', 'Height (mm)')]] as const).map(([key, label]) => <Field key={key} label={label} value={source[key]} change={(v) => s.edit({ ...p, sources: p.sources.map((a, j) => i === j ? { ...a, [key]: v } : a) })} />)
          }<button onClick={() => s.edit({ ...p, sources: p.sources.filter((_, j) => i !== j) })}>{uiText('発熱源を削除', 'Remove heat source')}</button>
        </fieldset>)}
        <button onClick={() => s.edit({ ...p, sources: [...p.sources, { id: `heat-${Date.now()}`, layer: p.layers[0]?.layer ?? 'front_copper', power_w: 0.1, x_mm: 0, y_mm: 0, width_mm: 2, height_mm: 2 }] })}>{uiText('発熱源を追加', 'Add heat source')}</button>
      </fieldset>
      <div className="pcb-dc-actions"><button onClick={() => void s.save()}>{uiText('解析条件を保存', 'Save analysis settings')}</button><button disabled={s.conditions?.execution?.mode === 'disabled'} data-analysis-run onClick={() => void s.submit()}>{uiText('解析ジョブを実行', 'Run analysis job')}</button></div>
    </fieldset>}
    {s.error && <p role="alert">{s.error}</p>}{s.notice && <p>{s.notice}</p>}

    {s.job && <div className="pcb-analysis-result" aria-live="polite"><p>{uiText('ジョブ:', 'Job:')} {statusLabel[s.job.status] ?? s.job.status} · {s.job.extension}</p>
      {activeJob(s.job) && <button disabled={s.busy} onClick={() => void s.cancel()}>{uiText('解析を中止', 'Cancel analysis')}</button>}
      {s.job.error && <p role="alert">{s.job.error}</p>}
      {r && <>
        <p>{r.status === 'estimated' ? uiText('メッシュ比較基準内の推定結果', 'Estimate within mesh comparison limits') : uiText('未検証結果：メッシュ・モデル範囲を確認してください', 'Unverified result. Check the mesh and model assumptions.')}</p>
        {!s.current && <p className="pcb-dc-warning">{uiText('現在の設計・条件に対する有効性を確認できません。基板表示を停止しています。履歴から再選択すると再確認します。', 'Board overlay hidden because the design or settings may have changed. Select the result in history to check it again.')}</p>}
        {s.job.extension === 'thermal-steady-2d5' ? <><p>{uiText('最高', 'Maximum')} {fmt(r.max_temperature_c)} {uiText('°C / 最低', '°C / Minimum')} {fmt(r.min_temperature_c)} °C</p><p>{uiText('発熱', 'Generated')} {fmt(r.generated_w)} {uiText('W / 放熱', 'W / Rejected')} {fmt(r.rejected_w)} W<br />{uiText('熱収支誤差', 'Heat balance error')} {fmt(r.energy_balance_error_w)} W</p><p>{uiText('細分化による最高温度差', 'Peak temperature change after refinement')} {fmt(r.refinement.peak_difference_c)} °C<br />{r.nodes} {uiText('節点 ·', 'nodes ·')} {fmt(r.mesh_step_mm)} mm</p>{r.warnings.map((w) => <p className="pcb-dc-warning" key={w}>{w}</p>)}</> : <p>{uiText('総DC損失', 'Total DC loss')} {fmt(r.dc_reports.reduce((a, r) => a + r.result.copper_loss_w, 0))} W</p>}
        <label>{uiText('表示層', 'Display layer')}<select value={s.layer} onChange={(e) => s.setLayer(e.target.value)}>{s.job.parameters?.layers.map((l) => <option key={l.layer}>{l.layer}</option>)}</select></label>
        <label><input type="checkbox" checked={s.visible} disabled={!s.current} onChange={(e) => s.setVisible(e.target.checked)} />{r.status === 'estimated' ? uiText('PCBに表示', 'Show on PCB') : uiText('PCBに未検証の参考値を表示', 'Show unverified estimate on PCB')}</label>
        {s.visible && s.current && <div className="pcb-dc-legend"><div /><span>{fmt(data.min)} → {fmt(data.max)} {data.unit}</span></div>}

        <details><summary>{uiText('この結果の保存条件', 'Settings saved with this result')}</summary><pre className="pcb-analysis-parameters">{JSON.stringify(s.job.parameters, null, 2)}</pre></details>
        <button onClick={s.download}>{uiText('条件・結果JSON', 'Settings and results JSON')}</button>
      </>}
      {!activeJob(s.job) && <button disabled={s.busy} onClick={() => void s.remove()}>{uiText('このジョブを削除', 'Delete this job')}</button>}
    </div>}
  </details>;
}
export function PcbThermalOverlay({ state: s }: { state: State }) {
  const uiText = useText();
  if (!s.current || !s.visible || !s.job?.result) return null;
  const data = thermalOverlayData(s); const thermal = s.job.extension === 'thermal-steady-2d5';
  return <g className="pcb-thermal-overlay" pointerEvents="none" opacity={s.job.result.status === 'estimated' ? 0.72 : 0.4} aria-label={thermal ? uiText('PCB温度分布', 'PCB temperature distribution') : uiText('PCB損失分布', 'PCB loss distribution')}>{data.cells.map((c, i) => <path key={i} d={c.contours.map((p) => `M${p.map(([x, y]) => `${x},${y}`).join(' L')} Z`).join(' ')} fillRule="evenodd" fill={analysisColor(thermal ? c.temperature_c! : c.loss_w!, data.min, data.max)} />)}</g>;
}
