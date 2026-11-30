import { useRef } from 'react';
export type MeshStudyOptions = { enabled: boolean; max_levels: number; refinement_factor: number; time_budget_seconds?: number };
export const defaultMeshStudy: MeshStudyOptions = { enabled: true, max_levels: 3, refinement_factor: 1.5, time_budget_seconds: 1800 };
export type MeshDeltas = { peak_field_db: number; radiated_power_relative: number; s11_complex_absolute: number; directivity_db: number; pattern_peak_normalized: number };
type Level = { dielectric_cells?: number[]; port_model?: { resolved: boolean; aperture_mm?: number }; topology_check?: { resolved: boolean; physical_components?: number; mesh_components?: number }; cache_hit?: boolean; level: number; mesh_step_mm: number; min_step_mm?: number; cells: number; issues: string[]; elapsed_seconds: number; energy_decay_confirmed: boolean; samples: { frequency_mhz: number; peak_e_dbuv_m: number; radiated_power_w: number; s11_db: number }[] };
export type MeshCheck = { state: string; stop_reason: string | null; detail?: string; max_levels: number; refinement_factor: number; required_consecutive_passes: number; consecutive_passes: number; thresholds: MeshDeltas; levels: Level[]; comparisons: { from_level: number; to_level: number; passed: boolean; issues: string[]; frequencies: { frequency_mhz: number; within_tolerance: boolean; deltas: MeshDeltas }[] }[] };
export type MeshProgress = { current_level: number; current_mesh_step_mm?: number; mesh_check: MeshCheck; stage?: {phase: string; cells: number; min_step_mm: number; actual_timesteps?: number; max_timesteps: number; last_energy_db?: number; target_energy_db?: number; elapsed_seconds: number} | null };
export function meshCheckLabel(check?: MeshCheck): string {
  if (check?.state === 'converged' && (!check.levels?.length || !check.levels.every(l => l.topology_check?.resolved === true))) return '導体接続未検証・収束未確認';
  if (check?.state === 'converged' && !check.levels.every(l => l.port_model?.resolved === true)) return '給電寸法未検証・収束未確認';
  return ({ converged: 'メッシュ比較基準内', not_converged: '未収束', incomplete: '収束確認が未完了', running: 'メッシュ収束を確認中' } as Record<string, string>)[check?.state ?? ''] ?? '単一メッシュ・収束未確認';
}
const reasons: Record<string, string> = { mesh_topology: '格子上で導体の短絡・断線・消失を検出したため、時間領域の計算を止めました。メッシュを細かくして再実行してください。', insufficient_remaining_levels: '残りの段階がすべて合格しても連続2回の合格に届かないため、3段階以上の比較結果を保存して早期終了しました。さらに細かいメッシュを調べるには最大段階を増やしてください。', numerical_quality: '時間減衰・解像度・電力収支などの計算品質を確認できず、収束を判定できません。', criteria_met: '連続2回の比較が全周波数で基準内です。', level_limit: '最大計算段階に達しました。初期メッシュを細かくするか、最大段階を増やしてください。', mesh_limit: '次のメッシュがセル数の上限に達しました。最後まで計算できた段階を表示します。', minimum_step: 'メッシュ幅の下限0.05 mmに達しました。', time_limit: '計算時間の上限に達しました。最後まで計算できた段階を表示します。', solver_failed: '次の段階の計算を完了できませんでした。最後の完了結果を表示します。' };
const issueLabels: Record<string, string> = { port_geometry: '給電寸法を確認できない', mesh_topology: '導体接続を確認できない', energy_decay: '時間領域の減衰不足', feature_resolution: '配線・穴の解像度不足', power_balance: '電力収支不良', angular_integral: '全球電力積分誤差', nonfinite: '無効な数値', mesh_not_refined: '格子の細分化を確認できない' };
const n = (value: number) => Number.isFinite(value) ? Number(value.toPrecision(4)).toString() : '—';
export function EmcConvergence({ check, progress, frequencyMhz, expanded = false }: { check?: MeshCheck; progress?: MeshProgress; frequencyMhz?: number; expanded?: boolean }) {
  const modal = useRef<HTMLDialogElement>(null);
  const c = progress?.mesh_check ?? check;
  if (!c) return <p className="pcb-dc-warning">単一メッシュ・収束未確認。自動メッシュ比較を有効にして再実行できます。</p>;
  const topologyUnverified = c.levels.some(l => l.topology_check?.resolved !== true);
  const feedUnverified = c.levels.some(l => l.port_model?.resolved !== true);
  const frequency = frequencyMhz ?? c.levels[0]?.samples[0]?.frequency_mhz;
  return <section className={`pcb-emc-convergence state-${(topologyUnverified || feedUnverified) && c.state === 'converged' ? 'incomplete' : c.state}`} aria-label="EMCメッシュ収束状況" aria-live="polite">
    <strong>{meshCheckLabel(c)}</strong>
    {topologyUnverified && <p className="pcb-dc-warning">この履歴は格子上の導体接続を確認できていません。旧版では銅箔間の隙間が短絡する場合があるため、現在のソルバーで再計算してください。</p>}
    {feedUnverified && <p className="pcb-dc-warning">この履歴は固定寸法の給電面を検証していません。点給電の実効寸法は格子で変わるため、給電面を指定して再計算してください。</p>}
    {!expanded && <><button onClick={() => modal.current?.showModal()}>収束比較を拡大</button><dialog ref={modal} className="pcb-emc-dialog" aria-label="EMC収束比較の詳細"><button onClick={() => modal.current?.close()}>閉じる</button><EmcConvergence check={check} progress={progress} frequencyMhz={frequencyMhz} expanded /></dialog></>}
    {c.state === 'running' && <p>段階 {progress?.current_level ?? c.levels.length + 1} / {c.max_levels} を計算中{progress?.current_mesh_step_mm != null ? ` · ${n(progress.current_mesh_step_mm)} mm` : ''}</p>}
    {c.state === 'running' && progress?.stage && <p>
      {({operator:'格子・材料を準備中',time_domain:'時間領域を計算中',far_field:'遠方界を集計中',two_port:'透過・反射特性を集計中'} as Record<string,string>)[progress.stage.phase] ?? progress.stage.phase}
      {' · '}{progress.stage.cells.toLocaleString()} セル · 最小幅 {n(progress.stage.min_step_mm)} mm
      <br />{progress.stage.actual_timesteps?.toLocaleString() ?? '—'} / {progress.stage.max_timesteps.toLocaleString()} ステップ · {n(progress.stage.elapsed_seconds)} 秒
      {progress.stage.last_energy_db != null && <> · エネルギー {n(progress.stage.last_energy_db)} dB{progress.stage.target_energy_db != null && ` / 目標 ${n(progress.stage.target_energy_db)} dB`}</>}
    </p>}
    <p>連続合格 {c.consecutive_passes} / {c.required_consecutive_passes} 回 · 完了 {c.levels.length} 段階</p>
    {c.stop_reason && <p>{reasons[c.stop_reason] ?? c.stop_reason}</p>}
    {c.detail && <details><summary>停止理由の詳細</summary><p>{c.detail}</p></details>}
    {c.levels.length > 0 && <>
      <p>{frequency} MHz の比較。地図は最後に完了した最細メッシュの結果です。層間の分割数は、各銅箔層の間を厚み方向に分けた数です。</p>
      <div className="pcb-emc-table-scroll"><table><caption>メッシュごとの計算結果</caption><thead><tr><th>段階</th><th>基準幅 mm</th><th>最小幅 mm</th><th>層間の分割数</th><th>セル数</th><th>時間 秒</th><th>最大電界 dBµV/m</th><th>放射 W</th><th>S11 dB</th><th>品質</th></tr></thead><tbody>{c.levels.map((l) => {
        const s = l.samples.find((s) => s.frequency_mhz === frequency);
        return <tr key={l.level}><td>{l.level}</td><td>{n(l.mesh_step_mm)}</td><td>{l.min_step_mm == null ? '—' : n(l.min_step_mm)}</td><td>{l.dielectric_cells?.length ? l.dielectric_cells.join(' / ') : '—'}</td><td>{l.cells.toLocaleString()}</td><td>{l.cache_hit ? "保存済み計算を再利用" : n(l.elapsed_seconds)}</td><td>{s ? n(s.peak_e_dbuv_m) : '—'}</td><td>{s ? n(s.radiated_power_w) : '—'}</td><td>{s ? n(s.s11_db) : '—'}</td><td>{l.issues.length ? l.issues.map((v) => issueLabels[v] ?? v).join(' / ') : l.topology_check?.resolved === true ? (l.port_model?.resolved === true ? '接続確認済み・給電確認済み' : '給電寸法未検証') : '導体接続未検証'}</td></tr>;
      })}</tbody></table></div>
    </>}
    {c.comparisons.map((comparison) => <details key={comparison.to_level} open={comparison.to_level === c.levels.length}>
      <summary>段階 {comparison.from_level} → {comparison.to_level}：{comparison.passed ? '全周波数で基準内' : '基準外／判定不可'}</summary>
      {comparison.issues.length > 0 && <p>{comparison.issues.map((v) => issueLabels[v] ?? v).join(' / ')}</p>}
      <div className="pcb-emc-table-scroll"><table><caption>全周波数の変化量</caption><thead><tr><th>MHz</th><th>電界 ΔdB</th><th>放射 Δ%</th><th>複素S11差</th><th>指向性 ΔdB</th><th>パターン差 %</th></tr></thead><tbody>{comparison.frequencies.map((r) => <tr key={r.frequency_mhz} data-within-tolerance={r.within_tolerance}><td>{r.frequency_mhz}</td><td>{n(r.deltas.peak_field_db)}</td><td>{n(r.deltas.radiated_power_relative * 100)}</td><td>{n(r.deltas.s11_complex_absolute)}</td><td>{n(r.deltas.directivity_db)}</td><td>{n(r.deltas.pattern_peak_normalized * 100)}</td></tr>)}</tbody></table></div>
    </details>)}
    <small>判定基準：電界差 ≤ {c.thresholds.peak_field_db} dB、放射電力差 ≤ {c.thresholds.radiated_power_relative * 100}%、複素S11差 ≤ {c.thresholds.s11_complex_absolute}、指向性差 ≤ {c.thresholds.directivity_db} dB、全球パターン差 ≤ {c.thresholds.pattern_peak_normalized * 100}%（ピーク電界で正規化）。</small>
    <p>これは指定したモデルのメッシュ比較です。空気領域・PML・角度刻み・材料モデルの検証や、EMC規格の合否判定は別途必要です。</p>
  </section>;
}
