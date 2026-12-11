import { useEffect, useState } from 'react';
import { useText } from '../common/language';
import { copperStackup, layerLabel, layerLongLabel, type PcbLayerId, type PcbZone } from './types';
import type { usePcbZoneTool, ZoneSettings } from './usePcbZoneTool';

type Tool = ReturnType<typeof usePcbZoneTool>;

const settingsOf = (zone: PcbZone): ZoneSettings => ({
  net: zone.netName,
  layer: zone.layer,
  clearance: zone.clearance,
  edgeClearance: zone.edgeClearance ?? zone.clearance,
  thermalRelief: zone.thermalRelief ?? true,
});

/// Properties of the zone picked on the canvas, KiCad-style: change its net,
/// layer and clearances (applied with a refill), refill it, or delete it.
/// Its corners are dragged on the canvas meanwhile.
export function PcbZoneEditPanel({
  tool,
  zone,
  netNames,
  layerCount,
  stale,
  imported,
}: {
  tool: Tool;
  zone: PcbZone;
  netNames: string[];
  layerCount: number;
  stale: boolean;
  imported: boolean;
}) {
  const uiText = useText();
  const [draft, setDraft] = useState<ZoneSettings>(() => settingsOf(zone));
  // Show the zone as saved whenever another zone is picked or the server
  // answers an edit.
  const signature = JSON.stringify(settingsOf(zone));
  useEffect(() => setDraft(settingsOf(zone)), [zone.id, signature]);
  const changed = JSON.stringify(draft) !== signature;
  const set = (patch: Partial<ZoneSettings>) => setDraft((current) => ({ ...current, ...patch }));
  const mm = (value: number) => Math.round(value * 1000) / 10000;

  return (
    <section className="pcb-outline-panel pcb-zone-panel" aria-label={uiText('選択したゾーン', 'Selected zone')}>
      <h4>{uiText('ゾーン', 'Zone')} {zone.netName} · {layerLabel(zone.layer)}{zone.unfilled ? uiText('（ベタ未適用）', ' (unfilled)') : ''}</h4>
      <p className="pcb-layer-help">
        {imported
          ? uiText('KiCad で保存されたゾーンです。編集は KiCad で行ってください。', 'Imported KiCad zone. Edit it in KiCad.')
          : zone.unfilled
            ? uiText('外形だけのゾーンです（銅箔なし・DRC/Gerber にも入りません）。角をドラッグして外形を編集。', 'Outline-only zone (no copper, excluded from DRC/Gerber). Drag corners to edit outline.')
            : uiText('角をドラッグして外形を編集。Delete で削除、Esc で選択解除。', 'Drag corners to edit outline. Press Delete to remove, Esc to deselect.')}
        {stale && !imported && !zone.unfilled ? uiText(' 充填が未更新です。', ' Fill is out of date.') : ''}
      </p>
      {imported ? null : (
        <>
          <div className="pcb-setting-stack">
            <label className="pcb-setting-row">
              {uiText('ネット', 'Net')}
              <select aria-label={uiText('選択ゾーンのネット', 'Selected zone net')} className="pcb-setting-input" value={draft.net} disabled={tool.busy} onChange={(event) => set({ net: event.target.value })}>
                {(netNames.includes(draft.net) ? netNames : [draft.net, ...netNames]).map((name) => <option key={name} value={name}>{name}</option>)}
              </select>
            </label>
            <label className="pcb-setting-row">
              {uiText('層', 'Layer')}
              <select aria-label={uiText('選択ゾーンの層', 'Selected zone layer')} className="pcb-setting-input" value={draft.layer} disabled={tool.busy} onChange={(event) => set({ layer: event.target.value as PcbLayerId })}>
                {copperStackup(layerCount).map((id) => <option key={id} value={id}>{layerLabel(id)} · {layerLongLabel(id)}</option>)}
              </select>
            </label>
            <label className="pcb-setting-row">
              {uiText('クリアランス (mm)', 'Clearance (mm)')}
              <input
                aria-label={uiText('選択ゾーンのクリアランス', 'Selected zone clearance')}
                className="pcb-setting-input"
                type="number"
                step="0.05"
                min="0.05"
                value={mm(draft.clearance)}
                disabled={tool.busy}
                onChange={(event) => {
                  const value = Number(event.target.value);
                  if (Number.isFinite(value) && value > 0) set({ clearance: value * 10 });
                }}
              />
            </label>
            <label className="pcb-setting-row">
              {uiText('基板端 (mm)', 'Board edge (mm)')}
              <input
                aria-label={uiText('選択ゾーンの基板端クリアランス', 'Selected zone edge clearance')}
                className="pcb-setting-input"
                type="number"
                step="0.05"
                min="0"
                value={mm(draft.edgeClearance)}
                disabled={tool.busy}
                onChange={(event) => {
                  const value = Number(event.target.value);
                  if (Number.isFinite(value) && value >= 0) set({ edgeClearance: value * 10 });
                }}
              />
            </label>
            <label className="pcb-setting-row">
              {uiText('サーマルリリーフ', 'Thermal relief')}
              <input
                aria-label={uiText('選択ゾーンのサーマルリリーフ', 'Selected zone thermal relief')}
                type="checkbox"
                checked={draft.thermalRelief}
                disabled={tool.busy}
                onChange={(event) => set({ thermalRelief: event.target.checked })}
              />
            </label>
          </div>
          <div className="pcb-outline-shapes" role="group" aria-label={uiText('ゾーンの操作', 'Zone actions')}>
            <button type="button" className="pcb-mode-button pcb-mode-button-active" disabled={tool.busy || !changed} onClick={() => { void tool.update(zone.id, draft); }}>
              {zone.unfilled ? uiText('適用', 'Apply') : uiText('適用して再充填', 'Apply & refill')}
            </button>
            {zone.unfilled ? (
              <button type="button" className="pcb-mode-button" disabled={tool.busy} onClick={() => { void tool.refill([zone.id]); }}>
                {uiText('ベタを入れる', 'Fill')}
              </button>
            ) : (
              <>
                <button type="button" className="pcb-mode-button" disabled={tool.busy} onClick={() => { void tool.refill([zone.id]); }}>
                  {uiText('再充填', 'Refill')}
                </button>
                <button type="button" className="pcb-mode-button" disabled={tool.busy} title={uiText('外形は残して銅箔だけ外す', 'Keep outline and remove copper fill')} onClick={() => { void tool.unfill([zone.id]); }}>
                  {uiText('ベタを外す', 'Unfill')}
                </button>
              </>
            )}
          </div>
        </>
      )}
      <div className="pcb-outline-shapes" role="group" aria-label={uiText('ゾーンの削除', 'Delete zone')}>
        <button type="button" className="pcb-mode-button" disabled={tool.busy} onClick={() => { void tool.remove(zone.id); }}>
          {uiText('削除', 'Delete')}
        </button>
        <button type="button" className="pcb-mode-button" onClick={() => tool.setEditingZoneId(null)}>
          {uiText('閉じる', 'Close')}
        </button>
      </div>
    </section>
  );
}
