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
    <section className="pcb-outline-panel pcb-zone-panel" aria-label={uiText('ui.selected_zone')}>
      <h4>{uiText('ui.zone_2')} {zone.netName} · {layerLabel(zone.layer)}{zone.unfilled ? uiText('ui.unfilled') : ''}</h4>
      <p className="pcb-layer-help">
        {imported
          ? uiText('ui.imported_kicad_zone_edit_it_in_kicad')
          : zone.unfilled
            ? uiText('ui.outline_only_zone_no_copper_excluded_from')
            : uiText('ui.drag_corners_to_edit_outline_press_delete')}
        {stale && !imported && !zone.unfilled ? uiText('ui.fill_is_out_of_date') : ''}
      </p>
      {imported ? null : (
        <>
          <div className="pcb-setting-stack">
            <label className="pcb-setting-row">
              {uiText('ui.net')}
              <select aria-label={uiText('ui.selected_zone_net')} className="pcb-setting-input" value={draft.net} disabled={tool.busy} onChange={(event) => set({ net: event.target.value })}>
                {(netNames.includes(draft.net) ? netNames : [draft.net, ...netNames]).map((name) => <option key={name} value={name}>{name}</option>)}
              </select>
            </label>
            <label className="pcb-setting-row">
              {uiText('ui.layer')}
              <select aria-label={uiText('ui.selected_zone_layer')} className="pcb-setting-input" value={draft.layer} disabled={tool.busy} onChange={(event) => set({ layer: event.target.value as PcbLayerId })}>
                {copperStackup(layerCount).map((id) => <option key={id} value={id}>{layerLabel(id)} · {layerLongLabel(id)}</option>)}
              </select>
            </label>
            <label className="pcb-setting-row">
              {uiText('ui.clearance_mm')}
              <input
                aria-label={uiText('ui.selected_zone_clearance')}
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
              {uiText('ui.board_edge_mm')}
              <input
                aria-label={uiText('ui.selected_zone_edge_clearance')}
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
              {uiText('ui.thermal_relief')}
              <input
                aria-label={uiText('ui.selected_zone_thermal_relief')}
                type="checkbox"
                checked={draft.thermalRelief}
                disabled={tool.busy}
                onChange={(event) => set({ thermalRelief: event.target.checked })}
              />
            </label>
          </div>
          <div className="pcb-outline-shapes" role="group" aria-label={uiText('ui.zone_actions')}>
            <button type="button" className="pcb-mode-button pcb-mode-button-active" disabled={tool.busy || !changed} onClick={() => { void tool.update(zone.id, draft); }}>
              {zone.unfilled ? uiText('ui.apply') : uiText('ui.apply_refill')}
            </button>
            {zone.unfilled ? (
              <button type="button" className="pcb-mode-button" disabled={tool.busy} onClick={() => { void tool.refill([zone.id]); }}>
                {uiText('ui.fill')}
              </button>
            ) : (
              <>
                <button type="button" className="pcb-mode-button" disabled={tool.busy} onClick={() => { void tool.refill([zone.id]); }}>
                  {uiText('ui.refill')}
                </button>
                <button type="button" className="pcb-mode-button" disabled={tool.busy} title={uiText('ui.keep_outline_and_remove_copper_fill')} onClick={() => { void tool.unfill([zone.id]); }}>
                  {uiText('ui.unfill')}
                </button>
              </>
            )}
          </div>
        </>
      )}
      <div className="pcb-outline-shapes" role="group" aria-label={uiText('ui.delete_zone')}>
        <button type="button" className="pcb-mode-button" disabled={tool.busy} onClick={() => { void tool.remove(zone.id); }}>
          {uiText('ui.delete')}
        </button>
        <button type="button" className="pcb-mode-button" onClick={() => tool.setEditingZoneId(null)}>
          {uiText('ui.close')}
        </button>
      </div>
    </section>
  );
}
