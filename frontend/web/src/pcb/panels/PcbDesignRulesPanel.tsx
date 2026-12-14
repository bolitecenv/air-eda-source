import { useText } from '../../common/language';
import type { DesignRulesConfig, PcbDesignRules, ViaInPadPlan } from '../usePcbDesignRules';
import { PcbMmInput } from './PcbMmInput';

export function PcbDesignRulesPanel({
  rules,
  soldermaskExpansion,
  onSoldermaskExpansionChange,
}: {
  rules: PcbDesignRules;
  soldermaskExpansion?: number;
  onSoldermaskExpansionChange?: (units: number) => void;
}) {
  const uiText = useText();
  const { config, loading, error, applyPreset, updateField } = rules;

  if (loading && !config) return <p className="pcb-drc-clean">Loading design rules…</p>;
  if (error && !config) return <p className="pcb-drc-clean" style={{ color: 'var(--color-destructive)' }}>{error}</p>;
  if (!config) return null;

  return (
    <div className="pcb-dr-panel">
      {error ? <p className="pcb-drc-clean" style={{ color: 'var(--color-destructive)' }}>{error}</p> : null}
      <div className="pcb-dr-preset-row">
        <select
          aria-label="Design rule preset"
          value={config.preset}
          onChange={(e) => { if (e.target.value !== config.preset) applyPreset(e.target.value); }}
          className="pcb-dr-preset-select"
        >
          <option value="JLCPCB 2-layer">JLCPCB 2-layer</option>
          <option value="JLCPCB 4-layer">JLCPCB 4-layer</option>
          <option value="JLCPCB Standard Multilayer">JLCPCB Standard Multilayer</option>
          <option value="JLCPCB HDI 1-step">JLCPCB HDI 1-step</option>
          <option value="JLCPCB HDI 2-step">JLCPCB HDI 2-step</option>
          <option value="JLCPCB HDI 3-step">JLCPCB HDI 3-step</option>
          <option value="Custom">Custom</option>
        </select>
        <span className="pcb-dr-preset-badge">{config.preset}</span>
      </div>
      {config.hdi_steps && <p className="pcb-drc-clean">
        HDI {config.hdi_steps}+N+{config.hdi_steps} · {uiText('製造先の積層表で絶縁層厚とENIG仕上げを確認してください。', 'Verify dielectric depths and ENIG against the supplier stackup.')}
      </p>}
      <label className="pcb-dr-field">
        <span className="pcb-dr-field-label">{uiText('パッド内ビア工程', 'Via-in-pad plan')}</span>
        <select className="pcb-dr-preset-select" value={config.via_in_pad_plan ?? 'unspecified'}
          disabled={loading || config.via_in_pad_plan === undefined}
          onChange={e => updateField('via_in_pad_plan', e.target.value as ViaInPadPlan)}>
          <option value="unspecified">{uiText('未指定', 'Unspecified')}</option>
          <option value="copper_filled_planarized">{uiText('銅充填・平坦化（レーザー）', 'Copper fill and planarization (laser)')}</option>
          <option value="epoxy_filled_capped">{uiText('樹脂充填・銅キャップ', 'Epoxy fill and copper cap')}</option>
          <option value="both">{uiText('両工程', 'Both processes')}</option>
        </select>
      </label>
      <p className="pcb-drc-clean">{config.via_in_pad_plan === undefined
        ? uiText('工程設定にはAPIの更新が必要です。', 'Update the API to configure via processes.')
        : uiText('設計時の工程指定です。製造確認と設計者承認は別途記録してください。変更後はDRCを再実行してください。', 'This records intent only. Record supplier evidence or owner acceptance separately and rerun DRC.')}</p>
      <label className="pcb-dr-toggle" title="Uses saved manufacturing clearances, including same-net slits. Assembly recommendations appear as information. Actual clearance violations and unconfirmed via-in-pad processes block fabrication; preview export remains available.">
        <input type="checkbox" checked={config.jlcdfm_assembly_checks ?? false}
          onChange={(e) => updateField('jlcdfm_assembly_checks', e.target.checked)} />
        <span>Manufacturing DFM (required for fabrication)</span>
      </label>
      <div className="pcb-dr-fields">
        <div className="pcb-dr-section-title">Clearances</div>
        <DesignRuleField label="Track/Track" value={config.min_clearance} field="min_clearance" onChange={updateField} />
        <DesignRuleField
          label="Track/Pad"
          value={config.min_pad_track_clearance ?? config.min_clearance}
          field="min_pad_track_clearance"
          onChange={updateField}
        />
        <DesignRuleField
          label="Track/PTH"
          value={config.min_pth_track_clearance ?? config.min_pad_track_clearance ?? config.min_clearance}
          field="min_pth_track_clearance"
          onChange={updateField}
        />
        <DesignRuleField label="Copper/Edge" value={config.min_edge_clearance} field="min_edge_clearance" onChange={updateField} />
        <DesignRuleField label="Via/Via" value={config.min_via_clearance} field="min_via_clearance" onChange={updateField} />
        <DesignRuleField label="Via hole/hole" value={config.min_via_hole_clearance} field="min_via_hole_clearance" onChange={updateField} />
        <DesignRuleField label="Via/Track" value={config.min_via_track_clearance} field="min_via_track_clearance" onChange={updateField} />
        <DesignRuleField label="Via/Pad" value={config.min_via_pad_clearance} field="min_via_pad_clearance" onChange={updateField} />

        <div className="pcb-dr-section-title">Vias</div>
        <DesignRuleField label="Default Ø" value={config.default_via_diameter} field="default_via_diameter" onChange={updateField} />
        <DesignRuleField label="Default Drill" value={config.default_via_drill} field="default_via_drill" onChange={updateField} />
        <DesignRuleField label="Min Ø" value={config.min_via_diameter} field="min_via_diameter" onChange={updateField} />
        <DesignRuleField label="Min Drill" value={config.min_via_drill} field="min_via_drill" onChange={updateField} />

        <div className="pcb-dr-section-title">Tracks</div>
        <DesignRuleField label="Default Width" value={config.default_track_width} field="default_track_width" onChange={updateField} />
        <DesignRuleField label="Min Width" value={config.min_track_width} field="min_track_width" onChange={updateField} />
        <DesignRuleField label="Pour Clearance" value={config.default_pour_clearance} field="default_pour_clearance" onChange={updateField} />
        {onSoldermaskExpansionChange ? (
          <>
            <div className="pcb-dr-section-title">Solder Mask</div>
            <label className="pcb-dr-field">
              <span className="pcb-dr-field-label">Expansion</span>
              <PcbMmInput
                className="pcb-dr-field-input"
                value={soldermaskExpansion ?? 0.5}
                min={0}
                onCommit={onSoldermaskExpansionChange}
              />
              <span className="pcb-dr-field-unit">mm</span>
            </label>
          </>
        ) : null}
      </div>
    </div>
  );
}

function DesignRuleField({
  label, value, field, onChange,
}: {
  label: string;
  value: number;
  field: keyof DesignRulesConfig;
  onChange: (field: keyof DesignRulesConfig, value: number) => void;
}) {
  return (
    <label className="pcb-dr-field">
      <span className="pcb-dr-field-label">{label}</span>
      <PcbMmInput
        className="pcb-dr-field-input"
        value={value}
        min={0.1}
        onCommit={(next) => onChange(field, next)}
      />
      <span className="pcb-dr-field-unit">mm</span>
    </label>
  );
}
