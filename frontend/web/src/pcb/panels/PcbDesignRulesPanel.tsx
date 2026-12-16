import { useLabel } from '../../common/labels';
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
  const labelText = useLabel();
  const uiText = useText();
  const { config, loading, error, applyPreset, updateField } = rules;

  if (loading && !config) return <p className="pcb-drc-clean">{labelText('loadingDesignRules')}</p>;
  if (error && !config) return <p className="pcb-drc-clean" style={{ color: 'var(--color-destructive)' }}>{error}</p>;
  if (!config) return null;

  return (
    <div className="pcb-dr-panel">
      {error ? <p className="pcb-drc-clean" style={{ color: 'var(--color-destructive)' }}>{error}</p> : null}
      {config.layer_count && <ProfileEditor key={layerCount+'-'+config.preset+'-'+config.hdi_steps} count={layerCount} config={config} rules={rules}/>}
      <div className="pcb-dr-preset-row">
        <select
          aria-label={labelText('rulePreset')} disabled={!!config.fabrication_profile||loading}
          value={config.preset}
          onChange={(e) => { if (e.target.value !== config.preset) applyPreset(e.target.value); }}
          className="pcb-dr-preset-select"
        >
          <option value="JLCPCB 2-layer">{labelText('jLCPCB2Layer')}</option>
          <option value="JLCPCB 4-layer">{labelText('jLCPCB4Layer')}</option>
          <option value="JLCPCB Standard Multilayer">{labelText('jLCPCBStandardMultilayer')}</option>
          <option value="JLCPCB HDI 1-step">{labelText('jLCPCBHDI1Step')}</option>
          <option value="JLCPCB HDI 2-step">{labelText('jLCPCBHDI2Step')}</option>
          <option value="JLCPCB HDI 3-step">{labelText('jLCPCBHDI3Step')}</option>
          <option value="Custom">{labelText('custom')}</option>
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
      <label className="pcb-dr-toggle" title={labelText('usesSavedManufacturingClearancesIncluding')}>
        <input type="checkbox" checked={config.jlcdfm_assembly_checks ?? false}
          onChange={(e) => updateField('jlcdfm_assembly_checks', e.target.checked)} />
        <span>{labelText('manufacturingDFMRequiredForFabrication')}</span>
      </label>
      <div className="pcb-dr-fields">
        <div className="pcb-dr-section-title">{labelText('clearances')}</div>
        <DesignRuleField label={labelText('trackTrack')} value={config.min_clearance} field="min_clearance" onChange={updateField} />
        <DesignRuleField
          label={labelText('trackPad')}
          value={config.min_pad_track_clearance ?? config.min_clearance}
          field="min_pad_track_clearance"
          onChange={updateField}
        />
        <DesignRuleField
          label={labelText('trackPTH')}
          value={config.min_pth_track_clearance ?? config.min_pad_track_clearance ?? config.min_clearance}
          field="min_pth_track_clearance"
          onChange={updateField}
        />
        <DesignRuleField label={labelText('copperEdge')} value={config.min_edge_clearance} field="min_edge_clearance" onChange={updateField} />
        <DesignRuleField label={labelText('viaVia')} value={config.min_via_clearance} field="min_via_clearance" onChange={updateField} />
        <DesignRuleField label={labelText('viaHoleHole')} value={config.min_via_hole_clearance} field="min_via_hole_clearance" onChange={updateField} />
        <DesignRuleField label={labelText('viaTrack')} value={config.min_via_track_clearance} field="min_via_track_clearance" onChange={updateField} />
        <DesignRuleField label={labelText('viaPad')} value={config.min_via_pad_clearance} field="min_via_pad_clearance" onChange={updateField} />

        <div className="pcb-dr-section-title">{labelText('vias')}</div>
        <DesignRuleField label={labelText('default')} value={config.default_via_diameter} field="default_via_diameter" onChange={updateField} />
        <DesignRuleField label={labelText('defaultDrill')} value={config.default_via_drill} field="default_via_drill" onChange={updateField} />
        <DesignRuleField label={labelText('min')} value={config.min_via_diameter} field="min_via_diameter" onChange={updateField} />
        <DesignRuleField label={labelText('minDrill')} value={config.min_via_drill} field="min_via_drill" onChange={updateField} />

        <div className="pcb-dr-section-title">{labelText('tracks')}</div>
        <DesignRuleField label={labelText('defaultWidth')} value={config.default_track_width} field="default_track_width" onChange={updateField} />
        <DesignRuleField label={labelText('minWidth')} value={config.min_track_width} field="min_track_width" onChange={updateField} />
        <DesignRuleField label={labelText('pourClearance')} value={config.default_pour_clearance} field="default_pour_clearance" onChange={updateField} />
        {onSoldermaskExpansionChange ? (
          <>
            <div className="pcb-dr-section-title">{labelText('solderMask')}</div>
            <label className="pcb-dr-field">
              <span className="pcb-dr-field-label">{labelText('expansion')}</span>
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
