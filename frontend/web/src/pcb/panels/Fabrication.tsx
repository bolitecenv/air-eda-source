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
      <span className="pcb-dr-field-label">{uiText('パッド内ビア工程', 'Via-in-pad plan')}</span>
      <select
        className="pcb-dr-preset-select"
        value={value}
        disabled={disabled}
        onChange={(e) => change(e.target.value as ViaInPadPlan)}
      >
        <option value="unspecified">{uiText('未指定', 'Unspecified')}</option>
        <option disabled={!laser} value="copper_filled_planarized">
          {uiText('銅充填・平坦化（レーザー）', 'Copper fill and planarization (laser)')}
        </option>
        <option value="epoxy_filled_capped">{uiText('樹脂充填・銅キャップ', 'Epoxy fill and copper cap')}</option>
        <option disabled={!laser} value="both">
          {uiText('両工程', 'Both processes')}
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
        {t('銅層数', 'Copper layers')}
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
        {t('積層構成', 'Build-up')}
        <select
          value={p.hdi_steps}
          onChange={(e) => {
            const hdi_steps = Number(e.target.value);
            change({ ...p, hdi_steps, finish: hdi_steps ? 'ENIG' : p.finish });
          }}
        >
          {orders(p.layer_count).map((n) => (
            <option key={n} value={n}>
              {n ? 'HDI ' + buildUp(p.layer_count, n) : t('標準', 'Standard')}
            </option>
          ))}
        </select>
      </label>
      <label>
        {t('表面処理', 'Finish')}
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
        {t('板厚 (mm)', 'Thickness (mm)')}
        <input
          type="number"
          min={0.4}
          max={4.5}
          step="any"
          placeholder={t('任意', 'Optional')}
          value={p.thickness_mm ?? ''}
          onChange={(e) => change({ ...p, thickness_mm: e.target.value ? Number(e.target.value) : undefined })}
        />
      </label>
      <div className="fab-strata" aria-label={t('積層断面', 'Layer cross-section')}>
        {Array.from({ length: p.layer_count }, (_, i) => (
          <span key={i} data-build={i < p.hdi_steps || i >= p.layer_count - p.hdi_steps} title={'L' + (i + 1)} />
        ))}
      </div>
      <small>
        {p.hdi_steps
          ? t(
              'レーザー穴・銅充填 ／ コアは樹脂充填・銅キャップ',
              'Copper-filled laser vias and epoxy-filled, capped core vias',
            )
          : t('貫通ビア', 'Through vias')}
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
        {t('積層表の仕上げ', 'Stackup finish')}
        <input
          value={stack.copper_finish ?? ''}
          onChange={(e) => change({ ...stack, copper_finish: e.target.value })}
        />
      </label>
      <label>
        {t('積層表の板厚 (mm)', 'Stackup thickness (mm)')}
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
        {t('インピーダンス管理指定（εr 必須）', 'Controlled impedance requested (requires εr)')}
      </label>
      <p>
        {t(
          '実積層表の数値を入力してください。銅・絶縁層の合計',
          'Use physical stack data. Copper + dielectric total',
        )}{' '}
        {total.toFixed(4)} mm
      </p>
      <table>
        <thead>
          <tr>
            <th>{t('層', 'Layer')}</th>
            <th>mm</th>
            <th>{t('材質', 'Material')}</th>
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
        {t('製造プロファイル', 'Fabrication profile')} ·{' '}
        {saved ? buildUp(saved.layer_count, saved.hdi_steps) + ' ' + saved.finish : t('設定', 'Set up')}
      </summary>
      {saved && saved.layer_count !== count && (
        <p role="alert">
          {t(
            '層数が変更されました。積層構成を確認して再適用してください。',
            'Layer count changed. Check the build-up and reapply the profile.',
          )}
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
          {t('積層表が基板の層数と異なります。', 'Physical stack does not match the layer count.')}
          <button
            type="button"
            onClick={() => {
              changed();
              edit(template(p));
            }}
          >
            {t('新しい積層表を入力', 'Enter replacement stackup')}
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
          {t('実積層表を入力', 'Enter physical stackup')}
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
          {t('積層表の入力を取り消す', 'Discard stackup draft')}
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
          {t('既存の線幅・間隔・ビア寸法を引き継ぐ', 'Retain existing trace, clearance and via dimensions')}
        </label>
      )}
      {!same && !keepDimensions && (
        <p>
          {t(
            '適用すると線幅・間隔・ビアの設定を推奨値に置き換えます。既存の配線は移動しません。',
            'Applying replaces track, clearance and via defaults. Existing copper stays in place.',
          )}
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
        {t('製造条件を保存', 'Save manufacturing settings')}
      </button>
      {done && <p role="status">{t('保存しました。DRCを再実行してください。', 'Saved. Rerun DRC.')}</p>}
    </details>
  );
}
