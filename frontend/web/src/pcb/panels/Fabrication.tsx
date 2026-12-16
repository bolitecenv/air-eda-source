import { useLabel } from '../../common/labels';
import { useState } from 'react';
import { useText } from '../../common/language';
import { buildUp, initialProfile, orders, template, type Profile, type Stackup, type Ply } from '../fabrication';
import type { DesignRulesConfig, PcbDesignRules, ViaInPadPlan } from '../usePcbDesignRules';
import './fabrication.css';

export function ViaPlanField({
  value,
  change,
  disabled,
  laser,
}: {
  value: ViaInPadPlan;
  change: (p: ViaInPadPlan) => void;
  disabled?: boolean;
  laser: boolean;
}) {
  const uiText = useText();
  return (
    <label className="pcb-dr-field">
      <span className="pcb-dr-field-label">{uiText('ui.via_in_pad_plan')}</span>
      <select
        className="pcb-dr-preset-select"
        value={value}
        disabled={disabled}
        onChange={(e) => change(e.target.value as ViaInPadPlan)}
      >
        <option value="unspecified">{uiText('ui.unspecified')}</option>
        <option disabled={!laser} value="copper_filled_planarized">
          {uiText('ui.copper_fill_and_planarization_laser')}
        </option>
        <option value="epoxy_filled_capped">{uiText('ui.epoxy_fill_and_copper_cap')}</option>
        <option disabled={!laser} value="both">
          {uiText('ui.both_processes')}
        </option>
      </select>
    </label>
  );
}

export function ProfileFields({
  value: p,
  change,
  fixed = false,
}: {
  value: Profile;
  change: (p: Profile) => void;
  fixed?: boolean;
}) {
  const labelText = useLabel();
  const t = useText();
  return (
    <fieldset className="fab-profile">
      <legend>JLCPCB · FR-4</legend>
      <label>
        {t('ui.copper_layers')}
        <select
          disabled={fixed}
          value={p.layer_count}
          onChange={(e) => {
            const layer_count = Number(e.target.value);
            change({ ...p, layer_count, hdi_steps: Math.min(p.hdi_steps, orders(layer_count).length - 1) });
          }}
        >
          {Array.from({ length: 10 }, (_, i) => (
            <option key={i}>{2 * i + 2}</option>
          ))}
        </select>
      </label>
      <label>
        {t('ui.build_up')}
        <select
          value={p.hdi_steps}
          onChange={(e) => {
            const hdi_steps = Number(e.target.value);
            change({ ...p, hdi_steps, finish: hdi_steps ? 'ENIG' : p.finish });
          }}
        >
          {orders(p.layer_count).map((n) => (
            <option key={n} value={n}>
              {n ? 'HDI ' + buildUp(p.layer_count, n) : t('ui.standard')}
            </option>
          ))}
        </select>
      </label>
      <label>
        {t('ui.finish')}
        <select
          disabled={p.hdi_steps > 0}
          value={p.finish}
          onChange={(e) => change({ ...p, finish: e.target.value as Profile['finish'] })}
        >
          <option>ENIG</option>
          <option value="Lead-free HASL">{labelText('leadFreeHASL')}</option>
          <option>OSP</option>
        </select>
      </label>
      <label>
        {t('ui.thickness_mm_2')}
        <input
          type="number"
          min={0.4}
          max={4.5}
          step="any"
          placeholder={t('ui.optional')}
          value={p.thickness_mm ?? ''}
          onChange={(e) => change({ ...p, thickness_mm: e.target.value ? Number(e.target.value) : undefined })}
        />
      </label>
      <div className="fab-strata" aria-label={t('ui.layer_cross_section')}>
        {Array.from({ length: p.layer_count }, (_, i) => (
          <span key={i} data-build={i < p.hdi_steps || i >= p.layer_count - p.hdi_steps} title={'L' + (i + 1)} />
        ))}
      </div>
      <small>
        {p.hdi_steps
          ? t('ui.copper_filled_laser_vias_and_epoxy_filled')
          : t('ui.through_vias')}
      </small>
    </fieldset>
  );
}

function StackTable({ stack, change }: { stack: Stackup; change: (s: Stackup) => void }) {
  const labelText = useLabel();
  const t = useText();
  const patch = (i: number, fields: Partial<Ply>) =>
    change({ ...stack, layers: stack.layers.map((row, j) => (i === j ? { ...row, ...fields } : row)) });
  const total = stack.layers.reduce(
    (sum, l) => sum + (['core', 'prepreg', 'copper'].includes(l.kind) ? (l.thickness_mm ?? 0) : 0),
    0,
  );
  return (
    <div className="fab-stack">
      <label>
        {t('ui.stackup_finish')}
        <input
          value={stack.copper_finish ?? ''}
          onChange={(e) => change({ ...stack, copper_finish: e.target.value })}
        />
      </label>
      <label>
        {t('ui.stackup_thickness_mm')}
        <input
          type="number"
          min="0"
          step="any"
          value={stack.board_thickness_mm ?? ''}
          onChange={(e) =>
            change({ ...stack, board_thickness_mm: e.target.value ? Number(e.target.value) : undefined })
          }
        />
      </label>
      <label>
        <input
          type="checkbox"
          checked={!!stack.impedance_controlled}
          onChange={(e) => change({ ...stack, impedance_controlled: e.target.checked })}
        />
        {t('ui.controlled_impedance_requested_requires_r')}
      </label>
      <p>
        {t('ui.use_physical_stack_data_copper_dielectric_total')}{' '}
        {total.toFixed(4)} mm
      </p>
      <table>
        <thead>
          <tr>
            <th>{t('ui.layer')}</th>
            <th>mm</th>
            <th>{t('ui.material')}</th>
            <th>εr</th>
            <th>tan δ</th>
          </tr>
        </thead>
        <tbody>
          {stack.layers.map((l, i) => {
            const dielectric = l.kind === 'prepreg' || l.kind === 'core';
            if (!dielectric && l.kind !== 'copper')
              return (
                <tr key={i}>
                  <td colSpan={5}>{l.name}</td>
                </tr>
              );
            const field = (k: 'thickness_mm' | 'epsilon_r' | 'loss_tangent') => (
              <input
                aria-label={l.name + ' ' + k}
                type="number"
                min="0"
                step="any"
                value={l[k] ?? ''}
                onChange={(e) => patch(i, { [k]: e.target.value ? Number(e.target.value) : undefined })}
              />
            );
            return (
              <tr key={i} data-cu={!dielectric}>
                <td>
                  {dielectric ? (
                    <select
                      aria-label={l.name}
                      value={l.kind}
                      onChange={(e) => patch(i, { kind: e.target.value as Ply['kind'] })}
                    >
                      <option value="prepreg">PP</option>
                      <option value="core">{labelText('core')}</option>
                    </select>
                  ) : (
                    l.name
                  )}
                </td>
                <td>{field('thickness_mm')}</td>
                <td>
                  <input
                    aria-label={l.name + ' material'}
                    value={l.material ?? ''}
                    onChange={(e) => patch(i, { material: e.target.value })}
                  />
                </td>
                <td>{dielectric && field('epsilon_r')}</td>
                <td>{dielectric && field('loss_tangent')}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

export function ProfileEditor({
  rules,
  config,
  count,
}: {
  rules: PcbDesignRules;
  config: DesignRulesConfig;
  count: number;
}) {
  const t = useText();
  const saved = config.fabrication_profile;
  const [p, set] = useState<Profile>(() => ({
    ...initialProfile,
    thickness_mm: config.physical_stackup?.board_thickness_mm,
    ...saved,
    layer_count: count,
    hdi_steps: Math.min(config.hdi_steps ?? 0, orders(count).length - 1),
  }));
  const [stack, edit] = useState<Stackup | undefined>(config.physical_stackup ?? undefined);
  const [keepDimensions, keep] = useState(false);
  const [dirty, mark] = useState(false);
  const [done, success] = useState(false);
  const changed = () => {
    mark(true);
    success(false);
  };
  const same =
    !!saved &&
    saved.layer_count === count &&
    saved.hdi_steps === p.hdi_steps &&
    saved.finish === p.finish &&
    saved.thickness_mm === p.thickness_mm;
  return (
    <details className="fab-editor">
      <summary>
        {t('ui.fabrication_profile')} ·{' '}
        {saved ? buildUp(saved.layer_count, saved.hdi_steps) + ' ' + saved.finish : t('ui.set_up')}
      </summary>
      {saved && saved.layer_count !== count && (
        <p role="alert">
          {t('ui.layer_count_changed_check_the_build_up')}
        </p>
      )}
      <ProfileFields
        value={p}
        fixed
        change={(next) => {
          changed();
          set(next);
        }}
      />
      {stack && stack.layers.filter((l) => l.kind === 'copper').length !== count && (
        <p role="alert">
          {t('ui.physical_stack_does_not_match_the_layer')}
          <button
            type="button"
            onClick={() => {
              changed();
              edit(template(p));
            }}
          >
            {t('ui.enter_replacement_stackup')}
          </button>
        </p>
      )}
      {stack ? (
        <StackTable
          stack={stack}
          change={(s) => {
            changed();
            edit(s);
          }}
        />
      ) : (
        <button
          type="button"
          onClick={() => {
            changed();
            edit(template(p));
          }}
        >
          {t('ui.enter_physical_stackup')}
        </button>
      )}
      {stack && !config.physical_stackup && (
        <button
          type="button"
          onClick={() => {
            changed();
            edit(undefined);
          }}
        >
          {t('ui.discard_stackup_draft')}
        </button>
      )}
      {!same && (
        <label>
          <input
            type="checkbox"
            checked={keepDimensions}
            onChange={(e) => {
              changed();
              keep(e.target.checked);
            }}
          />
          {t('ui.retain_existing_trace_clearance_and_via_dimensions')}
        </label>
      )}
      {!same && !keepDimensions && (
        <p>
          {t('ui.applying_replaces_track_clearance_and_via_defaults')}
        </p>
      )}
      <button
        type="button"
        className="ws-primary"
        disabled={rules.loading || (!dirty && same)}
        onClick={async () => {
          // Preserve only dimensional settings, never the old layer count, process or stack data.
          const dimensions =
            !same && keepDimensions
              ? Object.fromEntries(
                  Object.entries(config).filter(
                    ([k, v]) =>
                      /^(min_|default_)/.test(k) &&
                      typeof v === 'number' &&
                      !['min_hole_clearance', 'min_pth_annular_width'].includes(k),
                  ),
                )
              : {};
          const ok = await rules.saveProfile({
            ...dimensions,
            fabrication_profile: same ? undefined : p,
            physical_stackup: stack,
          });
          if (ok) {
            mark(false);
            success(true);
          }
        }}
      >
        {t('ui.save_manufacturing_settings')}
      </button>
      {done && <p role="status">{t('ui.saved_rerun_drc')}</p>}
    </details>
  );
}
