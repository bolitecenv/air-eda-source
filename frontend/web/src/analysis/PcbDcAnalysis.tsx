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
  useEffect(() => { sequence.current++; setJob(null); setReport((old) => { if (old) setNotice(['設計が変わったため結果を消去しました。条件を再読み込みして解析してください。', 'The design changed. Reload the settings and run the analysis again.']); return null; }); }, [designKey]);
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
        if (!cancelled && d.fingerprint !== report.fingerprint) { sequence.current++; setReport(null); setNotice(['サーバーの設計・ライブラリーが変わりました。結果は無効です。', 'The design or library on the server changed. This result is out of date.']); }
      }).catch(() => { if (!cancelled) { sequence.current++; setReport(null); setNotice(['結果の最新性を確認できないため表示を停止しました。', 'The result is hidden because its validity could not be confirmed.']); } });
    }, 5000);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [report, base]);
  function edit(next: Case) { sequence.current++; setJob(null); setDraft(next); setDirty(true); setReport(null); setNotice(['条件を変更しました。再解析してください。', 'Settings changed. Run the analysis again.']); }
  function choose(id: string) { sequence.current++; setJob(null); setDraft(conditions?.cases.find((c) => c.id === id) ?? null); setDirty(false); setReport(null); setNotice(''); }
  function addCase() {
    edit({ id: `dc-${Date.now()}`, name: uiText('DC条件', 'DC case'), net: '', source: null, loads: [], layers: (conditions?.copper_layers ?? []).map((layer) => ({ layer, copper_um: null, z_mm: null })), temperature_c: null, via_plating_um: null, mesh_step_mm: null });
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
    setConditions({ ...conditions, revision: data.revision, cases: data.cases }); setDraft(data.cases.find((c) => c.id === draft.id) ?? null); setDirty(false); setNotice(['条件を保存しました。', 'Settings saved.']);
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
      setNotice(['保存条件・設計が更新されました。更新された条件を確認して再解析してください。', 'The saved settings or design changed. Review the settings and run the analysis again.']); return;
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
    if (latest.fingerprint !== result.fingerprint || stable(latest.cases.find((c) => c.id === expectedDraft.id)) !== stable(expectedDraft)) { setNotice(['解析中に設計が変わりました。再解析してください。', 'The design changed during analysis. Run it again.']); return; }
    setVisible(result.status === 'estimated'); setLayer(result.layers[0] ?? 'front_copper'); setReport(result);
  }
  async function selectJob(id: string, token = ++sequence.current): Promise<DcJob | null> {
    const response = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/analysis/jobs/${encodeURIComponent(id)}`);
    if (!response.ok) throw await apiError(response);
    const next = await response.json() as DcJob;
    if (!active() || sequence.current !== token) return null;
    if (next.extension !== 'dc-current-voltage') throw new Error(uiText('DC電流・電圧降下の結果ではありません。', 'This result is not a DC current and voltage drop analysis.'));
    setJob(next); setReport(null);
    rememberAnalysisResult(projectId, { id, extension: next.extension });
    if (next.stale) { setNotice(['設計が変わったため結果は表示できません。再解析してください。', 'The design changed. Run the analysis again to view a current result.']); return next; }
    if (next.status === 'succeeded' && next.result) {
      const current = await fetch(base);
      if (!current.ok) throw await apiError(current);
      const latest = await current.json() as Conditions;
      if (!active() || sequence.current !== token) return null;
      if (latest.fingerprint !== next.fingerprint || stable(latest.cases.find(c => c.id === next.parameters.case_id)) !== stable(next.result.case)) {
        setNotice(['設計・条件が更新されました。再解析してください。', 'The design or settings changed. Run the analysis again.']); return null;
      }
      setReport(next.result); setVisible(next.result.status === 'estimated');
      setLayer(next.result.layers[0] ?? 'front_copper');
      setDraft(latest.cases.find(c => c.id === next.parameters.case_id) ?? null); setDirty(false);
      setNotice(['PCでのDC解析が完了しました。', 'DC analysis completed on your computer.']);
    } else if (next.status === 'failed') setError(next.error || uiText('PCでの解析に失敗しました。', 'Analysis failed on your computer.'));
    else if (next.status === 'queued') setNotice(conditions?.execution?.mode === 'desktop' ? ['計算開始を待っています。', 'Waiting for computation to start.'] : ['PCの接続・計算開始を待っています。', 'Waiting for the computer to connect and start computation.']);
    else if (next.status === 'running') setNotice([(conditions?.execution?.mode === 'desktop' ? desktopComputer() : 'PC') + 'でDC解析を計算中です。', 'Running DC analysis on your computer.']);
    else setNotice(['解析を中止しました。', 'Analysis cancelled.']);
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
  return <label>{label}<input type="number" step="any" value={value ?? ''} onChange={(e) => onChange(numberOrNull(e.target.value))} placeholder={uiText('未設定', 'Not set')} /></label>;
}
export function PcbDcPanel({ state: s, autoSave = false }: { state: State; autoSave?: boolean }) {
  const uiText = useText();
  const c = s.draft;
  const pads = s.conditions?.pads.filter((p) => p.net === c?.net) ?? [];
  const padOptions = <><option value="">{uiText('物理パッドを選択', 'Select a physical pad')}</option>{pads.map((p) => <option key={p.key} value={p.key}>{p.refdes}.{p.pin} · {p.side} ({format(p.x / 10)}, {format(p.y / 10)}) mm · {p.component_path}</option>)}</>;
  const padName = (key: string) => { const p = s.conditions?.pads.find((p) => p.key === key); return p ? `${p.refdes}.${p.pin} (${p.side})` : uiText('パッド欠落', 'Missing pad'); };
  return <details className="pcb-dc-panel" open={s.opened} onToggle={(e) => s.setOpened(e.currentTarget.open)}>
    <summary>{uiText('DC電流・電圧降下', 'DC current and voltage drop')}</summary>
    <details><summary>{uiText('DCモデルの前提', 'DC model assumptions')}</summary><p>{uiText('電源1点と定電流負荷を指定します。帰路は理想基準電位、パッドとビアランドは等電位と仮定します。接触抵抗と自己発熱は対象外です。', 'Specify one voltage source and constant-current loads. The return path is an ideal reference, and pads and via lands are equipotential. The model excludes contact resistance and self-heating.')}</p><p>{uiText('銅の抵抗率は20 °Cで1.7241×10⁻⁸ Ω·m、温度係数は0.00393/°Cです。', 'Copper resistivity is 1.7241×10⁻⁸ Ω·m at 20 °C, with a temperature coefficient of 0.00393/°C.')}</p></details>
    {s.error ? <p role="alert">{s.error}</p> : null}{s.notice ? <p role="status">{s.notice}</p> : null}
    {s.job && ['queued', 'running'].includes(s.job.status) && <button type="button" disabled={s.busy} onClick={() => void s.cancelJob()}>{uiText('DC解析を中止', 'Cancel DC analysis')}</button>}
    <div className="pcb-dc-actions"><button type="button" disabled={s.busy} onClick={() => void s.load()}>{uiText('条件を再読み込み', 'Reload settings')}</button><button type="button" disabled={s.busy || !s.conditions} onClick={s.addCase}>{uiText('新しい解析条件', 'New analysis case')}</button></div>
    <label>{uiText('保存条件', 'Saved case')}<select value={c?.id ?? ''} disabled={s.busy} onChange={(e) => s.choose(e.target.value)}><option value="">{uiText('条件を選択', 'Select a case')}</option>{s.conditions?.cases.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</select></label>
    {c ? <fieldset disabled={s.busy}><legend>{uiText('電源・負荷条件', 'Source and load settings')}</legend>
      <label>{uiText('条件名', 'Case name')}<input value={c.name} onChange={(e) => s.edit({ ...c, name: e.target.value })} /></label>
      <label>{uiText('解析ネット', 'Net to analyze')}<select value={c.net} onChange={(e) => s.edit({ ...c, net: e.target.value, source: null, loads: [] })}><option value="">{uiText('ネットを選択', 'Select a net')}</option>{[...new Set(s.conditions?.pads.map((p) => p.net).filter((n): n is string => Boolean(n)))].sort().map((n) => <option key={n}>{n}</option>)}</select></label>
      <label>{uiText('電源パッド', 'Source pad')}<select value={c.source?.pad_key ?? ''} onChange={(e) => s.edit({ ...c, source: { pad_key: e.target.value, voltage_v: c.source?.voltage_v ?? 0 } })}>{padOptions}</select></label>
      <Numeric label={uiText('電源電圧 V', 'Source voltage (V)')} value={c.source?.voltage_v ?? null} onChange={(v) => s.edit({ ...c, source: { pad_key: c.source?.pad_key ?? '', voltage_v: v ?? 0 } })} />
      {c.loads.map((l, i) => <fieldset key={l.id}><legend>{uiText('負荷', 'Load')} {i + 1}</legend><label>{uiText('負荷パッド', 'Load pad')}<select value={l.pad_key} onChange={(e) => s.edit({ ...c, loads: c.loads.map((item, j) => j === i ? { ...item, pad_key: e.target.value } : item) })}>{padOptions}</select></label><Numeric label={uiText(`負荷 ${i + 1} 電流 A`, `Load ${i + 1} current (A)`)} value={l.current_a} onChange={(v) => s.edit({ ...c, loads: c.loads.map((item, j) => j === i ? { ...item, current_a: v ?? 0 } : item) })} /><Numeric label={uiText(`負荷 ${i + 1} 最低電圧 V（任意）`, `Load ${i + 1} minimum voltage (V, optional)`)} value={l.min_voltage_v} onChange={(v) => s.edit({ ...c, loads: c.loads.map((item, j) => j === i ? { ...item, min_voltage_v: v } : item) })} /><button type="button" onClick={() => s.edit({ ...c, loads: c.loads.filter((_, j) => j !== i) })}>{uiText('この負荷を削除', 'Remove this load')}</button></fieldset>)}
      <button type="button" onClick={() => s.edit({ ...c, loads: [...c.loads, { id: `load-${Date.now()}`, pad_key: '', current_a: 0, min_voltage_v: null }] })}>{uiText('負荷を追加', 'Add load')}</button>
      <Numeric label={uiText('銅箔の固定温度 °C', 'Fixed copper temperature (°C)')} value={c.temperature_c} onChange={(v) => s.edit({ ...c, temperature_c: v })} />
      {c.layers.map((l, i) => <fieldset key={l.layer}><legend>{l.layer}</legend><Numeric label={uiText(`${l.layer} 銅厚 µm`, `${l.layer} copper thickness (µm)`)} value={l.copper_um} onChange={(v) => s.edit({ ...c, layers: c.layers.map((item, j) => j === i ? { ...item, copper_um: v } : item) })} /><Numeric label={uiText(`${l.layer} 層高さ mm`, `${l.layer} elevation (mm)`)} value={l.z_mm} onChange={(v) => s.edit({ ...c, layers: c.layers.map((item, j) => j === i ? { ...item, z_mm: v } : item) })} /></fieldset>)}
      <Numeric label={uiText('ビア・PTHめっき厚 µm', 'Via and PTH plating thickness (µm)')} value={c.via_plating_um} onChange={(v) => s.edit({ ...c, via_plating_um: v })} />
      <Numeric label={uiText('粗メッシュ刻み mm', 'Coarse mesh spacing (mm)')} value={c.mesh_step_mm} onChange={(v) => s.edit({ ...c, mesh_step_mm: v })} />

      <button type="button" disabled={!s.dirty} onClick={() => void s.save()}>{uiText('DC条件を保存', 'Save DC case')}</button>
      <button type="button" data-analysis-run aria-label={uiText('DC分布を解析', 'Analyze DC distribution')} disabled={(!autoSave && s.dirty) || s.conditions?.execution?.mode === 'disabled' || !!s.job && ['queued', 'running'].includes(s.job.status)} onClick={() => void (autoSave ? s.saveAndAnalyze() : s.analyze())}>{s.busy ? uiText('解析中…', 'Analyzing…') : autoSave ? uiText('解析する', 'Run analysis') : uiText('DC分布を解析', 'Analyze DC distribution')}</button>
    </fieldset> : null}
    {s.report ? <div className="pcb-dc-results" aria-label={uiText('DC解析結果', 'DC analysis results')}><h5>{s.report.status === 'estimated' ? uiText('抵抗メッシュ概算結果', 'Resistive mesh estimate') : uiText('未検証・解析未完了', 'Unverified or incomplete analysis')}</h5>{s.report.reason ? <p role="alert">{s.report.reason}</p> : null}{s.report.note ? <p>{s.report.note}</p> : null}
      {s.report.result ? <><p>{s.report.result.nodes}{uiText('節点 ·', 'nodes ·')} {s.report.result.mesh_step_mm} mm · {s.report.result.iterations}{uiText('反復', 'iterations')}</p><table><thead><tr><th>{uiText('端子', 'Terminal')}</th><th>A</th><th>V</th><th>{uiText('降下mV', 'Drop (mV)')}</th></tr></thead><tbody>{[s.report.result.source, ...s.report.result.loads].map((t, i) => <tr key={t.pad_key}><th>{i === 0 ? uiText('電源', 'Source') : t.id} {padName(t.pad_key)}</th><td>{format(t.current_a)}</td><td>{format(t.voltage_v)}</td><td>{format(t.drop_mv ?? 0)}{t.nonpositive_voltage ? uiText(' ⚠ 指定負荷を維持できません', ' ⚠ Cannot sustain the specified load') : t.below_limit ? uiText(' ⚠ 最低電圧未達', ' ⚠ Below minimum voltage') : ''}</td></tr>)}</tbody></table>
      <p>{uiText('銅損失', 'Copper loss')} {format(s.report.result.copper_loss_w)} {uiText('W · KCL残差', 'W · KCL residual')} {format(s.report.result.max_kcl_residual_a)} {uiText('A · 電力収支誤差', 'A · Power balance error')} {format(s.report.result.power_balance_error_w)} W</p>
      {s.report.result.warnings.map((w) => <p key={w} className="pcb-dc-warning">{w}</p>)}
      {s.report.refinement ? <details><summary>{uiText('粗・細メッシュの負荷電圧差', 'Load voltage difference between coarse and fine meshes')}</summary><p>{uiText('許容差: 0.5 mV または 5%。電流密度ピークの収束を保証しません。', 'Tolerance is 0.5 mV or 5%. Peak current density may still change with refinement.')}</p>{s.report.refinement.loads.map((l) => <p key={l.load_id}>{l.load_id}: {format(l.coarse_drop_mv)} → {format(l.fine_drop_mv)} {uiText('mV、差', 'mV, difference')} {format(l.difference_mv)} mV ({format(l.relative_difference * 100)}%)</p>)}</details> : null}
      <details><summary>{uiText('ビア・PTHの電流', 'Via and PTH current')}</summary>{s.report.result.barrels.map((b, i) => <p key={i}>{b.id}: {format(b.current_a)} A / {format(b.drop_mv)} mV</p>)}</details>
      <label><input type="checkbox" checked={s.visible} onChange={(e) => s.setVisible(e.target.checked)} />{uiText('基板上に表示', 'Show on board')}{s.report.status === 'unverified' ? uiText('（未検証の参考値）', '(unverified estimate)') : ''}</label>
      <label>{uiText('表示量', 'Quantity')}<select value={s.metric} onChange={(e) => s.setMetric(e.target.value as State['metric'])}><option value="drop_mv">{uiText('電圧降下 mV', 'Voltage drop (mV)')}</option><option value="current_density_a_mm2">{uiText('面内電流密度 A/mm²', 'In-plane current density (A/mm²)')}</option><option value="voltage_v">{uiText('電位 V', 'Potential (V)')}</option><option value="loss_w">{uiText('局所損失 W / cell', 'Local loss (W/cell)')}</option></select></label>
      <label>{uiText('解析表示層', 'Analysis display layer')}<select value={s.layer} onChange={(e) => s.setLayer(e.target.value)}>{s.report.layers.map((l) => <option key={l}>{l}</option>)}</select></label>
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
  const uiText = useText(); const [min, max] = scale(s); return <div className="pcb-dc-legend"><div /><span>{format(min)} → {format(max)} {s.metric === 'drop_mv' ? 'mV' : s.metric === 'voltage_v' ? 'V' : s.metric === 'loss_w' ? 'W / cell' : 'A/mm²'}</span><small>{uiText('灰色は未解析領域', 'Gray indicates unanalyzed areas')}</small></div>; }
export function PcbDcOverlay({ state: s }: { state: State }) {
  const uiText = useText();
  if (!s.visible || !s.report?.result) return null;
  const [min, max] = scale(s);
  return <g className="pcb-dc-heatmap" aria-label={uiText('DC分布ヒートマップ', 'DC distribution heatmap')} pointerEvents="none">
    <g opacity={s.report.status === 'estimated' ? 0.75 : 0.4}>{s.report.result.cells.filter((c) => s.report!.layers[c.layer_index] === s.layer).map((c, i) => <path key={i} d={c.contours.map((p) => `M${p.map(([x, y]) => `${x},${y}`).join(' L')} Z`).join(' ')} fillRule="evenodd" fill={c.floating || c[s.metric] === null ? '#64748b' : color(c[s.metric]!, min, max)}><title>{c.floating ? uiText('浮遊銅箔・未解析', 'Floating copper, not analyzed') : c[s.metric] === null ? uiText('理想接点内は未評価', 'Ideal contacts are not evaluated') : `${format(c[s.metric]!)} ${s.metric}`}</title></path>)}</g>
  </g>;
}
