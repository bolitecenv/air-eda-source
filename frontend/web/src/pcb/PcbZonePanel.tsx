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
      ? '対角の 1 点目をクリック（基板の外から囲ってもOK）'
      : '対角の 2 点目をクリックで確定'
    : clicked < 3
      ? '角を順にクリック'
      : '最初の角をクリック、またはダブルクリックで閉じる';
  return (
    <section className="pcb-outline-panel pcb-zone-panel" aria-label="ゾーン設定">
      <h4>ベタ（ゾーン）</h4>
      <div className="pcb-outline-shapes" role="group" aria-label="ゾーンの外形">
        {([['rectangle', '矩形'], ['polygon', '多角形']] as const).map(([key, label]) => (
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
      <p className="pcb-layer-help">{tool.busy ? '充填中…' : `${help}。Esc で中止。`}</p>
      <div className="pcb-setting-stack">
        <label className="pcb-setting-row">
          ネット
          <select
            aria-label="ゾーンのネット"
            className="pcb-setting-input"
            value={settings.net}
            disabled={tool.busy}
            onChange={(event) => set({ net: event.target.value })}
          >
            {netNames.map((name) => <option key={name} value={name}>{name}</option>)}
          </select>
        </label>
        <label className="pcb-setting-row">
          層
          <select
            aria-label="ゾーンの層"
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
          クリアランス (mm)
          <input
            aria-label="ゾーンのクリアランス"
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
        <label className="pcb-setting-row" title="外形だけ置いて、配線が終わってからベタを入れる">
          外形だけ置く
          <input
            aria-label="外形だけ置く"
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
