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
      <h3>{t('描画方式', 'Renderer')}</h3>
      <div className="editor-pcb-renderer">
        {([[null, t('自動', 'Auto')], [true, 'WebGL 2'], [false, 'SVG']] as const).map(([value, label]) =>
          <label key={label}><input type="radio" name="pcb-renderer" checked={gpu === value} onChange={() => setGPU(value)} />{label}</label>)}
      </div>
    </section>
    <section className="editor-settings-group">
      <h3>{t('パーツ表示', 'Part display')}</h3>
      {(['front', 'back'] as const).map(side => <Toggle key={side} label={side === 'front' ? t('表の部品','Front parts') : t('裏の部品','Back parts')}
        checked={sides[side]} toggle={() => setSides(prev => ({ ...prev, [side]: !prev[side] }))} />)}
      {([['refdes',t('リファレンス','RefDes')], ['footprint',t('フットプリント名','Footprint')],
        ['padNumbers',t('パッド番号','Pad numbers')], ['netNames',t('ネット名','Net names')]] as const).map(([key,label]) =>
        <Toggle key={key} label={label} checked={partText[key]} toggle={() => togglePartText(key)} />)}
    </section>
    <section className="editor-settings-group">
      <h3>{t('ビア表示', 'Via display')}</h3>
      {VIA_DISPLAY_KINDS.map(({kind,label,enLabel}) => <Toggle key={kind} label={t(label,enLabel)} checked={vias[kind]}
        toggle={() => setVias(prev => ({ ...prev, [kind]: !prev[kind] }))} />)}
      <Toggle label={t('作業層以外のビアを暗く','Dim off-layer vias')} checked={vias.dimOffLayer}
        toggle={() => setVias(prev => ({ ...prev, dimOffLayer: !prev.dimOffLayer }))} />
    </section>
    <section className="editor-settings-group">
      <h3>{t('ベタ表示','Zone display')}</h3>
      <Toggle label={t('ベタ接続マーカー','Zone entry markers')} checked={pours.pourEntryMarkers}
        toggle={() => setPours(prev => ({ ...prev, pourEntryMarkers: !prev.pourEntryMarkers }))} />
      <Toggle label={t('アクティブ層ベタを不透明','Solid active-layer zones')} checked={pours.solidActivePours}
        toggle={() => setPours(prev => ({ ...prev, solidActivePours: !prev.solidActivePours }))} />
    </section>
    <section className="editor-settings-group">
      <h3>{t('透過表示','See-through')}</h3>
      <Toggle label={t('透過表示を有効にする','Enable see-through')} checked={seeThrough.enabled} toggle={toggleSeeThrough} />
      {seeThrough.enabled && <>
        <button type="button" className="editor-pcb-reset" onClick={resetSeeThrough}>{t('既定値に戻す','Reset defaults')}</button>
        {([['tracks',t('配線','Tracks')],['vias',t('ビア','Vias')],['pads',t('パッド','Pads')],['zones',t('ベタ','Zones')],
          ['bodies',t('部品ボディ','Part bodies')],['inactive',t('非アクティブ','Inactive')]] as const).map(([key,label]) =>
          <label key={key} className="editor-pcb-opacity">{label}
            <input type="range" min={0} max={100} step={5} value={Math.round(seeThrough[key]*100)}
              onChange={e => setSeeThroughOpacity(key, Number(e.target.value)/100)} />
            <span>{Math.round(seeThrough[key]*100)}%</span>
          </label>)}
      </>}
    </section>
  </div>;
}
