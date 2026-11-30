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
  const [hover, setHover] = useState('');
  const modal = useRef<HTMLDialogElement>(null);
  const plot = <svg viewBox="0 0 420 245" role="img" aria-label="遠方界の全球分布">
      <text x="42" y="15">相対電界 −40 → 0 dB（ピーク基準）</text>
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
    <button onClick={() => modal.current?.showModal()}>遠方界マップを拡大</button>
    <dialog ref={modal} className="pcb-emc-dialog" aria-label="遠方界マップ拡大">
      <button onClick={() => modal.current?.close()}>閉じる</button>
      <h3>{s.frequency_mhz} MHz · 距離 {r.distance_m} m</h3>
      <p>最大電界 {fmt(s.peak_e_dbuv_m)} dBµV/m · {fmt(s.peak_e_rms_v_m)} V/m RMS</p>
      {plot}
      <p>θ: 表面法線 +Z からの角度。φ: +PCB X から −PCB Y へ。<br />{meshCheckLabel(r.convergence.mesh_check)}。EMC規格の合否判定ではありません。</p>
    </dialog>
    <figcaption>{hover || 'θ: 表面法線 +Z からの角度。φ: +PCB X から −PCB Y へ。'}<br />距離 {r.distance_m} m · 各周波数は独立した単一周波数励振です。</figcaption>
  </figure>;
}
// The owning project workspace is keyed by project ID; outstanding responses are discarded
// on unmount. A design edit invalidates results immediately, before HTTP polling.
export function usePcbEmcAnalysis({ projectId, designKey, flushPendingWrite }: { projectId: string; designKey: string; flushPendingWrite: () => Promise<void> }) {
  const [opened, setOpened] = useState(false); const [conditions, setConditions] = useState<Conditions | null>(null);
  const [draft, setDraft] = useState<EmcParameters | null>(null); const [dirty, setDirty] = useState(false);
  const [jobs, setJobs] = useState<Job[]>([]); const [job, setJob] = useState<Job | null>(null);
  const [busy, setBusy] = useState(false); const [error, setError] = useState(''); const [notice, setNotice] = useState('');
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
    if (next.id !== id || next.extension !== EXTENSION) throw new Error('この結果は放射解析ではありません。');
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
    if (run && !(Number.isFinite(draft.port.aperture_mm) && draft.port.aperture_mm! >= 0.1 && draft.port.aperture_mm! <= 10)) throw new Error('給電面の一辺を0.1〜10 mmで指定してください。');
    if (!alive.current || before !== key.current) throw new Error('設計が変わりました。再実行してください。');
    const data = { expected_revision: c.revision, expected_fingerprint: c.fingerprint, extension: EXTENSION, parameters: draft };
    if (run) { const queued = await request<{ id: string; reused?: boolean }>('/jobs', body(data)); if (alive.current) { await choose(queued.id); setNotice(queued.reused ? '同じ設計・条件のジョブを再利用しました。' : '設計と条件を固定して解析を受け付けました。'); } }
    else { await request('/conditions', body(data, 'PUT')); if (alive.current) { setDirty(false); setNotice('EMC解析条件を保存しました。'); } }
  }
  function download() { if (!job) return; const url = URL.createObjectURL(new Blob([JSON.stringify(job, null, 2)], { type: 'application/json' })); const a = document.createElement('a'); a.href = url; a.download = `emc-${job.id}.json`; a.click(); URL.revokeObjectURL(url); }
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
  const { opened, setOpened, conditions, dirty, jobs, job, busy, error, notice, frequency, setFrequency, valid, p, r, sample, edit, download } = s;
  return <details className="pcb-dc-panel pcb-emc-panel" open={opened} onToggle={(e) => setOpened(e.currentTarget.open)}>
    <summary>電磁解析の条件</summary>
    <details><summary>放射モデルの前提</summary><p>裸基板をFDTDで計算します。銅箔は完全導体、誘電体は一定物性です。筐体・ケーブル・部品内部は対象外です。</p></details>
    <button disabled={busy} onClick={() => void s.load()}>EMC条件を再読込</button>
    {conditions?.execution?.mode === 'disabled' && <p role="alert">新規解析は無効です。</p>}
    <label>EMC解析履歴<select disabled={busy} value={job?.id ?? ''} onChange={(e) => e.target.value && void s.choose(e.target.value)}><option value="">結果を選択</option>{jobs.map((j) => <option key={j.id} value={j.id}>{new Date(j.created * 1000).toLocaleString()} · {j.status}</option>)}</select></label>
    {p && <fieldset disabled={busy}><legend>EMC条件 {dirty ? '· 未保存' : ''}</legend>
      <fieldset><legend>垂直励振ポート</legend><p>信号層と参照層が重なる位置をPCB座標で指定します。</p>
        {(['signal_net', 'reference_net'] as const).map((k) => <label key={k}>{k === 'signal_net' ? '信号ネット名' : '参照ネット名'}<input value={p.port[k]} onChange={(e) => edit({ ...p, port: { ...p.port, [k]: e.target.value } })} /></label>)}
        {(['signal_layer', 'reference_layer'] as const).map((k) => <label key={k}>{k === 'signal_layer' ? '信号層' : '参照層'}<select value={p.port[k]} onChange={(e) => edit({ ...p, port: { ...p.port, [k]: e.target.value } })}>{p.layers.map((l) => <option key={l.layer}>{l.layer}</option>)}</select></label>)}
        {([['x_mm', 'ポート X mm'], ['y_mm', 'ポート Y mm'], ['resistance_ohm', '基準インピーダンス Ω'], ['incident_power_w', '入射電力 W / 周波数']] as const).map(([k, label]) => <Field key={k} label={label} value={p.port[k]} onChange={(v) => edit({ ...p, port: { ...p.port, [k]: v } })} />)}
        <Field label="給電面の一辺 mm" value={p.port.aperture_mm ?? NaN} onChange={(v) => edit({ ...p, port: { ...p.port, aperture_mm: v } })} />
        <p>正方形の給電面全体を両層の銅箔に収めてください。</p>
        {p.port.aperture_mm == null && <p className="pcb-dc-warning">旧条件は幅ゼロの点給電です。給電面の寸法を指定して再計算してください。</p>}
      </fieldset>
      <fieldset><legend>出力ポート</legend>
        <label><input type="checkbox" checked={!!p.output_xy_mm} onChange={e => edit({ ...p,
          output_xy_mm: e.target.checked ? [p.port.x_mm + 5, p.port.y_mm] : null,
          mesh_convergence: e.target.checked ? { ...(p.mesh_convergence ?? defaultMeshStudy), enabled: false } : p.mesh_convergence,
        })}/>2ポートで透過特性を計算</label>
        {p.output_xy_mm && <>
          <p>入力と同じ信号・参照層、ネット、ポート寸法で {p.port.resistance_ohm} Ω 終端します。</p>
          <Field label="出力 X mm" value={p.output_xy_mm[0]} onChange={x => edit({...p, output_xy_mm:[x,p.output_xy_mm![1]]})}/>
          <Field label="出力 Y mm" value={p.output_xy_mm[1]} onChange={y => edit({...p, output_xy_mm:[p.output_xy_mm![0],y]})}/>
        </>}
      </fieldset>
      <fieldset><legend>周波数 MHz（昇順・最大9点）</legend>{p.frequencies_mhz.map((f, i) => <div key={i}><Field label={`周波数 ${i + 1} MHz`} value={f} onChange={(v) => edit({ ...p, frequencies_mhz: p.frequencies_mhz.map((a, j) => j === i ? v : a) })} /><button disabled={p.frequencies_mhz.length === 1} onClick={() => edit({ ...p, frequencies_mhz: p.frequencies_mhz.filter((_, j) => j !== i) })}>周波数を削除</button></div>)}<button disabled={p.frequencies_mhz.length >= 9} onClick={() => edit({ ...p, frequencies_mhz: [...p.frequencies_mhz, p.frequencies_mhz[p.frequencies_mhz.length - 1] + 100] })}>周波数を追加</button></fieldset>
      <fieldset><legend>層構成・誘電体</legend>{p.layers.map((l, i) => <div key={l.layer}><Field label={`${l.layer} z mm`} value={l.z_mm} onChange={(v) => edit({ ...p, layers: p.layers.map((a, j) => i === j ? { ...a, z_mm: v } : a) })} />{i < p.dielectrics.length && <><Field label="次の層までの比誘電率 εr" value={p.dielectrics[i].epsilon_r} onChange={(v) => edit({ ...p, dielectrics: p.dielectrics.map((a, j) => j === i ? { ...a, epsilon_r: v } : a) })} /><Field label="誘電体の導電率 S/m" value={p.dielectrics[i].conductivity_s_m} onChange={(v) => edit({ ...p, dielectrics: p.dielectrics.map((a, j) => j === i ? { ...a, conductivity_s_m: v } : a) })} /></>}</div>)}</fieldset>
      {([['mesh_step_mm', '初期メッシュ mm'], ['air_padding_mm', '空気領域の余白 mm（PMLは外側）'], ['distance_m', '遠方界の距離 m'], ['max_timesteps', '最大時間ステップ'], ['end_criteria', '終了エネルギー比'], ['via_plating_um', '穴のめっき厚 µm']] as const).filter(([k]) => k !== 'distance_m' || !p.output_xy_mm).map(([k, label]) => <Field key={k} label={label} value={p[k]} onChange={(v) => edit({ ...p, [k]: v })} />)}
      <label hidden={!!p.output_xy_mm}>角度刻み<select value={p.angular_step_deg} onChange={(e) => edit({ ...p, angular_step_deg: Number(e.target.value) })}>{[5, 10, 15, 30].map((v) => <option key={v} value={v}>{v}°</option>)}</select></label>
      <fieldset hidden={!!p.output_xy_mm}><legend>メッシュ収束の自動確認</legend>
        <label><input type="checkbox" checked={p.mesh_convergence?.enabled ?? false} onChange={(e) => edit({ ...p, mesh_convergence: { ...(p.mesh_convergence ?? defaultMeshStudy), enabled: e.target.checked } })} />自動メッシュ比較を行う</label>
        {p.mesh_convergence?.enabled && <>
          <label>最大計算段階<select value={p.mesh_convergence.max_levels} onChange={(e) => edit({ ...p, mesh_convergence: { ...p.mesh_convergence!, max_levels: Number(e.target.value) } })}>{[3, 4, 5, 6].map((v) => <option key={v} value={v}>{v} 段階</option>)}</select></label>
          <label>細分化倍率<select value={p.mesh_convergence.refinement_factor} onChange={(e) => edit({ ...p, mesh_convergence: { ...p.mesh_convergence!, refinement_factor: Number(e.target.value) } })}>{[1.25, 1.5, 2].map((v) => <option key={v} value={v}>{v} 倍</option>)}</select></label>
          <Field label={`計算時間の上限 秒（300〜${Math.min(43200, (conditions?.execution?.max_runtime_seconds ?? 43260) - 60)}・終了処理60秒は別枠）`} value={p.mesh_convergence.time_budget_seconds ?? 1800} onChange={(v) => edit({ ...p, mesh_convergence: { ...p.mesh_convergence!, time_budget_seconds: v } })} />
          <details><summary>メッシュの停止条件</summary><p>全周波数で2回続けて収束基準を満たすと終了します。各段階の上限は1,200万セルです。上限に達した場合は、最後に完了した段階の結果を使います。</p></details>
        </>}
      </fieldset>

      <div className="pcb-dc-actions"><button onClick={() => void s.save()}>EMC条件を保存</button><button disabled={conditions?.execution?.mode === 'disabled'} data-analysis-run onClick={() => void s.submit()}>{p.output_xy_mm ? '2ポート解析を実行' : '放射解析を実行'}</button></div>
    </fieldset>}
    {error && <p role="alert">{error}</p>}{notice && <p>{notice}</p>}

    {job && <div aria-live="polite"><p>ジョブ: {job.status}</p>{job.error && <p role="alert">{job.error}</p>}{active(job) && <button disabled={busy} onClick={() => void s.cancel()}>EMC解析を中止</button>}
      {active(job) && job.progress && <EmcConvergence progress={job.progress} />}
      {r && sample && <><EmcConvergence check={r.convergence.mesh_check} frequencyMhz={sample.frequency_mhz} />{!valid && <p role="alert">履歴表示：現在の設計・編集中の条件には対応していません。</p>}
        <label>結果の周波数<select value={frequency} onChange={(e) => setFrequency(Number(e.target.value))}>{r.samples.map((s, i) => <option key={i} value={i}>{s.frequency_mhz} MHz</option>)}</select></label>
        {r.field_plane ? <Spectrum samples={r.samples} selected={frequency} select={setFrequency}/> : <><p>最大電界 {fmt(sample.peak_e_dbuv_m)} dBµV/m · {fmt(sample.peak_e_rms_v_m)} V/m RMS<br />方向 θ {sample.peak_theta_deg}° / φ {sample.peak_phi_deg}° · 距離 {r.distance_m} m</p>
        <FarFieldPlot report={r} sample={sample} />
        <p>放射電力 {fmt(sample.radiated_power_w)} W / 受入電力 {fmt(sample.accepted_power_w)} W<br />放射効率 {fmt(sample.radiation_efficiency * 100)}% · 指向性 {fmt(sample.directivity_dbi)} dBi<br />S11 {fmt(sample.s11_db)} dB · 全球積分誤差 {fmt(sample.pattern_power_relative_error * 100)}%<br />{r.mesh.cells.toLocaleString()} セル · 最小刻み {fmt(r.mesh.min_step_mm)} mm</p></>}
        {r.warnings.map((w) => <p className="pcb-dc-warning" key={w}>{w}</p>)}
        <details><summary>この結果の保存条件・ソルバー診断</summary><pre className="pcb-analysis-parameters">{JSON.stringify(job.parameters, null, 2)}{'\n'}{r.convergence.solver_log_tail}</pre></details><button onClick={download}>EMC条件・結果JSON</button>
      </>}
      {!active(job) && <button disabled={busy} onClick={() => void s.remove()}>EMCジョブを削除</button>}
    </div>}
  </details>;
}
