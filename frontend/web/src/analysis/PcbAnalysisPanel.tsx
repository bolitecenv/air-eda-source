import { EzOverlay, Spectrum, fieldPeak } from './TwoPortResult';
import { useEffect, useRef } from 'react';
import type { usePcbDcAnalysis } from './PcbDcAnalysis';
import { DcLegend, PcbDcPanel } from './PcbDcAnalysis';
import { PcbThermalPanel, thermalOverlayData, type usePcbThermalAnalysis } from './PcbThermalAnalysis';
import { PcbEmcPanel, relativeFieldDb, type EmcState } from './PcbEmcAnalysis';
import './pcb-analysis-workspace.css';
import { desktopComputer, AnalysisRunner } from './AnalysisRunner';
import { useText } from '../common/language';
import { layerLabel, type PcbLayerId } from '../pcb/types';

export type AnalysisKind = 'dc' | 'thermal' | 'radiation';
export function useAnalysisNames(): Record<AnalysisKind, string> {
  const uiText = useText();
  return { dc: uiText('DC電流・電圧降下', 'DC current and voltage drop'), thermal: uiText('熱・DC損失', 'Heat and DC loss'), radiation: uiText('電磁解析', 'Electromagnetic analysis') };
}
export type AnalysisStates = { dc: ReturnType<typeof usePcbDcAnalysis>; thermal: ReturnType<typeof usePcbThermalAnalysis>; emc: EmcState };

export function PcbAnalysisPanel({ kind, open, runnerSetupOpen = false, onClose, onKindChange, onResults, dc, thermal, emc }: AnalysisStates & { kind: AnalysisKind; open: boolean; runnerSetupOpen?: boolean; onClose: () => void; onKindChange: (kind: AnalysisKind) => void; onResults: () => void }) {
  const uiText = useText();
  const analysisNames = useAnalysisNames();
  const dialog = useRef<HTMLDialogElement>(null);
  const busy = kind === 'dc' ? dc.busy : kind === 'thermal' ? thermal.busy : emc.busy;
  const form = kind === 'dc' ? dc : kind === 'thermal' ? thermal : emc;
  const hasDraft = kind === 'dc' ? !!dc.draft : kind === 'thermal' ? !!thermal.draft : !!emc.draft;
  const run = kind === 'dc' ? dc.saveAndAnalyze : kind === 'thermal' ? thermal.submit : emc.submit;
  const execution = kind === 'dc' ? dc.conditions?.execution : kind === 'thermal' ? thermal.conditions?.execution : kind === 'radiation' ? emc.conditions?.execution : undefined;
  const runLabel = kind === 'dc' ? uiText('DC分布を解析', 'Analyze DC distribution') : kind === 'thermal' ? uiText('解析ジョブを実行', 'Run analysis job') : emc.draft?.output_xy_mm ? uiText('2ポート解析を実行', 'Run two-port analysis') : uiText('放射解析を実行', 'Run radiation analysis');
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
      document.getElementById('pcb-analysis-settings-button')?.focus();
    }
  }, [open]);
  return <dialog ref={dialog} className="pcb-analysis-panel project-light" aria-label={uiText('解析条件', 'Analysis settings')}
    onCancel={event => { event.preventDefault(); onClose(); }} onClose={onClose}
    onKeyDown={event => event.stopPropagation()}>
    <header><div><h3>{uiText('解析条件', 'Analysis settings')}</h3><label className="pcb-analysis-kind">{uiText('解析の種類', 'Analysis type')}<select aria-label={uiText('解析する機能', 'Analysis to run')} value={kind} onChange={event => onKindChange(event.target.value as AnalysisKind)}>{(Object.keys(analysisNames) as AnalysisKind[]).map(id => <option key={id} value={id}>{analysisNames[id]}</option>)}</select></label></div><button type="button" autoFocus onClick={onClose} aria-label={uiText('解析条件を閉じる', 'Close analysis settings')}>×</button></header>
    <div className="pcb-analysis-panel-content">
      <AnalysisRunner key={thermal.projectId} projectId={thermal.projectId} active={open} initiallyExpanded={runnerSetupOpen} />
      <div hidden={kind !== 'dc'}><PcbDcPanel state={dc} autoSave /></div>
      <div hidden={kind !== 'thermal'}><PcbThermalPanel state={thermal} /></div>
      <div hidden={kind !== 'radiation'}><PcbEmcPanel state={emc} /></div>
    </div>
    <footer className="pcb-analysis-modal-actions">
      <button type="button" className="pcb-analysis-saved-results" onClick={onResults}>{uiText('保存した結果を見る', 'View saved results')}</button>
      {!form.opened && form.error && <p role="alert" className="pcb-analysis-warning">{form.error}</p>}
      <button type="button" onClick={onClose}>{uiText('基板に戻る', 'Back to board')}</button>
      <button type="button" className="pcb-analysis-run" aria-label={runLabel} disabled={busy || !hasDraft || execution?.mode === 'disabled' || kind === 'dc' && !!dc.job && ['queued', 'running'].includes(dc.job.status)} onClick={() => void run()}>{busy ? uiText('解析中…', 'Analyzing…') : uiText('解析する', 'Run analysis')}</button>
    </footer>
  </dialog>;
}

export function radiationSlice(emc: EmcState) {
  const r = emc.r;
  if (!r?.theta_deg?.length) return 0;
  return r.theta_deg.reduce((best, angle, i) => Math.abs(angle - 90) < Math.abs(r.theta_deg[best] - 90) ? i : best, 0);
}

export function PcbAnalysisLegend({ kind, dc, thermal, emc, opacity, onOpacity, radiationVisible, onRadiationVisible }: AnalysisStates & {
  kind: AnalysisKind; opacity: number; onOpacity: (value: number) => void; radiationVisible: boolean; onRadiationVisible: (value: boolean) => void;
}) {
  const uiText = useText();
  const analysisNames = useAnalysisNames();
  const ready = kind === 'dc' ? !!dc.report?.result : kind === 'thermal' ? thermal.current && !!thermal.job?.result : emc.valid && emc.job?.status === 'succeeded' && !!emc.r;
  const visible = kind === 'dc' ? dc.visible : kind === 'thermal' ? thermal.visible : radiationVisible;
  const setVisible = kind === 'dc' ? dc.setVisible : kind === 'thermal' ? thermal.setVisible : onRadiationVisible;
  const unverified = kind === 'dc' ? dc.report?.status !== 'estimated' : kind === 'thermal' ? thermal.job?.result?.status !== 'estimated' : emc.r?.status !== 'estimated';
  const data = thermalOverlayData(thermal);
  const job = kind === 'dc' ? dc.job : kind === 'thermal' ? thermal.job : kind === 'radiation' ? emc.job : null;
  const embedded = (kind === 'dc' ? dc : kind === 'thermal' ? thermal : emc).conditions?.execution?.mode === 'desktop';
  const processing = kind === 'dc' ? dc.busy || !!dc.job && ['queued', 'running'].includes(dc.job.status) : job?.status === 'queued' || job?.status === 'running';
  const failed = job?.status === 'failed' || job?.status === 'cancelled';
  const jobError = job?.error || (kind === 'dc' ? dc.error : kind === 'thermal' ? thermal.error : emc.error);

  const stale = kind === 'thermal' ? !!thermal.job?.result && !thermal.current : kind === 'radiation' && !!emc.r && !emc.valid;
  const title = kind === 'thermal' && thermal.job
    ? thermal.job.extension === 'dc-loss' ? uiText('銅箔のDC損失', 'Copper DC loss') : uiText('基板温度', 'Board temperature')
    : kind === 'radiation' ? emc.r?.field_plane ? uiText('2ポート透過特性', 'Two-port transmission') : uiText('遠方界パターン', 'Far-field pattern') : analysisNames[kind];
  const dcNotice = kind === 'dc' ? dc.notice : '';
  return <section className="pcb-analysis-legend project-light" aria-label={uiText('解析の表示設定', 'Analysis display')}>
    <header>
      <strong>{title}</strong>
      {ready && <label className="pcb-analysis-visibility">
        {unverified && <span className="pcb-analysis-quality">{uiText('未検証', 'Unverified')}</span>}
        <input type="checkbox" checked={visible} onChange={e => setVisible(e.target.checked)}
          aria-label={unverified ? uiText('未検証の参考結果を重ねる', 'Show unverified overlay') : uiText('結果を重ねる', 'Show overlay')} />
        {uiText('表示', 'Show')}
      </label>}
    </header>
    {dcNotice && <p role="status">{dcNotice}</p>}
    {processing && !dcNotice && <p role="status">{job?.status === 'queued' ? uiText('計算開始を待っています', 'Queued') : embedded ? uiText(desktopComputer() + 'で計算中…', 'Calculating on this computer…') : uiText('計算中…', 'Calculating…')}</p>}
    {failed && !jobError && !dcNotice && <p role="status">{job?.status === 'cancelled' ? uiText('解析を中止しました', 'Cancelled') : uiText('解析に失敗しました', 'Analysis failed')}</p>}
    {jobError && <p className="pcb-analysis-warning" role="alert">{jobError}</p>}
    {stale && <p role="status">{uiText('設計・条件が変わったため、結果を再確認してください。', 'Design or settings changed. Recheck the result.')}</p>}
    {!ready && !processing && !failed && !jobError && !stale && !dcNotice &&
      <p>{uiText('「解析条件」で実行するか、「解析結果」から選択してください。', 'Run an analysis or select a saved result.')}</p>}
    {ready && <>
      {kind === 'dc' && <label>{uiText('表示量', 'Quantity')}<select aria-label={uiText('重ね表示の量', 'Overlay quantity')} value={dc.metric} onChange={e => dc.setMetric(e.target.value as typeof dc.metric)}>
        <option value="drop_mv">{uiText('電圧降下', 'Voltage drop')} mV</option><option value="voltage_v">{uiText('電位', 'Voltage')} V</option>
        <option value="current_density_a_mm2">{uiText('電流密度', 'Current density')} A/mm²</option><option value="loss_w">{uiText('局所損失', 'Local loss')} W / cell</option>
      </select></label>}
      {kind !== 'radiation' && <label>{uiText('層', 'Layer')}<select aria-label={uiText('重ね表示の層', 'Overlay layer')}
        value={kind === 'dc' ? dc.layer : thermal.layer} onChange={e => (kind === 'dc' ? dc.setLayer : thermal.setLayer)(e.target.value)}>
        {(kind === 'dc' ? dc.report?.layers : thermal.job?.parameters?.layers.map(l => l.layer))?.map(layer =>
          <option key={layer} value={layer}>{layerLabel(layer as PcbLayerId)}</option>)}
      </select></label>}
      {kind === 'radiation' && emc.r && emc.sample && <>
        <label>{uiText('周波数', 'Frequency')}<select aria-label={uiText('重ね表示の周波数', 'Overlay frequency')} value={emc.frequency} onChange={e => emc.setFrequency(Number(e.target.value))}>
          {emc.r.samples.map((s, i) => <option key={i} value={i}>{s.frequency_mhz} MHz</option>)}
        </select></label>
        {emc.r.field_plane ? <>
          <Spectrum samples={emc.r.samples} selected={emc.frequency} select={emc.setFrequency}/>
          <p>{uiText('垂直電界 |Ez| · 表面から', 'Vertical electric field |Ez| · depth from surface')} {emc.r.field_plane.depth_mm.toFixed(2)} mm</p>
          <div className="pcb-ez-scale"/><p>0 – {fieldPeak(emc.r.samples).toPrecision(3)} V/m RMS</p>
        </> : <><p>θ = {emc.r.theta_deg[radiationSlice(emc)]}° · {emc.r.distance_m} m · −40–0 dB</p>
        <details><summary>{uiText('目盛りと方位', 'Scale and orientation')}</summary><p>{uiText('半径は全球ピークに対する相対電界。中心は給電ポート、φは+Xから−Y方向。', 'Radius shows field relative to the global peak. The origin is the feed port. φ runs from +X toward −Y.')}</p></details></>}
      </>}
      {kind === 'thermal' && thermal.job?.extension === 'thermal-steady-2d5' && <p className="pcb-analysis-result-context">
        {uiText('周囲', 'Ambient')} {thermal.job.parameters?.ambient_c ?? '—'} °C
        {Number.isFinite(thermal.job.result?.max_temperature_c) && <> · {uiText('最高', 'Peak')} {thermal.job.result!.max_temperature_c.toFixed(1)} °C</>}
      </p>}
      {kind === 'dc' && <DcLegend state={dc} />}
      {kind === 'thermal' && <div className="pcb-dc-legend"><div /><span>{data.min.toFixed(2)} → {data.max.toFixed(2)} {data.unit}</span></div>}
      <label>{uiText('不透明度', 'Opacity')} <input aria-label={uiText('解析結果の不透明度', 'Overlay opacity')} type="range" min="0" max="100" step="5" value={Math.round(opacity * 100)} onChange={e => onOpacity(Number(e.target.value) / 100)} /><span>{Math.round(opacity * 100)}%</span></label>
    </>}
  </section>;
}

/** Actual solver samples, projected as an azimuth polar diagram at the saved port.
 * The radius encodes relative dB, never a distance or a board-surface field. */
export function PcbRadiationOverlay({ state: s, radius }: { state: EmcState; radius: number }) {
  const uiText = useText();
  const port = s.job?.parameters?.port;
  if (!s.valid || s.job?.status !== 'succeeded' || !s.r || !s.sample || !port) return null;
  if (s.r.field_plane && s.sample.ez_rms_v_m) {
    const output = s.job.parameters?.output_xy_mm;
    const ports = [[port.x_mm, port.y_mm], ...(output ? [output] : [])];
    return <g pointerEvents="none">
      <EzOverlay plane={s.r.field_plane} field={s.sample.ez_rms_v_m} peak={fieldPeak(s.r.samples)}/>
      {ports.map(([x,y],i) => <g key={i} transform={`translate(${10*x} ${10*y})`} fill="white" stroke="#152338">
        <circle r={radius*.014} strokeWidth="1.5" vectorEffect="non-scaling-stroke"/>
        <text y={-radius*.035} textAnchor="middle" fontSize={radius*.055} paintOrder="stroke" strokeWidth="2">P{i+1}</text>
      </g>)}
    </g>;
  }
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
  return <g className="pcb-radiation-overlay" aria-label={uiText('遠方界の方向パターン', 'Far-field radiation pattern')} pointerEvents="none" stroke="#67e8f9" strokeWidth="1.5" fill="none">
    {[.5, 1].map(r => <circle key={r} cx={x} cy={y} r={radius * r} vectorEffect="non-scaling-stroke" strokeDasharray="4 4" />)}
    <path d={`M${x - radius},${y}H${x + radius}M${x},${y - radius}V${y + radius}`} vectorEffect="non-scaling-stroke" opacity="../pcb/.6" />
    <polygon points={points.map(p => p.join(',')).join(' ')} fill="#22d3ee" fillOpacity="../pcb/.25" vectorEffect="non-scaling-stroke" />
    <circle cx={x} cy={y} r={radius * .025} fill="#fff" vectorEffect="non-scaling-stroke"><title>{uiText('保存された励振ポート', 'Saved excitation port')}</title></circle>
    <text x={x + radius} y={y - radius * .05} fill="#e2e8f0" stroke="none" fontSize={radius * .07}>+X / φ0°</text>
    <text x={x + radius * .04} y={y - radius} fill="#e2e8f0" stroke="none" fontSize={radius * .07}>−Y / φ90°</text>
  </g>;
}
