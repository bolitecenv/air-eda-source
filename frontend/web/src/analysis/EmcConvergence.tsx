import { type TextLookup, localText } from '../common/catalog';
import { useText } from '../common/language';
import { useRef } from 'react';
export type MeshStudyOptions = { enabled: boolean; max_levels: number; refinement_factor: number; time_budget_seconds?: number };
export const defaultMeshStudy: MeshStudyOptions = { enabled: true, max_levels: 3, refinement_factor: 1.5, time_budget_seconds: 1800 };
export type MeshDeltas = { peak_field_db: number; radiated_power_relative: number; s11_complex_absolute: number; directivity_db: number; pattern_peak_normalized: number };
type Level = { dielectric_cells?: number[]; port_model?: { resolved: boolean; aperture_mm?: number }; topology_check?: { resolved: boolean; physical_components?: number; mesh_components?: number }; cache_hit?: boolean; level: number; mesh_step_mm: number; min_step_mm?: number; cells: number; issues: string[]; elapsed_seconds: number; energy_decay_confirmed: boolean; samples: { frequency_mhz: number; peak_e_dbuv_m: number; radiated_power_w: number; s11_db: number }[] };
export type MeshCheck = { state: string; stop_reason: string | null; detail?: string; max_levels: number; refinement_factor: number; required_consecutive_passes: number; consecutive_passes: number; thresholds: MeshDeltas; levels: Level[]; comparisons: { from_level: number; to_level: number; passed: boolean; issues: string[]; frequencies: { frequency_mhz: number; within_tolerance: boolean; deltas: MeshDeltas }[] }[] };
export type MeshProgress = { current_level: number; current_mesh_step_mm?: number; mesh_check: MeshCheck; stage?: {phase: string; cells: number; min_step_mm: number; actual_timesteps?: number; max_timesteps: number; last_energy_db?: number; target_energy_db?: number; elapsed_seconds: number} | null };
export function meshCheckLabel(check: MeshCheck | undefined = undefined, uiText: TextLookup = (key, ...args) => localText('ja', key, ...args)): string {
  if (check?.state === 'converged' && (!check.levels?.length || !check.levels.every(l => l.topology_check?.resolved === true))) return uiText('ui.conductor_connectivity_unverified_convergence_unconfirmed');
  if (check?.state === 'converged' && !check.levels.every(l => l.port_model?.resolved === true)) return uiText('ui.feed_dimensions_unverified_convergence_unconfirmed');
  return ({ converged: uiText('ui.within_mesh_comparison_limits'), not_converged: uiText('ui.not_converged'), incomplete: uiText('ui.convergence_check_incomplete'), running: uiText('ui.checking_mesh_convergence') } as Record<string, string>)[check?.state ?? ''] ?? uiText('ui.single_mesh_convergence_unconfirmed');
}
const n = (value: number) => Number.isFinite(value) ? Number(value.toPrecision(4)).toString() : '—';
export function EmcConvergence({ check, progress, frequencyMhz, expanded = false }: { check?: MeshCheck; progress?: MeshProgress; frequencyMhz?: number; expanded?: boolean }) {
  const uiText = useText();
  const modal = useRef<HTMLDialogElement>(null);
  const reasons: Record<string, string> = { mesh_topology: uiText('ui.the_mesh_contains_shorted_open_or_missing'), insufficient_remaining_levels: uiText('ui.after_at_least_three_levels_too_few'), numerical_quality: uiText('ui.convergence_is_unknown_because_decay_resolution_or'), criteria_met: uiText('ui.all_frequencies_passed_two_consecutive_comparisons'), level_limit: uiText('ui.maximum_refinement_levels_reached_refine_the_initial'), mesh_limit: uiText('ui.the_next_mesh_exceeds_the_cell_limit'), minimum_step: uiText('ui.minimum_mesh_spacing_of_0_05_mm'), time_limit: uiText('ui.time_budget_reached_showing_the_last_completed'), solver_failed: uiText('ui.the_next_level_did_not_finish_showing') };
  const issueLabels: Record<string, string> = { port_geometry: uiText('ui.feed_dimensions_unverified'), mesh_topology: uiText('ui.conductor_connectivity_unverified'), energy_decay: uiText('ui.insufficient_time_domain_decay'), feature_resolution: uiText('ui.insufficient_trace_or_hole_resolution'), power_balance: uiText('ui.poor_power_balance'), angular_integral: uiText('ui.full_sphere_power_integration_error'), nonfinite: uiText('ui.invalid_numerical_value'), mesh_not_refined: uiText('ui.mesh_refinement_unverified') };
  const c = progress?.mesh_check ?? check;
  if (!c) return <p className="pcb-dc-warning">{uiText('ui.single_mesh_enable_automatic_mesh_comparison_and')}</p>;
  const topologyUnverified = c.levels.some(l => l.topology_check?.resolved !== true);
  const feedUnverified = c.levels.some(l => l.port_model?.resolved !== true);
  const frequency = frequencyMhz ?? c.levels[0]?.samples[0]?.frequency_mhz;
  return <section className={`pcb-emc-convergence state-${(topologyUnverified || feedUnverified) && c.state === 'converged' ? 'incomplete' : c.state}`} aria-label={uiText('ui.emc_mesh_convergence')} aria-live="polite">
    <strong>{meshCheckLabel(c, uiText)}</strong>
    {topologyUnverified && <p className="pcb-dc-warning">{uiText('ui.conductor_connectivity_was_not_verified_on_this')}</p>}
    {feedUnverified && <p className="pcb-dc-warning">{uiText('ui.this_result_uses_an_unverified_feed_size')}</p>}
    {!expanded && <><button onClick={() => modal.current?.showModal()}>{uiText('ui.enlarge_convergence_comparison')}</button><dialog ref={modal} className="pcb-emc-dialog" aria-label={uiText('ui.emc_convergence_comparison_details')}><button onClick={() => modal.current?.close()}>{uiText('ui.close')}</button><EmcConvergence check={check} progress={progress} frequencyMhz={frequencyMhz} expanded /></dialog></>}
    {c.state === 'running' && <p>{uiText('ui.levels')} {progress?.current_level ?? c.levels.length + 1} / {c.max_levels} {uiText('ui.in_progress')}{progress?.current_mesh_step_mm != null ? ` · ${n(progress.current_mesh_step_mm)} mm` : ''}</p>}
    {c.state === 'running' && progress?.stage && <p>
      {({operator:uiText('ui.preparing_grid_and_materials'),time_domain:uiText('ui.solving_in_the_time_domain'),far_field:uiText('ui.computing_the_far_field'),two_port:uiText('ui.computing_transmission_and_reflection')} as Record<string,string>)[progress.stage.phase] ?? progress.stage.phase}
      {' · '}{progress.stage.cells.toLocaleString()} {uiText('ui.cells_minimum_width')} {n(progress.stage.min_step_mm)} mm
      <br />{progress.stage.actual_timesteps?.toLocaleString() ?? '—'} / {progress.stage.max_timesteps.toLocaleString()} {uiText('ui.steps')} {n(progress.stage.elapsed_seconds)} {uiText('ui.seconds')}
      {progress.stage.last_energy_db != null && <> {uiText('ui.energy')} {n(progress.stage.last_energy_db)} dB{progress.stage.target_energy_db != null && uiText('ui.target_0_db', n(progress.stage.target_energy_db))}</>}
    </p>}
    <p>{uiText('ui.consecutive_passes')} {c.consecutive_passes} / {c.required_consecutive_passes} {uiText('ui.completed_2')} {c.levels.length} {uiText('ui.levels')}</p>
    {c.stop_reason && <p>{reasons[c.stop_reason] ?? c.stop_reason}</p>}
    {c.detail && <details><summary>{uiText('ui.stopping_reason_details')}</summary><p>{c.detail}</p></details>}
    {c.levels.length > 0 && <>
      <p>{frequency} {uiText('ui.mhz_comparison_the_map_shows_the_finest')}</p>
      <div className="pcb-emc-table-scroll"><table><caption>{uiText('ui.results_by_mesh')}</caption><thead><tr><th>{uiText('ui.levels')}</th><th>{uiText('ui.nominal_spacing_mm')}</th><th>{uiText('ui.minimum_spacing_mm')}</th><th>{uiText('ui.interlayer_subdivisions')}</th><th>{uiText('ui.cells')}</th><th>{uiText('ui.time_s')}</th><th>{uiText('ui.peak_field_db_v_m')}</th><th>{uiText('ui.radiated_power_w')}</th><th>S11 dB</th><th>{uiText('ui.quality')}</th></tr></thead><tbody>{c.levels.map((l) => {
        const s = l.samples.find((s) => s.frequency_mhz === frequency);
        return <tr key={l.level}><td>{l.level}</td><td>{n(l.mesh_step_mm)}</td><td>{l.min_step_mm == null ? '—' : n(l.min_step_mm)}</td><td>{l.dielectric_cells?.length ? l.dielectric_cells.join(' / ') : '—'}</td><td>{l.cells.toLocaleString()}</td><td>{l.cache_hit ? uiText('ui.reused_saved_computation') : n(l.elapsed_seconds)}</td><td>{s ? n(s.peak_e_dbuv_m) : '—'}</td><td>{s ? n(s.radiated_power_w) : '—'}</td><td>{s ? n(s.s11_db) : '—'}</td><td>{l.issues.length ? l.issues.map((v) => issueLabels[v] ?? v).join(' / ') : l.topology_check?.resolved === true ? (l.port_model?.resolved === true ? uiText('ui.connectivity_and_feed_verified') : uiText('ui.feed_dimensions_unverified_2')) : uiText('ui.conductor_connectivity_unverified_2')}</td></tr>;
      })}</tbody></table></div>
    </>}
    {c.comparisons.map((comparison) => <details key={comparison.to_level} open={comparison.to_level === c.levels.length}>
      <summary>{uiText('ui.levels')} {comparison.from_level} → {comparison.to_level}：{comparison.passed ? uiText('ui.all_frequencies_within_limits') : uiText('ui.outside_limits_or_undetermined')}</summary>
      {comparison.issues.length > 0 && <p>{comparison.issues.map((v) => issueLabels[v] ?? v).join(' / ')}</p>}
      <div className="pcb-emc-table-scroll"><table><caption>{uiText('ui.changes_across_all_frequencies')}</caption><thead><tr><th>MHz</th><th>{uiText('ui.field_db')}</th><th>{uiText('ui.radiated_power')}</th><th>{uiText('ui.complex_s11_difference')}</th><th>{uiText('ui.directivity_db')}</th><th>{uiText('ui.pattern_difference')}</th></tr></thead><tbody>{comparison.frequencies.map((r) => <tr key={r.frequency_mhz} data-within-tolerance={r.within_tolerance}><td>{r.frequency_mhz}</td><td>{n(r.deltas.peak_field_db)}</td><td>{n(r.deltas.radiated_power_relative * 100)}</td><td>{n(r.deltas.s11_complex_absolute)}</td><td>{n(r.deltas.directivity_db)}</td><td>{n(r.deltas.pattern_peak_normalized * 100)}</td></tr>)}</tbody></table></div>
    </details>)}
    <small>{uiText('ui.criteria_field_difference')} {c.thresholds.peak_field_db} {uiText('ui.db_radiated_power_difference')} {c.thresholds.radiated_power_relative * 100}{uiText('ui.complex_s11_difference_2')} {c.thresholds.s11_complex_absolute}{uiText('ui.directivity_difference')} {c.thresholds.directivity_db} {uiText('ui.db_full_sphere_pattern_difference')} {c.thresholds.pattern_peak_normalized * 100}{uiText('ui.normalized_to_peak_field')}</small>
    <p>{uiText('ui.this_comparison_checks_mesh_convergence_for_the')}</p>
  </section>;
}
