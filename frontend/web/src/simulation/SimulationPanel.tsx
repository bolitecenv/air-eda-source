import { useEffect, useState } from 'react';
import './simulation.css';
import {
  formatSi, parseSi, resistorCurrents,
  type CircuitSimulationSettings, type ComponentSimSettings, type SimAnalysis, type SimDiagnostic, type SimSource, type SourceWaveform, type SpiceModelInfo,
} from './simulationModel';
import type { useCircuitSimulation } from './useCircuitSimulation';
import { WaveformViewer } from './WaveformViewer';

type Simulation = ReturnType<typeof useCircuitSimulation>;

type Props = {
  open: boolean;
  canEdit: boolean;
  simulation: Simulation;
  onClose: () => void;
  /// Focus a part on the sheet (cross-probe from a diagnostic).
  onFocusComponent?: (componentPath: string) => void;
};

/// Number field that accepts SI text (`4.7u`, `10k`, `1meg`) and shows the
/// parsed value back. An unparsable entry is flagged and never committed.
const siText = (value: number) => formatSi(value, '', 6).replace(' ', '');

function SiInput(props: { value: number; unit: string; label: string; onChange: (value: number) => void; disabled?: boolean }) {
  const [text, setText] = useState(siText(props.value));
  const [invalid, setInvalid] = useState(false);
  useEffect(() => { setText(siText(props.value)); setInvalid(false); }, [props.value]);
  const commit = () => {
    const parsed = parseSi(text);
    if (parsed === null) { setInvalid(true); return; }
    setInvalid(false);
    if (parsed !== props.value) props.onChange(parsed);
  };
  return (
    <label className={`sim-field ${invalid ? 'sim-field-invalid' : ''}`}>
      <span>{props.label}</span>
      <span className="sim-si">
        <input
          value={text}
          disabled={props.disabled}
          aria-invalid={invalid}
          onChange={(event) => setText(event.target.value)}
          onBlur={commit}
          onKeyDown={(event) => { if (event.key === 'Enter') commit(); }}
        />
        <span className="sim-unit">{props.unit}</span>
      </span>
    </label>
  );
}

const SHAPE_LABEL: Record<SourceWaveform['shape'], string> = { dc: 'DC', pulse: 'パルス', sine: '正弦波', pwl: 'PWL' };

function waveformFor(shape: SourceWaveform['shape'], level: number): SourceWaveform {
  switch (shape) {
    case 'pulse': return { shape, initial: 0, pulsed: level || 5, delay_s: 0, rise_s: 1e-8, fall_s: 1e-8, width_s: 5e-4, period_s: 1e-3 };
    case 'sine': return { shape, offset: 0, amplitude: level || 1, frequency_hz: 1e3, delay_s: 0 };
    case 'pwl': return { shape, points: [[0, 0], [1e-3, level || 1]] };
    default: return { shape: 'dc', value: level };
  }
}

function level(waveform: SourceWaveform) {
  switch (waveform.shape) {
    case 'dc': return waveform.value;
    case 'pulse': return waveform.pulsed;
    case 'sine': return waveform.amplitude;
    case 'pwl': return waveform.points[waveform.points.length - 1]?.[1] ?? 0;
  }
}

function SourceEditor(props: {
  source: SimSource; nets: string[]; ground: string; showAc: boolean; disabled: boolean;
  onChange: (source: SimSource) => void; onRemove: () => void;
}) {
  const { source } = props;
  const unit = source.kind === 'voltage' ? 'V' : 'A';
  const w = source.waveform;
  const set = (waveform: SourceWaveform) => props.onChange({ ...source, waveform });
  const num = (label: string, value: number, u: string, apply: (v: number) => void) => (
    <SiInput label={label} value={value} unit={u} disabled={props.disabled} onChange={apply} />
  );
  return (
    <div className="sim-source">
      <div className="sim-source-head">
        <input
          className="sim-source-name"
          aria-label="電源名"
          value={source.name}
          disabled={props.disabled}
          onChange={(event) => props.onChange({ ...source, name: event.target.value })}
        />
        <span className="sim-kind">{source.kind === 'voltage' ? '電圧源' : '電流源'}</span>
        <select aria-label="波形" value={w.shape} disabled={props.disabled} onChange={(event) => set(waveformFor(event.target.value as SourceWaveform['shape'], level(w)))}>
          {(['dc', 'pulse', 'sine'] as const).map((shape) => <option key={shape} value={shape}>{SHAPE_LABEL[shape]}</option>)}
          {w.shape === 'pwl' ? <option value="pwl">PWL</option> : null}
        </select>
        <button type="button" className="sim-icon-button" aria-label={`${source.name} を削除`} disabled={props.disabled} onClick={props.onRemove}>✕</button>
      </div>
      <div className="sim-source-nets">
        <label className="sim-field">
          <span>{source.kind === 'voltage' ? '＋側' : '流し込むネット'}</span>
          <select value={source.positive_net} disabled={props.disabled} onChange={(event) => props.onChange({ ...source, positive_net: event.target.value })}>
            {props.nets.includes(source.positive_net) ? null : <option value={source.positive_net}>{source.positive_net || '(選択)'}</option>}
            {props.nets.map((net) => <option key={net} value={net}>{net}</option>)}
          </select>
        </label>
        <label className="sim-field">
          <span>{source.kind === 'voltage' ? '−側' : '戻りネット'}</span>
          <select
            value={source.negative_net ?? ''}
            disabled={props.disabled}
            onChange={(event) => props.onChange({ ...source, negative_net: event.target.value || null })}
          >
            <option value="">{props.ground}(基準)</option>
            {props.nets.filter((net) => net !== props.ground).map((net) => <option key={net} value={net}>{net}</option>)}
          </select>
        </label>
      </div>
      <div className="sim-source-params">
        {w.shape === 'dc' ? num('値', w.value, unit, (value) => set({ ...w, value })) : null}
        {w.shape === 'pulse' ? <>
          {num('初期値', w.initial, unit, (initial) => set({ ...w, initial }))}
          {num('パルス値', w.pulsed, unit, (pulsed) => set({ ...w, pulsed }))}
          {num('遅延', w.delay_s, 's', (delay_s) => set({ ...w, delay_s }))}
          {num('立上り', w.rise_s, 's', (rise_s) => set({ ...w, rise_s }))}
          {num('立下り', w.fall_s, 's', (fall_s) => set({ ...w, fall_s }))}
          {num('幅', w.width_s, 's', (width_s) => set({ ...w, width_s }))}
          {num('周期', w.period_s, 's', (period_s) => set({ ...w, period_s }))}
        </> : null}
        {w.shape === 'sine' ? <>
          {num('オフセット', w.offset, unit, (offset) => set({ ...w, offset }))}
          {num('振幅', w.amplitude, unit, (amplitude) => set({ ...w, amplitude }))}
          {num('周波数', w.frequency_hz, 'Hz', (frequency_hz) => set({ ...w, frequency_hz }))}
          {num('遅延', w.delay_s, 's', (delay_s) => set({ ...w, delay_s }))}
        </> : null}
        {w.shape === 'pwl' ? <p className="sim-hint">PWL 波形({w.points.length} 点)は MCP / API から編集します。</p> : null}
        {props.showAc ? num('AC 振幅', source.ac_magnitude ?? 0, unit, (value) => props.onChange({ ...source, ac_magnitude: value === 0 ? null : value })) : null}
      </div>
    </div>
  );
}

const ANALYSIS_LABEL: Record<SimAnalysis['kind'], string> = {
  operating_point: '動作点(DC)',
  transient: '過渡解析',
  dc_sweep: 'DC 掃引',
  ac: 'AC(周波数特性)',
};

function defaultAnalysis(kind: SimAnalysis['kind'], sources: SimSource[]): SimAnalysis {
  switch (kind) {
    case 'transient': return { kind, step_s: 1e-6, stop_s: 2e-3, start_s: 0 };
    case 'dc_sweep': return { kind, source_id: sources[0]?.id ?? '', start: 0, stop: 5, step: 0.05 };
    case 'ac': return { kind, points_per_decade: 20, start_hz: 10, stop_hz: 1e6 };
    default: return { kind: 'operating_point' };
  }
}

function AnalysisEditor(props: { settings: CircuitSimulationSettings; disabled: boolean; onChange: (analysis: SimAnalysis) => void }) {
  const a = props.settings.analysis;
  const num = (label: string, value: number, unit: string, apply: (v: number) => void) => (
    <SiInput label={label} value={value} unit={unit} disabled={props.disabled} onChange={apply} />
  );
  return (
    <div className="sim-analysis">
      <label className="sim-field">
        <span>解析</span>
        <select value={a.kind} disabled={props.disabled} onChange={(event) => props.onChange(defaultAnalysis(event.target.value as SimAnalysis['kind'], props.settings.sources))}>
          {(Object.keys(ANALYSIS_LABEL) as SimAnalysis['kind'][]).map((kind) => <option key={kind} value={kind}>{ANALYSIS_LABEL[kind]}</option>)}
        </select>
      </label>
      {a.kind === 'operating_point' && props.settings.sources.some((s) => s.waveform.shape !== 'dc') ? (
        <p className="sim-hint">動作点では、パルス・正弦波の電源は t = 0 の値(パルスは初期値)として計算されます。</p>
      ) : null}
      {a.kind === 'transient' ? <>
        {num('刻み', a.step_s, 's', (step_s) => props.onChange({ ...a, step_s }))}
        {num('終了', a.stop_s, 's', (stop_s) => props.onChange({ ...a, stop_s }))}
        {num('表示開始', a.start_s, 's', (start_s) => props.onChange({ ...a, start_s }))}
      </> : null}
      {a.kind === 'dc_sweep' ? <>
        <label className="sim-field">
          <span>掃引する電源</span>
          <select value={a.source_id} disabled={props.disabled} onChange={(event) => props.onChange({ ...a, source_id: event.target.value })}>
            {props.settings.sources.some((s) => s.id === a.source_id) ? null : <option value={a.source_id}>(選択)</option>}
            {props.settings.sources.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
          </select>
        </label>
        {num('開始', a.start, '', (start) => props.onChange({ ...a, start }))}
        {num('終了', a.stop, '', (stop) => props.onChange({ ...a, stop }))}
        {num('刻み', a.step, '', (step) => props.onChange({ ...a, step }))}
      </> : null}
      {a.kind === 'ac' ? <>
        {num('開始', a.start_hz, 'Hz', (start_hz) => props.onChange({ ...a, start_hz }))}
        {num('終了', a.stop_hz, 'Hz', (stop_hz) => props.onChange({ ...a, stop_hz }))}
        {num('点/桁', a.points_per_decade, '', (v) => props.onChange({ ...a, points_per_decade: Math.max(1, Math.round(v)) }))}
      </> : null}
    </div>
  );
}

const SEVERITY_LABEL: Record<SimDiagnostic['severity'], string> = { error: 'エラー', warning: '警告', info: '情報' };
const SEVERITY_ICON: Record<SimDiagnostic['severity'], string> = { error: '⛔', warning: '⚠', info: 'ℹ' };

function ComponentOverride(props: {
  path: string; value: ComponentSimSettings | undefined; models: SpiceModelInfo[]; disabled: boolean;
  onChange: (next: ComponentSimSettings | undefined) => void;
}) {
  const current = props.value ?? {};
  const update = (patch: Partial<ComponentSimSettings>) => {
    const next = { ...current, ...patch };
    const empty = !next.exclude && !next.model && !next.value;
    props.onChange(empty ? undefined : next);
  };
  return (
    <div className="sim-override">
      <label className="sim-check">
        <input type="checkbox" checked={Boolean(current.exclude)} disabled={props.disabled} onChange={(event) => update({ exclude: event.target.checked })} />
        除外
      </label>
      <label className="sim-field">
        <span>モデル</span>
        <select value={current.model ?? ''} disabled={props.disabled || current.exclude} onChange={(event) => update({ model: event.target.value || null })}>
          <option value="">自動(MPN / 記号から)</option>
          {props.models.map((m) => <option key={m.id} value={m.id}>{m.id}{m.generic ? '(汎用)' : ''} — {m.kind.toUpperCase()}</option>)}
        </select>
      </label>
      <label className="sim-field">
        <span>値</span>
        <input
          placeholder="回路図の値"
          value={current.value ?? ''}
          disabled={props.disabled || current.exclude}
          onChange={(event) => update({ value: event.target.value || null })}
        />
      </label>
    </div>
  );
}

export function SimulationPanel({ open, canEdit, simulation, onClose, onFocusComponent }: Props) {
  const [openOverride, setOpenOverride] = useState<string | null>(null);
  if (!open) return null;
  const { view, draft, preview, outcome } = simulation;
  const nets = preview?.nets ?? view?.nets ?? [];
  const netlist = preview?.netlist ?? null;
  const diagnostics = netlist?.diagnostics ?? [];
  const counts = { error: 0, warning: 0, info: 0 };
  for (const d of diagnostics) counts[d.severity]++;
  const disabled = simulation.running;

  const setSources = (sources: SimSource[]) => simulation.edit({ ...draft, sources });
  const addSource = (kind: SimSource['kind']) => {
    const n = draft.sources.length + 1;
    const net = nets.find((name) => name !== draft.ground_net && !draft.sources.some((s) => s.positive_net === name)) ?? '';
    setSources([...draft.sources, {
      id: `src-${Date.now().toString(36)}`,
      name: `${kind === 'voltage' ? 'V' : 'I'}${n}`,
      kind,
      positive_net: net,
      negative_net: null,
      waveform: { shape: 'dc', value: kind === 'voltage' ? 5 : 1e-3 },
      ac_magnitude: null,
    }]);
  };
  const setOverride = (path: string, value: ComponentSimSettings | undefined) => {
    const components = { ...(draft.components ?? {}) };
    if (value) components[path] = value; else delete components[path];
    simulation.edit({ ...draft, components });
  };

  return (
    <div className="schematic-check-panel schematic-rules-panel project-light sim-panel" role="region" aria-label="Circuit simulation">
      <header className="schematic-check-header">
        <span className="schematic-check-title">シミュレーション</span>
        {netlist ? (
          <span className="schematic-check-counts" aria-label="ネットリストの状態">
            {counts.error > 0 ? <span className="schematic-check-count schematic-check-count-error">⛔ {counts.error}</span> : null}
            {counts.warning > 0 ? <span className="schematic-check-count schematic-check-count-warning">⚠ {counts.warning}</span> : null}
            {counts.error === 0 ? <span className="schematic-check-count schematic-check-count-clean">✓ 実行可</span> : null}
          </span>
        ) : null}
        <button type="button" className="schematic-check-rerun" onClick={() => void simulation.reload()} disabled={disabled}>再読込</button>
        <button type="button" className="schematic-check-close" onClick={onClose} aria-label="Close simulation">✕</button>
      </header>

      <div className="sim-content">
        {!view ? <p className="sim-empty">{simulation.error || '読み込み中…'}</p> : <>
          <section className="sim-section" aria-label="条件">
            <div className="sim-row">
              <label className="sim-field">
                <span>グラウンド(0 V)</span>
                <select value={draft.ground_net} disabled={disabled} onChange={(event) => simulation.edit({ ...draft, ground_net: event.target.value })}>
                  {nets.includes(draft.ground_net) ? null : <option value={draft.ground_net}>{draft.ground_net}(回路図にない)</option>}
                  {nets.map((net) => <option key={net} value={net}>{net}</option>)}
                </select>
              </label>
            </div>

            <div className="sim-subtitle">
              電源
              <span className="sim-subtitle-actions">
                <button type="button" disabled={disabled} onClick={() => addSource('voltage')}>＋ 電圧源</button>
                <button type="button" disabled={disabled} onClick={() => addSource('current')}>＋ 電流源</button>
              </span>
            </div>
            {draft.sources.length === 0 ? <p className="sim-hint">電源は回路図に部品を置かず、ネットに直接与えます(基板・BOM には出ません)。例: VCC に 5 V。</p> : null}
            {draft.sources.map((source, index) => (
              <SourceEditor
                key={source.id}
                source={source}
                nets={nets}
                ground={draft.ground_net}
                showAc={draft.analysis.kind === 'ac'}
                disabled={disabled}
                onChange={(next) => setSources(draft.sources.map((s, i) => (i === index ? next : s)))}
                onRemove={() => setSources(draft.sources.filter((_, i) => i !== index))}
              />
            ))}

            <div className="sim-subtitle">解析</div>
            <AnalysisEditor settings={draft} disabled={disabled} onChange={(analysis) => simulation.edit({ ...draft, analysis })} />
          </section>

          <div className="sim-actions">
            {simulation.running
              ? <button type="button" className="sim-primary" onClick={simulation.stop}>停止</button>
              : <button type="button" className="sim-primary" disabled={!netlist?.ok} onClick={() => void simulation.run()}>▶ 実行</button>}
            <button type="button" disabled={!canEdit || !simulation.dirty || simulation.saving || disabled} onClick={() => void simulation.save()}>
              {simulation.dirty ? '条件を保存' : '保存済み'}
            </button>
            {simulation.running ? <span className="sim-hint">計算中…(初回はエンジンの読み込みに数秒かかります)</span> : null}
          </div>
          {simulation.error ? <pre className="sim-error" role="alert">{simulation.error}</pre> : null}
          {simulation.notice ? <p className="sim-notice">{simulation.notice}</p> : null}

          {outcome ? (
            <section className={`sim-section sim-result ${simulation.stale ? 'sim-stale' : ''}`} aria-label="結果">
              <div className="sim-subtitle">
                結果 — {ANALYSIS_LABEL[outcome.settings.analysis.kind]}
                <span className="sim-meta">{Math.round(outcome.elapsedMs)} ms</span>
              </div>
              {simulation.stale ? <p className="sim-notice" role="status">⚠ 回路または条件が変更されました。この結果は変更前のものです。再実行してください。</p> : null}
              {outcome.settings.analysis.kind === 'operating_point'
                ? <OperatingPointTables outcome={outcome} />
                : <WaveformViewer processed={outcome.processed} />}
            </section>
          ) : null}

          <section className="sim-section" aria-label="診断">
            <div className="sim-subtitle">診断({diagnostics.length})</div>
            {diagnostics.length === 0 ? <p className="sim-hint">問題はありません。</p> : (
              <ul className="sim-diagnostics">
                {diagnostics.map((d, index) => {
                  const key = `${d.code}-${d.component_path ?? d.net ?? ''}-${index}`;
                  return (
                    <li key={key} className={`sim-diagnostic sim-diagnostic-${d.severity}`}>
                      <div className="sim-diagnostic-line">
                        <span className="sim-severity" aria-label={SEVERITY_LABEL[d.severity]}>{SEVERITY_ICON[d.severity]} {SEVERITY_LABEL[d.severity]}</span>
                        {d.refdes ? (
                          <button type="button" className="sim-link" onClick={() => d.component_path && onFocusComponent?.(d.component_path)}>{d.refdes}</button>
                        ) : null}
                        {d.net ? <span className="sim-net">{d.net}</span> : null}
                        <span className="sim-message">{d.message}</span>
                        {d.component_path && canEdit ? (
                          <button type="button" className="sim-link" onClick={() => setOpenOverride(openOverride === d.component_path ? null : d.component_path!)}>
                            設定
                          </button>
                        ) : null}
                      </div>
                      {d.component_path && openOverride === d.component_path ? (
                        <ComponentOverride
                          path={d.component_path}
                          value={draft.components?.[d.component_path]}
                          models={view.models}
                          disabled={disabled}
                          onChange={(next) => setOverride(d.component_path!, next)}
                        />
                      ) : null}
                    </li>
                  );
                })}
              </ul>
            )}
          </section>

          {netlist ? (
            <details className="sim-netlist">
              <summary>SPICE ネットリスト</summary>
              <pre>{netlist.netlist}</pre>
            </details>
          ) : null}
        </>}
      </div>
    </div>
  );
}

function OperatingPointTables({ outcome }: { outcome: NonNullable<Simulation['outcome']> }) {
  const { voltages, currents } = outcome.processed;
  const resistors = resistorCurrents(outcome.netlist, voltages);
  // Resistors are listed from their voltage drop above; skip their duplicate
  // savecurrents vectors.
  const resistorNames = new Set(resistors.map((r) => r.element));
  const kinds = new Map(outcome.netlist.elements.map((e) => [e.name, e.kind]));
  const deviceCurrents = currents
    .filter((c) => !resistorNames.has(c.element))
    // A BJT's substrate current (IS) is femtoamps of nothing on a discrete part.
    .filter((c) => !(kinds.get(c.element) === 'bjt' && c.quantity.startsWith('IS(')))
    // SPICE reports a voltage source's current flowing into its + terminal;
    // what a reader wants is the current it supplies.
    .map((c) => (kinds.get(c.element) === 'voltage_source'
      ? { ...c, quantity: '供給電流', value: -c.value }
      : c));
  const netNames = Object.keys(voltages).sort((a, b) => a.localeCompare(b));
  return (
    <div className="sim-op">
      <table>
        <caption>ネット電圧</caption>
        <thead><tr><th>ネット</th><th>電圧</th></tr></thead>
        <tbody>
          {netNames.map((net) => <tr key={net}><td>{net}</td><td>{formatSi(voltages[net], 'V')}</td></tr>)}
        </tbody>
      </table>
      <table>
        <caption>電流</caption>
        <thead><tr><th>部品</th><th>量</th><th>値</th></tr></thead>
        <tbody>
          {resistors.map((r) => (
            <tr key={r.element}><td>{r.refdes}</td><td>I(ΔV {formatSi(r.drop, 'V', 3)})</td><td>{formatSi(r.current, 'A')}</td></tr>
          ))}
          {deviceCurrents.map((c) => (
            <tr key={`${c.element}-${c.quantity}`}><td>{c.refdes ?? c.element}</td><td>{c.quantity}</td><td>{formatSi(c.value, 'A')}</td></tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
