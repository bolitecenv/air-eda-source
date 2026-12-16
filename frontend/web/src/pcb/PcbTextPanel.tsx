import { useText } from '../common/language';
import type { usePcbTextTool } from './usePcbTextTool';
import { TEXT_LAYERS, textMillimeters } from './rendering/pcbText';
import { layerLabel, type PcbLayerId } from './types';

type TextTool = ReturnType<typeof usePcbTextTool>;
export function PcbTextPanel({tool,layer,onDelete}: {tool:TextTool;layer:PcbLayerId;onDelete:()=>void}) {
  const uiText = useText();
  const patch = (next:Partial<TextTool['settings']>) => tool.setSettings((previous)=>({...previous,...next}));
  return <section className="pcb-text-panel" aria-label={uiText('ui.pcb_text_settings')}>
    <h4>{tool.editingText ? uiText('ui.edit_text') : uiText('ui.add_text')}</h4>
    <label className="pcb-text-content">{uiText('ui.text')}
      <textarea aria-label={uiText('ui.text')} rows={3} maxLength={512} value={tool.settings.text} onChange={(e)=>patch({text:e.target.value})} />
    </label>
    <div className="pcb-setting-stack">
      <label className="pcb-setting-row">{uiText('ui.layer_2')}
        <select aria-label={uiText('ui.text_layer')} className="pcb-setting-input" value={layer} onChange={(e)=>tool.changeLayer(e.target.value as PcbLayerId)}>
          {TEXT_LAYERS.map((id)=><option key={id} value={id}>{layerLabel(id)}</option>)}
        </select>
      </label>
      <label className="pcb-setting-row">{uiText('ui.height_mm_3')}
        <input aria-label={uiText('ui.height_mm_3')} className="pcb-setting-input" type="number" min="0.2" max="20" step="0.1" value={textMillimeters(tool.settings.height)} onChange={(e)=>patch({height:Number(e.target.value)*10})}/>
      </label>
      <label className="pcb-setting-row">{uiText('ui.thickness_mm')}
        <input aria-label={uiText('ui.text_thickness_mm')} className="pcb-setting-input" type="number" min={textMillimeters(tool.minimum)} max="2" step="0.01" aria-invalid={tool.tooThin} value={textMillimeters(tool.settings.thickness)} onChange={(e)=>patch({thickness:Number(e.target.value)*10})}/>
      </label>
      <label className="pcb-setting-row">{uiText('ui.rotation')}
        <input aria-label={uiText('ui.text_rotation')} className="pcb-setting-input" type="number" min="-360" max="360" step="90" value={tool.settings.rotation} onChange={(e)=>patch({rotation:Number(e.target.value)})}/>
      </label>
      <label className="pcb-setting-toggle"><input type="checkbox" checked={tool.settings.mirrored} onChange={(e)=>patch({mirrored:e.target.checked})}/>{uiText('ui.mirrored')}</label>
    </div>
    {tool.error ? <p className="pcb-text-error" role="alert">{tool.error}</p> : <p className="pcb-layer-help" role="status">{tool.busy || !tool.geometry ? uiText('ui.generating_glyph_geometry') : tool.editingText ? uiText('ui.drag_to_move') : uiText('ui.click_the_board_to_place_esc_to')}</p>}
    {tool.tooThin && tool.minimum > 0.5 && tool.minimum <= 20 &&
      <button type="button" className="pcb-mode-button"
        onClick={() => patch({thickness: tool.minimum, height: Math.max(tool.settings.height, 2 * tool.minimum)})}>
        {uiText('pcb.useTextMinimum', textMillimeters(tool.minimum))}
      </button>}
    {tool.editingText ? <div className="pcb-mode-row">
      <button type="button" className="pcb-mode-button" disabled={!tool.geometry || tool.busy || !!tool.error} onClick={tool.applyEdit}>{uiText('ui.apply_changes')}</button>
      <button type="button" className="pcb-mode-button" onClick={onDelete}>{uiText('ui.delete_text')}</button>
    </div> : null}
  </section>;
}
