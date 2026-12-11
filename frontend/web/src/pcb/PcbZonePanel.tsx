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
      ? uiText('対角の 1 点目をクリック（基板の外から囲ってもOK）', 'Click the first corner (may start outside the board)')
      : uiText('対角の 2 点目をクリックで確定', 'Click the opposite corner to finish')
    : clicked < 3
      ? uiText('角を順にクリック', 'Click corners in order')
      : uiText('最初の角をクリック、またはダブルクリックで閉じる', 'Click the first corner or double-click to close');
  return (
    <section className="pcb-outline-panel pcb-zone-panel" aria-label={uiText('ゾーン設定', 'Zone settings')}>
      <h4>{uiText('ベタ（ゾーン）', 'Copper Pour (Zone)')}</h4>
      <div className="pcb-outline-shapes" role="group" aria-label={uiText('ゾーンの外形', 'Zone shape')}>
        {([['rectangle', uiText('矩形', 'Rectangle')], ['polygon', uiText('多角形', 'Polygon')]] as const).map(([key, label]) => (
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
      <p className="pcb-layer-help">{tool.busy ? uiText('充填中…', 'Filling…') : uiText(`${help}。Esc で中止。`, `${help}. Esc to cancel.`)}</p>
      <div className="pcb-setting-stack">
        <label className="pcb-setting-row">
          {uiText('ネット', 'Net')}
          <select
            aria-label={uiText('ゾーンのネット', 'Zone net')}
            className="pcb-setting-input"
            value={settings.net}
            disabled={tool.busy}
            onChange={(event) => set({ net: event.target.value })}
          >
            {netNames.map((name) => <option key={name} value={name}>{name}</option>)}
          </select>
        </label>
        <label className="pcb-setting-row">
          {uiText('層', 'Layer')}
          <select
            aria-label={uiText('ゾーンの層', 'Zone layer')}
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
          {uiText('クリアランス (mm)', 'Clearance (mm)')}
          <input
            aria-label={uiText('ゾーンのクリアランス', 'Zone clearance')}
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
        <label className="pcb-setting-row" title={uiText('外形だけ置いて、配線が終わってからベタを入れる', 'Place outline only and fill after routing')}>
          {uiText('外形だけ置く', 'Outline only')}
          <input
            aria-label={uiText('外形だけ置く', 'Outline only')}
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
