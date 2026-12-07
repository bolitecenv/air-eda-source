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
  const [conditions, setConditions] = useState<Conditions | null>(null);
  const [draft, setDraft] = useState<Case | null>(null);
  const [dirty, setDirty] = useState(false);
  const [job, setJob] = useState<DcJob | null>(null);
  const [report, setReport] = useState<DcReport | null>(null);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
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
  useEffect(() => { sequence.current++; setJob(null); setReport((old) => { if (old) setNotice('設計が変わったため結果を消去しました。条件を再読み込みして解析してください。'); return null; }); }, [designKey]);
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
        if (!cancelled && d.fingerprint !== report.fingerprint) { sequence.current++; setReport(null); setNotice('サーバーの設計・ライブラリーが変わりました。結果は無効です。'); }
      }).catch(() => { if (!cancelled) { sequence.current++; setReport(null); setNotice('結果の最新性を確認できないため表示を停止しました。'); } });
    }, 5000);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [report, base]);
  function edit(next: Case) { sequence.current++; setJob(null); setDraft(next); setDirty(true); setReport(null); setNotice('条件を変更しました。再解析してください。'); }
  function choose(id: string) { sequence.current++; setJob(null); setDraft(conditions?.cases.find((c) => c.id === id) ?? null); setDirty(false); setReport(null); setNotice(''); }
  function addCase() {
    edit({ id: `dc-${Date.now()}`, name: 'DC条件', net: '', source: null, loads: [], layers: (conditions?.copper_layers ?? []).map((layer) => ({ layer, copper_um: null, z_mm: null })), temperature_c: null, via_plating_um: null, mesh_step_mm: null });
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
    setConditions({ ...conditions, revision: data.revision, cases: data.cases }); setDraft(data.cases.find((c) => c.id === draft.id) ?? null); setDirty(false); setNotice('条件を保存しました。');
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
      setNotice('保存条件・設計が更新されました。更新された条件を確認して再解析してください。'); return;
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
    if (latest.fingerprint !== result.fingerprint || stable(latest.cases.find((c) => c.id === expectedDraft.id)) !== stable(expectedDraft)) { setNotice('解析中に設計が変わりました。再解析してください。'); return; }
    setVisible(result.status === 'estimated'); setLayer(result.layers[0] ?? 'front_copper'); setReport(result);
  }
  async function selectJob(id: string, token = ++sequence.current): Promise<DcJob | null> {
    const response = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/analysis/jobs/${encodeURIComponent(id)}`);
    if (!response.ok) throw await apiError(response);
    const next = await response.json() as DcJob;
    if (!active() || sequence.current !== token) return null;
    if (next.extension !== 'dc-current-voltage') throw new Error('DC電流・電圧降下の結果ではありません。');
    setJob(next); setReport(null);
    rememberAnalysisResult(projectId, { id, extension: next.extension });
    if (next.stale) { setNotice('設計が変わったため結果は表示できません。再解析してください。'); return next; }
    if (next.status === 'succeeded' && next.result) {
      const current = await fetch(base);
      if (!current.ok) throw await apiError(current);
      const latest = await current.json() as Conditions;
      if (!active() || sequence.current !== token) return null;
      if (latest.fingerprint !== next.fingerprint || stable(latest.cases.find(c => c.id === next.parameters.case_id)) !== stable(next.result.case)) {
        setNotice('設計・条件が更新されました。再解析してください。'); return null;
      }
      setReport(next.result); setVisible(next.result.status === 'estimated');
      setLayer(next.result.layers[0] ?? 'front_copper');
      setDraft(latest.cases.find(c => c.id === next.parameters.case_id) ?? null); setDirty(false);
      setNotice('PCでのDC解析が完了しました。');
    } else if (next.status === 'failed') setError(next.error || 'PCでの解析に失敗しました。');
    else if (next.status === 'queued') setNotice(conditions?.execution?.mode === 'desktop' ? '計算開始を待っています。' : 'PCの接続・計算開始を待っています。');
    else if (next.status === 'running') setNotice((conditions?.execution?.mode === 'desktop' ? desktopComputer() : 'PC') + 'でDC解析を計算中です。');
    else setNotice('解析を中止しました。');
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
  return <label>{label}<input type="number" step="any" value={value ?? ''} onChange={(e) => onChange(numberOrNull(e.target.value))} placeholder="未設定" /></label>;
}
export function PcbDcPanel({ state: s, autoSave = false }: { state: State; autoSave?: boolean }) {
  const c = s.draft;
  const pads = s.conditions?.pads.filter((p) => p.net === c?.net) ?? [];
  const padOptions = <><option value="">物理パッドを選択</option>{pads.map((p) => <option key={p.key} value={p.key}>{p.refdes}.{p.pin} · {p.side} ({format(p.x / 10)}, {format(p.y / 10)}) mm · {p.component_path}</option>)}</>;
  const padName = (key: string) => { const p = s.conditions?.pads.find((p) => p.key === key); return p ? `${p.refdes}.${p.pin} (${p.side})` : 'パッド欠落'; };
  return <details className="pcb-dc-panel" open={s.opened} onToggle={(e) => s.setOpened(e.currentTarget.open)}>
    <summary>DC電流・電圧降下</summary>
    <details><summary>DCモデルの前提</summary><p>電源1点と定電流負荷を指定します。帰路は理想基準電位、パッドとビアランドは等電位と仮定します。接触抵抗と自己発熱は対象外です。</p><p>銅の抵抗率は20 °Cで1.7241×10⁻⁸ Ω·m、温度係数は0.00393/°Cです。</p></details>
    {s.error ? <p role="alert">{s.error}</p> : null}{s.notice ? <p role="status">{s.notice}</p> : null}
    {s.job && ['queued', 'running'].includes(s.job.status) && <button type="button" disabled={s.busy} onClick={() => void s.cancelJob()}>DC解析を中止</button>}
    <div className="pcb-dc-actions"><button type="button" disabled={s.busy} onClick={() => void s.load()}>条件を再読み込み</button><button type="button" disabled={s.busy || !s.conditions} onClick={s.addCase}>新しい解析条件</button></div>
    <label>保存条件<select value={c?.id ?? ''} disabled={s.busy} onChange={(e) => s.choose(e.target.value)}><option value="">条件を選択</option>{s.conditions?.cases.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</select></label>
    {c ? <fieldset disabled={s.busy}><legend>電源・負荷条件</legend>
      <label>条件名<input value={c.name} onChange={(e) => s.edit({ ...c, name: e.target.value })} /></label>
      <label>解析ネット<select value={c.net} onChange={(e) => s.edit({ ...c, net: e.target.value, source: null, loads: [] })}><option value="">ネットを選択</option>{[...new Set(s.conditions?.pads.map((p) => p.net).filter((n): n is string => Boolean(n)))].sort().map((n) => <option key={n}>{n}</option>)}</select></label>
      <label>電源パッド<select value={c.source?.pad_key ?? ''} onChange={(e) => s.edit({ ...c, source: { pad_key: e.target.value, voltage_v: c.source?.voltage_v ?? 0 } })}>{padOptions}</select></label>
      <Numeric label="電源電圧 V" value={c.source?.voltage_v ?? null} onChange={(v) => s.edit({ ...c, source: { pad_key: c.source?.pad_key ?? '', voltage_v: v ?? 0 } })} />
      {c.loads.map((l, i) => <fieldset key={l.id}><legend>負荷 {i + 1}</legend><label>負荷パッド<select value={l.pad_key} onChange={(e) => s.edit({ ...c, loads: c.loads.map((item, j) => j === i ? { ...item, pad_key: e.target.value } : item) })}>{padOptions}</select></label><Numeric label={`負荷 ${i + 1} 電流 A`} value={l.current_a} onChange={(v) => s.edit({ ...c, loads: c.loads.map((item, j) => j === i ? { ...item, current_a: v ?? 0 } : item) })} /><Numeric label={`負荷 ${i + 1} 最低電圧 V（任意）`} value={l.min_voltage_v} onChange={(v) => s.edit({ ...c, loads: c.loads.map((item, j) => j === i ? { ...item, min_voltage_v: v } : item) })} /><button type="button" onClick={() => s.edit({ ...c, loads: c.loads.filter((_, j) => j !== i) })}>この負荷を削除</button></fieldset>)}
      <button type="button" onClick={() => s.edit({ ...c, loads: [...c.loads, { id: `load-${Date.now()}`, pad_key: '', current_a: 0, min_voltage_v: null }] })}>負荷を追加</button>
      <Numeric label="銅箔の固定温度 °C" value={c.temperature_c} onChange={(v) => s.edit({ ...c, temperature_c: v })} />
      {c.layers.map((l, i) => <fieldset key={l.layer}><legend>{l.layer}</legend><Numeric label={`${l.layer} 銅厚 µm`} value={l.copper_um} onChange={(v) => s.edit({ ...c, layers: c.layers.map((item, j) => j === i ? { ...item, copper_um: v } : item) })} /><Numeric label={`${l.layer} 層高さ mm`} value={l.z_mm} onChange={(v) => s.edit({ ...c, layers: c.layers.map((item, j) => j === i ? { ...item, z_mm: v } : item) })} /></fieldset>)}
      <Numeric label="ビア・PTHめっき厚 µm" value={c.via_plating_um} onChange={(v) => s.edit({ ...c, via_plating_um: v })} />
      <Numeric label="粗メッシュ刻み mm" value={c.mesh_step_mm} onChange={(v) => s.edit({ ...c, mesh_step_mm: v })} />

      <button type="button" disabled={!s.dirty} onClick={() => void s.save()}>DC条件を保存</button>
      <button type="button" data-analysis-run aria-label="DC分布を解析" disabled={(!autoSave && s.dirty) || s.conditions?.execution?.mode === 'disabled' || !!s.job && ['queued', 'running'].includes(s.job.status)} onClick={() => void (autoSave ? s.saveAndAnalyze() : s.analyze())}>{s.busy ? '解析中…' : autoSave ? '解析する' : 'DC分布を解析'}</button>
    </fieldset> : null}
    {s.report ? <div className="pcb-dc-results" aria-label="DC解析結果"><h5>{s.report.status === 'estimated' ? '抵抗メッシュ概算結果' : '未検証・解析未完了'}</h5>{s.report.reason ? <p role="alert">{s.report.reason}</p> : null}{s.report.note ? <p>{s.report.note}</p> : null}
      {s.report.result ? <><p>{s.report.result.nodes}節点 · {s.report.result.mesh_step_mm} mm · {s.report.result.iterations}反復</p><table><thead><tr><th>端子</th><th>A</th><th>V</th><th>降下mV</th></tr></thead><tbody>{[s.report.result.source, ...s.report.result.loads].map((t, i) => <tr key={t.pad_key}><th>{i === 0 ? '電源' : t.id} {padName(t.pad_key)}</th><td>{format(t.current_a)}</td><td>{format(t.voltage_v)}</td><td>{format(t.drop_mv ?? 0)}{t.nonpositive_voltage ? ' ⚠ 指定負荷を維持できません' : t.below_limit ? ' ⚠ 最低電圧未達' : ''}</td></tr>)}</tbody></table>
      <p>銅損失 {format(s.report.result.copper_loss_w)} W · KCL残差 {format(s.report.result.max_kcl_residual_a)} A · 電力収支誤差 {format(s.report.result.power_balance_error_w)} W</p>
      {s.report.result.warnings.map((w) => <p key={w} className="pcb-dc-warning">{w}</p>)}
      {s.report.refinement ? <details><summary>粗・細メッシュの負荷電圧差</summary><p>許容差: 0.5 mV または 5%。電流密度ピークの収束を保証しません。</p>{s.report.refinement.loads.map((l) => <p key={l.load_id}>{l.load_id}: {format(l.coarse_drop_mv)} → {format(l.fine_drop_mv)} mV、差 {format(l.difference_mv)} mV ({format(l.relative_difference * 100)}%)</p>)}</details> : null}
      <details><summary>ビア・PTHの電流</summary>{s.report.result.barrels.map((b, i) => <p key={i}>{b.id}: {format(b.current_a)} A / {format(b.drop_mv)} mV</p>)}</details>
      <label><input type="checkbox" checked={s.visible} onChange={(e) => s.setVisible(e.target.checked)} />基板上に表示{s.report.status === 'unverified' ? '（未検証の参考値）' : ''}</label>
      <label>表示量<select value={s.metric} onChange={(e) => s.setMetric(e.target.value as State['metric'])}><option value="drop_mv">電圧降下 mV</option><option value="current_density_a_mm2">面内電流密度 A/mm²</option><option value="voltage_v">電位 V</option><option value="loss_w">局所損失 W / cell</option></select></label>
      <label>解析表示層<select value={s.layer} onChange={(e) => s.setLayer(e.target.value)}>{s.report.layers.map((l) => <option key={l}>{l}</option>)}</select></label>
      <DcLegend state={s} />
      </> : null}</div> : null}
  </details>;
}
function scale(s: State): [number, number] {
  const values = s.report?.result?.cells.filter((c) => s.report!.layers[c.layer_index] === s.layer).map((c) => c[s.metric]).filter((v): v is number => v !== null && Number.isFinite(v)) ?? [];
  return [s.metric === 'voltage_v' && values.length ? Math.min(...values) : 0, s.metric === 'voltage_v' && values.length ? Math.max(...values) : Math.max(0, ...values)];
}
function color(value: number, min: number, max: number) { return `hsl(${240 - Math.min(1, Math.max(0, (value - min) / (max - min || 1))) * 240} 90% 55%)`; }
export function DcLegend({ state: s }: { state: State }) { const [min, max] = scale(s); return <div className="pcb-dc-legend"><div /><span>{format(min)} → {format(max)} {s.metric === 'drop_mv' ? 'mV' : s.metric === 'voltage_v' ? 'V' : s.metric === 'loss_w' ? 'W / cell' : 'A/mm²'}</span><small>灰色は未解析領域</small></div>; }
export function PcbDcOverlay({ state: s }: { state: State }) {
  if (!s.visible || !s.report?.result) return null;
  const [min, max] = scale(s);
  return <g className="pcb-dc-heatmap" aria-label="DC分布ヒートマップ" pointerEvents="none">
    <g opacity={s.report.status === 'estimated' ? 0.75 : 0.4}>{s.report.result.cells.filter((c) => s.report!.layers[c.layer_index] === s.layer).map((c, i) => <path key={i} d={c.contours.map((p) => `M${p.map(([x, y]) => `${x},${y}`).join(' L')} Z`).join(' ')} fillRule="evenodd" fill={c.floating || c[s.metric] === null ? '#64748b' : color(c[s.metric]!, min, max)}><title>{c.floating ? '浮遊銅箔・未解析' : c[s.metric] === null ? '理想接点内は未評価' : `${format(c[s.metric]!)} ${s.metric}`}</title></path>)}</g>
  </g>;
}
