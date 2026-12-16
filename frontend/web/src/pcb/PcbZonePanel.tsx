import { useText } from '../common/language';
import { copperStackup, layerLabel, layerLongLabel, type PcbLayerId } from './types';
import type { usePcbZoneTool } from './usePcbZoneTool';

type Tool = ReturnType<typeof usePcbZoneTool>;

/// Options for the zone being drawn, shown while the pour tool is active:
/// KiCad's "Add Filled Zone" with its properties beside the canvas.
export function PcbZonePanel({
  tool,
  netNames,
  layerCount,
  onSettingsChange,
}: {
  tool: Tool;
  netNames: string[];
  layerCount: number;
  /** Remember the operator's choices for the next zone. */
  onSettingsChange: (patch: Partial<NonNullable<Tool['settings']>>) => void;
}) {
  const uiText = useText();
  const { draft } = tool;
  const settings = tool.settings;
  const set = (patch: Partial<NonNullable<Tool['settings']>>) => {
    tool.configure({ settings: patch });
    onSettingsChange(patch);
  };
  if (!draft || !settings) return null;
  const clicked = draft.points.length;
  const help = draft.shape === 'rectangle'
    ? clicked === 0
      ? uiText('ui.click_the_first_corner_may_start_outside')
      : uiText('ui.click_the_opposite_corner_to_finish')
    : clicked < 3
      ? uiText('ui.click_corners_in_order')
      : uiText('ui.click_the_first_corner_or_double_click');
  return (
    <section className="pcb-outline-panel pcb-zone-panel" aria-label={uiText('ui.zone_settings')}>
      <h4>{uiText('ui.copper_pour_zone')}</h4>
      <div className="pcb-outline-shapes" role="group" aria-label={uiText('ui.zone_shape')}>
        {([['rectangle', uiText('ui.rectangle')], ['polygon', uiText('ui.polygon')]] as const).map(([key, label]) => (
          <button
            key={key}
            type="button"
            className={`pcb-mode-button ${draft.shape === key ? 'pcb-mode-button-active' : ''}`}
            aria-pressed={draft.shape === key}
            disabled={tool.busy}
            onClick={() => tool.configure({ shape: key })}
          >
            {label}
          </button>
        ))}
      </div>
      <p className="pcb-layer-help">{tool.busy ? uiText('ui.filling') : uiText('ui.0_esc_to_cancel', help)}</p>
      <div className="pcb-setting-stack">
        <label className="pcb-setting-row">
          {uiText('ui.net')}
          <select
            aria-label={uiText('ui.zone_net')}
            className="pcb-setting-input"
            value={settings.net}
            disabled={tool.busy}
            onChange={(event) => set({ net: event.target.value })}
          >
            {netNames.map((name) => <option key={name} value={name}>{name}</option>)}
          </select>
        </label>
        <label className="pcb-setting-row">
          {uiText('ui.layer')}
          <select
            aria-label={uiText('ui.zone_layer')}
            className="pcb-setting-input"
            value={settings.layer}
            disabled={tool.busy}
            onChange={(event) => set({ layer: event.target.value as PcbLayerId })}
          >
            {copperStackup(layerCount).map((id) => (
              <option key={id} value={id}>{layerLabel(id)} · {layerLongLabel(id)}</option>
            ))}
          </select>
        </label>
        <label className="pcb-setting-row">
          {uiText('ui.clearance_mm')}
          <input
            aria-label={uiText('ui.zone_clearance')}
            className="pcb-setting-input"
            type="number"
            step="0.05"
            min="0.05"
            value={settings.clearance / 10}
            disabled={tool.busy}
            onChange={(event) => {
              const value = Number(event.target.value);
              if (Number.isFinite(value) && value > 0) set({ clearance: value * 10 });
            }}
          />
        </label>
        <label className="pcb-setting-row" title={uiText('ui.place_outline_only_and_fill_after_routing')}>
          {uiText('ui.outline_only')}
          <input
            aria-label={uiText('ui.outline_only')}
            type="checkbox"
            checked={settings.outlineOnly ?? false}
            disabled={tool.busy}
            onChange={(event) => set({ outlineOnly: event.target.checked })}
          />
        </label>
      </div>
    </section>
  );
}
