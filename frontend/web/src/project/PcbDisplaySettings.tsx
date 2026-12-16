import { useText } from '../common/language';
import { usePartSides, usePourDisplay, useRenderer, useViaDisplay } from '../pcb/displayPreferences';
import { usePartTextVisibility } from '../pcb/usePartTextVisibility';
import { usePcbSeeThrough } from '../pcb/usePcbSeeThrough';
import { VIA_DISPLAY_KINDS } from '../pcb/viaDisplay';

function Toggle({ label, checked, toggle }: { label: string; checked: boolean; toggle: () => void }) {
  return <label className="editor-pcb-toggle">
    <input type="checkbox" checked={checked} onChange={toggle} />{label}
  </label>;
}

export function PcbDisplaySettings() {
  const t = useText();
  const [gpu, setGPU] = useRenderer();
  const [sides, setSides] = usePartSides();
  const [vias, setVias] = useViaDisplay();
  const [pours, setPours] = usePourDisplay();
  const { partText, togglePartText } = usePartTextVisibility();
  const { seeThrough, toggleSeeThrough, setSeeThroughOpacity, resetSeeThrough } = usePcbSeeThrough();
  return <div role="tabpanel" id="editor-settings-panel-pcb" aria-labelledby="editor-settings-tab-pcb" className="editor-settings-panel editor-pcb-display">
    <section className="editor-settings-group">
      <h3>{t('ui.renderer')}</h3>
      <div className="editor-pcb-renderer">
        {([[null, t('ui.auto')], [true, 'WebGL 2'], [false, 'SVG']] as const).map(([value, label]) =>
          <label key={label}><input type="radio" name="pcb-renderer" checked={gpu === value} onChange={() => setGPU(value)} />{label}</label>)}
      </div>
    </section>
    <section className="editor-settings-group">
      <h3>{t('ui.part_display')}</h3>
      {(['front', 'back'] as const).map(side => <Toggle key={side} label={side === 'front' ? t('ui.front_parts') : t('ui.back_parts')}
        checked={sides[side]} toggle={() => setSides(prev => ({ ...prev, [side]: !prev[side] }))} />)}
      {([['refdes',t('ui.refdes')], ['footprint',t('ui.footprint_2')],
        ['padNumbers',t('ui.pad_numbers')], ['netNames',t('ui.net_names')]] as const).map(([key,label]) =>
        <Toggle key={key} label={label} checked={partText[key]} toggle={() => togglePartText(key)} />)}
    </section>
    <section className="editor-settings-group">
      <h3>{t('ui.via_display')}</h3>
      {VIA_DISPLAY_KINDS.map(({kind,label,enLabel}) => <Toggle key={kind} label={t(label,enLabel)} checked={vias[kind]}
        toggle={() => setVias(prev => ({ ...prev, [kind]: !prev[kind] }))} />)}
      <Toggle label={t('ui.dim_off_layer_vias')} checked={vias.dimOffLayer}
        toggle={() => setVias(prev => ({ ...prev, dimOffLayer: !prev.dimOffLayer }))} />
    </section>
    <section className="editor-settings-group">
      <h3>{t('ui.zone_display')}</h3>
      <Toggle label={t('ui.zone_entry_markers')} checked={pours.pourEntryMarkers}
        toggle={() => setPours(prev => ({ ...prev, pourEntryMarkers: !prev.pourEntryMarkers }))} />
      <Toggle label={t('ui.solid_active_layer_zones')} checked={pours.solidActivePours}
        toggle={() => setPours(prev => ({ ...prev, solidActivePours: !prev.solidActivePours }))} />
    </section>
    <section className="editor-settings-group">
      <h3>{t('ui.see_through')}</h3>
      <Toggle label={t('ui.enable_see_through')} checked={seeThrough.enabled} toggle={toggleSeeThrough} />
      {seeThrough.enabled && <>
        <button type="button" className="editor-pcb-reset" onClick={resetSeeThrough}>{t('ui.reset_defaults')}</button>
        {([['tracks',t('ui.tracks')],['vias',t('ui.vias')],['pads',t('ui.pads')],['zones',t('ui.zones')],
          ['bodies',t('ui.part_bodies')],['inactive',t('ui.inactive')]] as const).map(([key,label]) =>
          <label key={key} className="editor-pcb-opacity">{label}
            <input type="range" min={0} max={100} step={5} value={Math.round(seeThrough[key]*100)}
              onChange={e => setSeeThroughOpacity(key, Number(e.target.value)/100)} />
            <span>{Math.round(seeThrough[key]*100)}%</span>
          </label>)}
      </>}
    </section>
  </div>;
}
