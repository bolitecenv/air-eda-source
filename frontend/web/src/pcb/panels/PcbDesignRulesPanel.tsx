import { ProfileEditor, ViaPlanField } from './Fabrication';
import { useText } from '../../common/language';
import type { DesignRulesConfig, PcbDesignRules } from '../usePcbDesignRules';
import { PcbMmInput } from './PcbMmInput';

export function PcbDesignRulesPanel({
  rules, layerCount,
  soldermaskExpansion,
  onSoldermaskExpansionChange,
}: {
  rules: PcbDesignRules; layerCount: number;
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
      {config.layer_count && <ProfileEditor key={layerCount+'-'+config.preset+'-'+config.hdi_steps} count={layerCount} config={config} rules={rules}/>}
      <div className="pcb-dr-preset-row">
        <select
          aria-label="Design rule preset" disabled={!!config.fabrication_profile||loading}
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
      {config.hdi_steps && <>
        <label className="pcb-dr-toggle">
          <input type="checkbox" checked={!!config.hdi_enig_requirements}
            disabled={loading || !!config.fabrication_profile || config.hdi_enig_requirements === undefined}
            onChange={e => updateField('hdi_enig_requirements', e.target.checked)} />
          HDI {config.hdi_steps}+N+{config.hdi_steps} · {uiText('ENIGと積層条件を製造要求に指定', 'Specify ENIG and HDI build-up requirements')}
        </label>
        <p className="pcb-drc-clean">{uiText(
          'レーザー層の絶縁厚は0.05〜0.125 mmかつ穴径以下、コアは0.30 mm以上。登録済みの積層表は実際の値で検査します。',
          'Laser dielectric 0.05–0.125 mm up to drill diameter, core at least 0.30 mm. Physical stackups are checked as supplied.'
        )}</p>
      </>}
      <ViaPlanField value={config.via_in_pad_plan??'unspecified'} laser={!config.fabrication_profile || !!config.hdi_steps}
        disabled={loading || config.via_in_pad_plan===undefined} change={v=>updateField('via_in_pad_plan',v)}/>
      {config.via_in_pad_plan && config.via_in_pad_plan !== 'unspecified' && config.hdi_enig_requirements !== undefined &&
        <label className="pcb-dr-field">
          <span className="pcb-dr-field-label">{uiText('穴位置と半径の合計公差 (mm)', 'Radial drill budget (mm)')}</span>
          <PcbMmInput value={(config.via_in_pad_tolerance_mm ?? 0) * 10}
            onCommit={units => updateField('via_in_pad_tolerance_mm', units / 10)} />
        </label>}
      <p className="pcb-drc-clean">{config.via_in_pad_plan === undefined
        ? uiText('工程設定にはAPIの更新が必要です。', 'Update the API to configure via processes.')
        : uiText('工程指定と各ビアの形状・接続・充填条件を照合します。変更後はDRCを再実行してください。', 'Each via is checked against its specified process, geometry, net and filling. Rerun DRC after editing.')}</p>
      <label className="pcb-dr-toggle" title="Uses saved manufacturing clearances, including same-net slits. Assembly recommendations appear as information. Actual clearance violations and unspecified via-in-pad processes block fabrication; preview export remains available.">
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
