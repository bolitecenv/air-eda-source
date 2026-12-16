import { useLabel } from '../../common/labels';
import { useText } from '../../common/language';
import type { usePcbController } from '../usePcbController';

type Controller = ReturnType<typeof usePcbController>;

export function PcbLengthMatchPanel({ controller }: { controller: Controller }) {
  const labelText = useLabel();
  const uiText = useText();
  const { meander, setMeander } = controller;
  const pitch = Number(meander.spacing_mm);
  const radius = pitch * Number(meander.radius_percent) / 200;
  const height = Number(meander.max_amplitude_mm);
  const valid = radius > 0 && radius <= pitch / 2 && height >= 2 * radius && Number(meander.min_amplitude_mm) > 0 && Number(meander.min_amplitude_mm) <= height;
  const span = 2 * pitch + 2 * radius;
  const arc = (x: number, y: number, turn: number) => `a${radius} ${radius} 0 0 ${turn} ${x} ${y}`;
  const leg = height - 2 * radius;
  const flat = pitch - 2 * radius;
  const cap = (sign: number, turn: number) => `${arc(radius, sign * radius, turn)} h${flat} ${arc(radius, -sign * radius, turn)}`;
  return (
    <>
      <h4 className="pcb-right-nav-subtitle">{uiText('ui.meander_tuning')}</h4>
      <div className="pcb-length-match">
        <p className="pcb-setting-hint">
          {uiText('ui.drag_along_a_straight_or_curved_track')}
        </p>
        <label className="pcb-setting-row" htmlFor="pcb-tune-target">
          <span>{uiText('ui.target_length_mm_2')}</span>
          <input
            id="pcb-tune-target"
            className="pcb-text-input"
            value={controller.lengthTuneTarget}
            onChange={(event) => controller.setLengthTuneTarget(event.target.value)}
            placeholder={uiText('ui.blank_for_free_tuning')}
            title={uiText('ui.target_net_length_or_selected_line_length')}
          />
        </label>
        <label className="pcb-setting-row" htmlFor="pcb-tune-tolerance">
          <span>{labelText('toleranceMm')}</span>
          <input
            id="pcb-tune-tolerance"
            className="pcb-text-input"
            value={controller.lengthTuneTolerance}
            onChange={(event) => controller.setLengthTuneTolerance(event.target.value)}
          />
        </label>
        <strong>{uiText('ui.meander_geometry')}</strong>
        {valid && (
          <svg role="img" aria-label={uiText('ui.rounded_meander_dimensions')}
            width="100%" height="112" viewBox={`${-pitch} ${-height * 1.22} ${span + 2 * pitch} ${height * 2.44}`}>
            <path d={`M${-pitch} 0 H${span + pitch}`} stroke="currentColor" opacity=".35" strokeDasharray="4 4" vectorEffect="non-scaling-stroke" />
            <path d={`M${-pitch} 0 H0 ${arc(radius, radius, 1)} v${leg} ${cap(1, 0)}
              v${-2 * (height - radius)} ${cap(-1, 1)} v${leg} ${arc(radius, radius, 0)} h${pitch}`}
              fill="none" stroke="#e57551" strokeWidth="5" strokeLinecap="round" vectorEffect="non-scaling-stroke" />
          </svg>
        )}
        {([
          ['min_amplitude_mm', uiText('ui.min_amplitude_mm')],
          ['max_amplitude_mm', uiText('ui.max_amplitude_mm')],
          ['spacing_mm', uiText('ui.pitch_mm')],
          ['radius_percent', uiText('ui.bend_radius')],
        ] as const).map(([key, label]) => (
          <label className="pcb-setting-row" key={key}>
            <span>{label}</span>
            <input className="pcb-text-input" type="number" min={key === 'radius_percent' ? 1 : 0.01}
              max={key === 'radius_percent' ? 100 : undefined} step={key === 'radius_percent' ? 1 : 0.01}
              value={meander[key]} onChange={event => setMeander({ ...meander, [key]: event.target.value })} />
          </label>
        ))}
        <p className="pcb-setting-hint">{valid
          ? uiText('ui.radius_0_mm_100_gives_semicircles_drag', radius.toFixed(3))
          : uiText('ui.check_amplitude_and_radius_maximum_amplitude_must')}</p>
        {controller.tunePreview && controller.tunePreview.teeth > 0 && (
          <output className="pcb-setting-hint">
            {uiText('ui.selected_span')} {(controller.tunePreview.runLen / 10).toFixed(2)} mm → {(controller.tunePreview.fullLen / 10).toFixed(2)} mm<br />
            {uiText('ui.turns')} {controller.tunePreview.teeth} · {uiText('ui.amplitude')} {(controller.tunePreview.amplitude / 10).toFixed(3)} mm
          </output>
        )}
        {controller.tunePreview?.teeth === 0 && (
          <output className="pcb-setting-hint">
            {uiText('ui.no_turn_fits_between_the_yellow_markers')}
          </output>
        )}
        <p className="pcb-tune-instructions">{uiText('ui.release_to_commit_esc_to_cancel')}</p>
      </div>

      <h4 className="pcb-right-nav-subtitle">{uiText('ui.length_match')}</h4>
      <div className="pcb-length-match">
        <p className="pcb-setting-hint">
          {uiText('ui.inserts_meanders_on_straight_segments_of_shorter')}
        </p>
        <label className="pcb-setting-row" htmlFor="pcb-length-nets">
          <span>{labelText('nets')}</span>
          <input
            id="pcb-length-nets"
            className="pcb-text-input"
            value={controller.lengthMatchNets}
            onChange={(event) => controller.setLengthMatchNets(event.target.value)}
            placeholder={labelText('prefixOrCommaListE')}
          />
        </label>
        <label className="pcb-setting-row" htmlFor="pcb-length-target">
          <span>{labelText('targetMm')}</span>
          <input
            id="pcb-length-target"
            className="pcb-text-input"
            value={controller.lengthMatchTarget}
            onChange={(event) => controller.setLengthMatchTarget(event.target.value)}
            placeholder={labelText('autoLongest')}
          />
        </label>
        <label className="pcb-setting-row" htmlFor="pcb-length-tolerance">
          <span>{labelText('toleranceMm')}</span>
          <input
            id="pcb-length-tolerance"
            className="pcb-text-input"
            value={controller.lengthMatchTolerance}
            onChange={(event) => controller.setLengthMatchTolerance(event.target.value)}
          />
        </label>
        <button
          type="button"
          className="pcb-sync-button pcb-sync-button-primary"
          onClick={() => controller.matchLengths()}
          disabled={controller.lengthMatchBusy || controller.diffPairBusy}
        >
          {controller.lengthMatchBusy ? 'Matching…' : 'Run Length Match'}
        </button>
        <button
          type="button"
          className="pcb-sync-button"
          onClick={() => controller.matchLengths(true)}
          disabled={!controller.lengthMatchNets.trim() || controller.lengthMatchBusy || controller.diffPairBusy}
        >
          {uiText('ui.simplify_at_fixed_lengths')}
        </button>
        <p className="pcb-setting-hint">
          {uiText('ui.select_nets_above_to_reduce_bends_while')}
        </p>
        <button
          type="button"
          className="pcb-sync-button"
          onClick={() => controller.matchLengths("bezier")}
          disabled={!controller.lengthMatchNets.trim() || controller.lengthMatchBusy || controller.diffPairBusy}
        >
          {uiText('ui.route_meander_approaches_with_b_zier_curves')}
        </button>
        <p className="pcb-setting-hint">
          {uiText('ui.for_unbranched_single_layer_traces_with_semicircular')}
        </p>
        <details>
          <summary>{uiText('ui.dense_group_tuning')}</summary>
          <p className="pcb-setting-hint">
            {uiText('ui.match_each_group_to_its_longest_signal')}
          </p>
          <p className="pcb-setting-hint">
            {uiText('ui.example_first_net_of_each_signal_is')}
            <code>[[["DQ0"],["DQ1"]],[["CLK","CLK_R"],["CMD"]]]</code>
          </p>
          <input
            aria-label={uiText('ui.dense_tuning_groups_json')}
            type="file" accept=".json,application/json"
            disabled={controller.lengthMatchBusy || controller.diffPairBusy}
            onChange={(event) => {
              const file = event.currentTarget.files?.[0];
              event.currentTarget.value = '';
              if (file) void controller.matchLengths(false, file);
            }}
          />
        </details>
        {controller.lengthMatchBusy ? <button type="button" className="pcb-sync-button" onClick={controller.cancelLengthMatching}>{uiText('ui.cancel_computation')}</button> : null}
        {controller.lengthMatchResult ? (
          <div className="pcb-length-match-results">
            <p className="pcb-length-match-summary">
              {uiText('ui.target_0_mm_1_nets_2_segments', (controller.lengthMatchResult.target / 10).toFixed(1), controller.lengthMatchResult.nets_matched, controller.lengthMatchResult.traces_added)}
            </p>
            <ul className="pcb-length-match-list">
              {controller.lengthMatchResult.results
                .filter((r) => r.traces_added > 0)
                .sort((a, b) => (b.after - b.before) - (a.after - a.before))
                .map((r) => (
                  <li key={r.net}>
                    <span className="pcb-net-progress-name">{r.net}</span>
                    <span className="pcb-net-progress-ratio">
                      {(r.before / 10).toFixed(1)}→{(r.after / 10).toFixed(1)}mm
                    </span>
                  </li>
                ))}
            </ul>
          </div>
        ) : null}
      </div>

      <h4 className="pcb-right-nav-subtitle">{uiText('ui.differential_pair_length_match')}</h4>
      <div className="pcb-diff-pair">
        <p className="pcb-setting-hint">
          {uiText('ui.matches_both_nets_of_each_pair_to')}
        </p>
        <div className="pcb-diff-pair-actions">
          <button type="button" className="pcb-sync-button" onClick={() => controller.detectDiffPairs()}>
            {uiText('ui.detect_pairs')}
          </button>
          <button
            type="button"
            className="pcb-sync-button pcb-sync-button-primary"
            onClick={controller.matchDiffPairs}
            disabled={controller.diffPairBusy || controller.lengthMatchBusy || controller.diffPairs.length === 0}
            title={uiText('ui.match_each_detected_pair_to_the_longer')}
          >
            {controller.diffPairBusy ? 'Matching…' : `Match Pairs (${controller.diffPairs.length})`}
          </button>
          {controller.diffPairBusy ? <button type="button" className="pcb-sync-button" onClick={controller.cancelLengthMatching}>{uiText('ui.cancel_computation')}</button> : null}
        </div>
        <label className="pcb-setting-row" htmlFor="pcb-diff-manual">
          <span>{uiText('ui.manual_pairs')}</span>
          <input
            id="pcb-diff-manual"
            className="pcb-text-input"
            value={controller.diffPairManual}
            onChange={(event) => controller.setDiffPairManual(event.target.value)}
            placeholder={labelText('exUSBDPUSB')}
            title={uiText('ui.comma_separated_net_names_paired_two_at')}
          />
        </label>
        <div className="pcb-diff-pair-row">
          <label className="pcb-setting-row" htmlFor="pcb-diff-offset">
            <span>{uiText('ui.intra_pair_offset_mm')}</span>
            <input
              id="pcb-diff-offset"
              className="pcb-text-input"
              value={controller.diffPairOffset}
              onChange={(event) => controller.setDiffPairOffset(event.target.value)}
              title={uiText('ui.0_for_exact_match_use_a_positive')}
            />
          </label>
          <label className="pcb-setting-row" htmlFor="pcb-diff-tolerance">
            <span>{labelText('toleranceMm')}</span>
            <input
              id="pcb-diff-tolerance"
              className="pcb-text-input"
              value={controller.diffPairTolerance}
              onChange={(event) => controller.setDiffPairTolerance(event.target.value)}
            />
          </label>
        </div>
        {controller.diffPairs.length > 0 ? (
          <ul className="pcb-diff-pair-list">
            {controller.diffPairs.map((pair) => {
              const delta = Math.abs(pair.lenPlus - pair.lenMinus);
              return (
                <li key={`${pair.base}-${pair.plus}-${pair.minus}`} className="pcb-diff-pair-item">
                  <span className="pcb-diff-pair-name">{pair.base}</span>
                  <span className="pcb-diff-pair-nets">
                    <span className="pcb-diff-pair-badge pcb-diff-pair-plus">+</span> {pair.plus} {pair.lenPlus > 0 ? `${(pair.lenPlus / 10).toFixed(1)}mm` : '—'}
                    <span className="pcb-diff-pair-badge pcb-diff-pair-minus">−</span> {pair.minus} {pair.lenMinus > 0 ? `${(pair.lenMinus / 10).toFixed(1)}mm` : '—'}
                  </span>
                  <span className="pcb-diff-pair-delta">Δ {(delta / 10).toFixed(1)}mm</span>
                </li>
              );
            })}
          </ul>
        ) : (
          <p className="pcb-diff-pair-empty">{uiText('ui.no_pairs_detected_click_detect_pairs_or')}</p>
        )}
        {controller.diffPairResult ? (
          <div className="pcb-length-match-results">
            <p className="pcb-length-match-summary">
              {uiText('ui.0_pairs_processed_total_1_segments', controller.diffPairResult.length, controller.diffPairResult.reduce((s, r) => s + r.tracesAdded, 0))}
            </p>
            <ul className="pcb-length-match-list">
              {controller.diffPairResult
                .filter((r) => r.tracesAdded > 0)
                .map((r) => (
                  <li key={r.base}>
                    <span className="pcb-net-progress-name">{r.base}</span>
                    <span className="pcb-net-progress-ratio">
                      {r.plus} {(r.beforePlus / 10).toFixed(1)}→{(r.afterPlus / 10).toFixed(1)}mm ·{' '}
                      {r.minus} {(r.beforeMinus / 10).toFixed(1)}→{(r.afterMinus / 10).toFixed(1)}mm
                    </span>
                  </li>
                ))}
            </ul>
          </div>
        ) : null}
      </div>
    </>
  );
}
