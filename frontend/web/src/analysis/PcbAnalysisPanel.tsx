import { useEffect, useRef } from 'react';
import type { usePcbDcAnalysis } from './PcbDcAnalysis';
import { DcLegend, PcbDcPanel } from './PcbDcAnalysis';
import { PcbThermalPanel, thermalOverlayData, type usePcbThermalAnalysis } from './PcbThermalAnalysis';
import { PcbEmcPanel, relativeFieldDb, type EmcState } from './PcbEmcAnalysis';
import './pcb-analysis-workspace.css';
import { AnalysisRunner } from './AnalysisRunner';
import { resultAdapter } from './analysisResults';

export type AnalysisKind = 'dc' | 'thermal' | 'radiation';
export const analysisNames: Record<AnalysisKind, string> = { dc: 'DC電流・電圧降下', thermal: '熱・DC損失', radiation: '放射・遠方界' };
export type AnalysisStates = { dc: ReturnType<typeof usePcbDcAnalysis>; thermal: ReturnType<typeof usePcbThermalAnalysis>; emc: EmcState };

export function PcbAnalysisPanel({ kind, open, runnerSetupOpen = false, onClose, onKindChange, onResults, dc, thermal, emc }: AnalysisStates & { kind: AnalysisKind; open: boolean; runnerSetupOpen?: boolean; onClose: () => void; onKindChange: (kind: AnalysisKind) => void; onResults: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const busy = kind === 'dc' ? dc.busy : kind === 'thermal' ? thermal.busy : emc.busy;
  const hasDraft = kind === 'dc' ? !!dc.draft : kind === 'thermal' ? !!thermal.draft : !!emc.draft;
  const run = kind === 'dc' ? dc.saveAndAnalyze : kind === 'thermal' ? thermal.submit : emc.submit;
  const execution = kind === 'dc' ? dc.conditions?.execution : kind === 'thermal' ? thermal.conditions?.execution : kind === 'radiation' ? emc.conditions?.execution : undefined;
  const runLabel = kind === 'dc' ? 'DC分布を解析' : kind === 'thermal' ? '解析ジョブを実行' : '放射解析を実行';
  const error = kind === 'dc' ? dc.error : kind === 'thermal' ? thermal.error : emc.error;
  // Only a newly accepted run/history selection closes the window. Polling an
  // existing job must not dismiss conditions the user deliberately reopened.
  const accepted = kind === 'dc' ? (dc.job?.id ?? (dc.report?.result ? dc.report : null))
    : kind === 'thermal' ? (['queued', 'running', 'succeeded'].includes(thermal.job?.status ?? '') ? thermal.job?.id : null)
    : (['queued', 'running', 'succeeded'].includes(emc.job?.status ?? '') ? emc.job?.id : null);
  const previous = useRef({ open, kind, accepted });
  useEffect(() => {
    const before = previous.current;
    previous.current = { open, kind, accepted };
    if (open && before.open && kind === before.kind && accepted && accepted !== before.accepted) onClose();
  }, [open, kind, accepted, onClose]);
  useEffect(() => {
    const element = dialog.current;
    if (open && !element?.open) element?.showModal();
    if (!open && element?.open) {
      element.close();
      document.querySelector<HTMLButtonElement>('[aria-label="解析ツールバー"] button[title="解析条件"]')?.focus();
    }
  }, [open]);
  return <dialog ref={dialog} className="pcb-analysis-panel project-light" aria-label="解析条件"
    onCancel={event => { event.preventDefault(); onClose(); }} onClose={onClose}
    onKeyDown={event => event.stopPropagation()}>
    <header><div><h3>解析条件</h3><label className="pcb-analysis-kind">解析の種類<select aria-label="解析する機能" value={kind} onChange={event => onKindChange(event.target.value as AnalysisKind)}>{(Object.keys(analysisNames) as AnalysisKind[]).map(id => <option key={id} value={id}>{analysisNames[id]}</option>)}</select></label><p>条件を設定して解析すると、基板上に結果を表示します。</p></div><button type="button" autoFocus onClick={onClose} aria-label="解析条件を閉じる">×</button></header>
    <div className="pcb-analysis-panel-content">
      <AnalysisRunner key={thermal.projectId} projectId={thermal.projectId} active={open} initiallyExpanded={runnerSetupOpen} />
      <div hidden={kind !== 'dc'}><PcbDcPanel state={dc} autoSave /></div>
      <div hidden={kind !== 'thermal'}><PcbThermalPanel state={thermal} /></div>
      <div hidden={kind !== 'radiation'}><PcbEmcPanel state={emc} /></div>
    </div>
    <footer className="pcb-analysis-modal-actions">
      <button type="button" className="pcb-analysis-saved-results" onClick={onResults}>保存した結果を見る</button>
      {error && <p className="pcb-analysis-warning">解析を開始できませんでした。条件とエラー内容を確認してください。</p>}
      <button type="button" onClick={onClose}>基板に戻る</button>
      <button type="button" className="pcb-analysis-run" aria-label={runLabel} disabled={busy || !hasDraft || execution?.mode === 'disabled' || kind === 'dc' && !!dc.job && ['queued', 'running'].includes(dc.job.status)} onClick={() => void run()}>{busy ? '解析中…' : '解析する'}</button>
    </footer>
  </dialog>;
}

export function radiationSlice(emc: EmcState) {
  const r = emc.r;
  if (!r?.theta_deg.length) return 0;
  return r.theta_deg.reduce((best, angle, i) => Math.abs(angle - 90) < Math.abs(r.theta_deg[best] - 90) ? i : best, 0);
}

export function PcbAnalysisLegend({ kind, dc, thermal, emc, opacity, onOpacity, radiationVisible, onRadiationVisible }: AnalysisStates & {
  kind: AnalysisKind; opacity: number; onOpacity: (value: number) => void; radiationVisible: boolean; onRadiationVisible: (value: boolean) => void;
}) {
  const ready = kind === 'dc' ? !!dc.report?.result : kind === 'thermal' ? thermal.current && !!thermal.job?.result : emc.valid && emc.job?.status === 'succeeded' && !!emc.r;
  const visible = kind === 'dc' ? dc.visible : kind === 'thermal' ? thermal.visible : radiationVisible;
  const setVisible = kind === 'dc' ? dc.setVisible : kind === 'thermal' ? thermal.setVisible : onRadiationVisible;
  const unverified = kind === 'dc' ? dc.report?.status !== 'estimated' : kind === 'thermal' ? thermal.job?.result?.status !== 'estimated' : emc.r?.status !== 'estimated';
  const data = thermalOverlayData(thermal);
  const job = kind === 'dc' ? dc.job : kind === 'thermal' ? thermal.job : kind === 'radiation' ? emc.job : null;
  const processing = kind === 'dc' ? dc.busy || !!dc.job && ['queued', 'running'].includes(dc.job.status) : job?.status === 'queued' || job?.status === 'running';
  const failed = job?.status === 'failed' || job?.status === 'cancelled';
  const jobError = job?.error || (kind === 'dc' ? dc.error : kind === 'thermal' ? thermal.error : emc.error);

  const stale = kind === 'dc' ? dc.notice : kind === 'thermal' ? thermal.job?.result && !thermal.current ? '設計・条件が変わったため重ね表示を停止しています。結果を再選択して確認してください。' : '' : emc.r && !emc.valid ? '設計・条件が変わったため重ね表示を停止しています。結果を再選択して確認してください。' : '';
  return <section className="pcb-analysis-legend project-light" aria-label="解析の表示設定">
    <strong>{analysisNames[kind]}</strong>
    {kind === 'thermal' && thermal.job && <p className="pcb-analysis-result-context">{new Date(thermal.job.created * 1000).toLocaleString()}<br />{thermal.job.extension === 'thermal-steady-2d5' && <>周囲 {thermal.job.parameters?.ambient_c ?? '—'}°C{Number.isFinite(thermal.job.result?.max_temperature_c) && <> · 最高基板温度 {thermal.job.result!.max_temperature_c.toFixed(1)}°C</>}<br /></>}{resultAdapter(thermal.job.extension)?.note}</p>}
    {kind === 'radiation' && emc.job && <p className="pcb-analysis-result-context">{new Date(emc.job.created * 1000).toLocaleString()}<br />保存時の励振条件による遠方界の推定</p>}
    {processing && <p role="status">{job?.status === 'queued' ? '解析を受け付けました。計算開始を待っています。' : '解析中… 完了すると結果を表示します。'}</p>}
    {failed && <p role="status">{job?.status === 'cancelled' ? '解析は中止されました。' : '解析に失敗しました。解析条件を開いて確認してください。'}</p>}
    {jobError && <p className="pcb-analysis-warning" role="alert">{jobError}</p>}
    {stale && <p role="status">{stale}</p>}
    {!ready ? !processing && <p>「解析条件」から解析を実行するか、保存済みの結果を選択してください。</p> : <>
      <label><input type="checkbox" checked={visible} onChange={event => setVisible(event.target.checked)} />{unverified ? '未検証の参考結果を重ねる' : '結果を重ねる'}</label>
      <label>不透明度 <input aria-label="解析結果の不透明度" type="range" min="0" max="100" step="5" value={Math.round(opacity * 100)} onChange={event => onOpacity(Number(event.target.value) / 100)} /><span>{Math.round(opacity * 100)}%</span></label>
      {kind === 'dc' && <><label>表示量<select aria-label="重ね表示の量" value={dc.metric} onChange={e => dc.setMetric(e.target.value as typeof dc.metric)}><option value="drop_mv">電圧降下 mV</option><option value="voltage_v">電位 V</option><option value="current_density_a_mm2">電流密度 A/mm²</option><option value="loss_w">局所損失 W / cell</option></select></label><label>層<select aria-label="重ね表示の層" value={dc.layer} onChange={e => dc.setLayer(e.target.value)}>{dc.report?.layers.map(l => <option key={l}>{l}</option>)}</select></label><DcLegend state={dc} /></>}
      {kind === 'thermal' && <><label>層<select aria-label="重ね表示の層" value={thermal.layer} onChange={e => thermal.setLayer(e.target.value)}>{thermal.job?.parameters?.layers.map(l => <option key={l.layer}>{l.layer}</option>)}</select></label><div className="pcb-dc-legend"><div /><span>{data.min.toFixed(2)} → {data.max.toFixed(2)} {data.unit}</span></div></>}
      {kind === 'radiation' && emc.r && emc.sample && <><label>周波数<select aria-label="重ね表示の周波数" value={emc.frequency} onChange={e => emc.setFrequency(Number(e.target.value))}>{emc.r.samples.map((s, i) => <option key={i} value={i}>{s.frequency_mhz} MHz</option>)}</select></label><p>θ={emc.r.theta_deg[radiationSlice(emc)]}° の遠方界断面 · 距離 {emc.r.distance_m} m<br />半径: −40〜0 dB（全球ピーク基準）。図の大きさは模式表示で、基板表面の電界強度ではありません。</p><p>方位 φ: +Xから−Yへ。中心は保存された励振ポート。</p></>}
      {unverified && <p className="pcb-analysis-warning">未検証の参考表示</p>}
    </>}
  </section>;
}

/** Actual solver samples, projected as an azimuth polar diagram at the saved port.
 * The radius encodes relative dB, never a distance or a board-surface field. */
export function PcbRadiationOverlay({ state: s, radius }: { state: EmcState; radius: number }) {
  const port = s.job?.parameters?.port;
  if (!s.valid || s.job?.status !== 'succeeded' || !s.r || !s.sample || !port) return null;
  const row = s.sample.e_rms_v_m[radiationSlice(s)];
  if (!row) return null;
  const x = port.x_mm * 10, y = port.y_mm * 10;
  const points = s.r.phi_deg.flatMap((phi, i) => {
    const value = row[i];
    if (!Number.isFinite(value)) return [];
    const length = radius * (relativeFieldDb(value, s.sample!.peak_e_rms_v_m) + 40) / 40;
    return [[x + Math.cos(phi * Math.PI / 180) * length, y - Math.sin(phi * Math.PI / 180) * length]];
  });
  if (points.length < 3) return null;
  return <g className="pcb-radiation-overlay" aria-label="遠方界の方向パターン" pointerEvents="none" stroke="#67e8f9" strokeWidth="1.5" fill="none">
    {[.5, 1].map(r => <circle key={r} cx={x} cy={y} r={radius * r} vectorEffect="non-scaling-stroke" strokeDasharray="4 4" />)}
    <path d={`M${x - radius},${y}H${x + radius}M${x},${y - radius}V${y + radius}`} vectorEffect="non-scaling-stroke" opacity="../pcb/.6" />
    <polygon points={points.map(p => p.join(',')).join(' ')} fill="#22d3ee" fillOpacity="../pcb/.25" vectorEffect="non-scaling-stroke" />
    <circle cx={x} cy={y} r={radius * .025} fill="#fff" vectorEffect="non-scaling-stroke"><title>保存された励振ポート</title></circle>
    <text x={x + radius} y={y - radius * .05} fill="#e2e8f0" stroke="none" fontSize={radius * .07}>+X / φ0°</text>
    <text x={x + radius * .04} y={y - radius} fill="#e2e8f0" stroke="none" fontSize={radius * .07}>−Y / φ90°</text>
  </g>;
}
