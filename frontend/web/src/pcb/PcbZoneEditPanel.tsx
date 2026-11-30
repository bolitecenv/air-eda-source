import { useEffect, useState } from 'react';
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
  const [draft, setDraft] = useState<ZoneSettings>(() => settingsOf(zone));
  // Show the zone as saved whenever another zone is picked or the server
  // answers an edit.
  const signature = JSON.stringify(settingsOf(zone));
  useEffect(() => setDraft(settingsOf(zone)), [zone.id, signature]);
  const changed = JSON.stringify(draft) !== signature;
  const set = (patch: Partial<ZoneSettings>) => setDraft((current) => ({ ...current, ...patch }));
  const mm = (value: number) => Math.round(value * 1000) / 10000;

  return (
    <section className="pcb-outline-panel pcb-zone-panel" aria-label="選択したゾーン">
      <h4>ゾーン {zone.netName} · {layerLabel(zone.layer)}{zone.unfilled ? '（ベタ未適用）' : ''}</h4>
      <p className="pcb-layer-help">
        {imported
          ? 'KiCad で保存されたゾーンです。編集は KiCad で行ってください。'
          : zone.unfilled
            ? '外形だけのゾーンです（銅箔なし・DRC/Gerber にも入りません）。角をドラッグして外形を編集。'
            : '角をドラッグして外形を編集。Delete で削除、Esc で選択解除。'}
        {stale && !imported && !zone.unfilled ? ' 充填が未更新です。' : ''}
      </p>
      {imported ? null : (
        <>
          <div className="pcb-setting-stack">
            <label className="pcb-setting-row">
              ネット
              <select aria-label="選択ゾーンのネット" className="pcb-setting-input" value={draft.net} disabled={tool.busy} onChange={(event) => set({ net: event.target.value })}>
                {(netNames.includes(draft.net) ? netNames : [draft.net, ...netNames]).map((name) => <option key={name} value={name}>{name}</option>)}
              </select>
            </label>
            <label className="pcb-setting-row">
              層
              <select aria-label="選択ゾーンの層" className="pcb-setting-input" value={draft.layer} disabled={tool.busy} onChange={(event) => set({ layer: event.target.value as PcbLayerId })}>
                {copperStackup(layerCount).map((id) => <option key={id} value={id}>{layerLabel(id)} · {layerLongLabel(id)}</option>)}
              </select>
            </label>
            <label className="pcb-setting-row">
              クリアランス (mm)
              <input
                aria-label="選択ゾーンのクリアランス"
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
              基板端 (mm)
              <input
                aria-label="選択ゾーンの基板端クリアランス"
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
              サーマルリリーフ
              <input
                aria-label="選択ゾーンのサーマルリリーフ"
                type="checkbox"
                checked={draft.thermalRelief}
                disabled={tool.busy}
                onChange={(event) => set({ thermalRelief: event.target.checked })}
              />
            </label>
          </div>
          <div className="pcb-outline-shapes" role="group" aria-label="ゾーンの操作">
            <button type="button" className="pcb-mode-button pcb-mode-button-active" disabled={tool.busy || !changed} onClick={() => { void tool.update(zone.id, draft); }}>
              {zone.unfilled ? '適用' : '適用して再充填'}
            </button>
            {zone.unfilled ? (
              <button type="button" className="pcb-mode-button" disabled={tool.busy} onClick={() => { void tool.refill([zone.id]); }}>
                ベタを入れる
              </button>
            ) : (
              <>
                <button type="button" className="pcb-mode-button" disabled={tool.busy} onClick={() => { void tool.refill([zone.id]); }}>
                  再充填
                </button>
                <button type="button" className="pcb-mode-button" disabled={tool.busy} title="外形は残して銅箔だけ外す" onClick={() => { void tool.unfill([zone.id]); }}>
                  ベタを外す
                </button>
              </>
            )}
          </div>
        </>
      )}
      <div className="pcb-outline-shapes" role="group" aria-label="ゾーンの削除">
        <button type="button" className="pcb-mode-button" disabled={tool.busy} onClick={() => { void tool.remove(zone.id); }}>
          削除
        </button>
        <button type="button" className="pcb-mode-button" onClick={() => tool.setEditingZoneId(null)}>
          閉じる
        </button>
      </div>
    </section>
  );
}
