import { useText } from '../common/language';
import type { usePcbTextTool } from './usePcbTextTool';
import { TEXT_LAYERS } from './rendering/pcbText';
import { layerLabel, type PcbLayerId } from './types';

type TextTool = ReturnType<typeof usePcbTextTool>;
export function PcbTextPanel({tool,layer,onDelete}: {tool:TextTool;layer:PcbLayerId;onDelete:()=>void}) {
  const uiText = useText();
  const patch = (next:Partial<TextTool['settings']>) => tool.setSettings((previous)=>({...previous,...next}));
  return <section className="pcb-text-panel" aria-label={uiText('PCB テキスト設定', 'PCB text settings')}>
    <h4>{tool.editingText ? uiText('テキストを編集', 'Edit Text') : uiText('テキストを追加', 'Add Text')}</h4>
    <label className="pcb-text-content">{uiText('テキスト', 'Text')}
      <textarea aria-label={uiText('テキスト', 'Text')} rows={3} maxLength={512} value={tool.settings.text} onChange={(e)=>patch({text:e.target.value})} />
    </label>
    <div className="pcb-setting-stack">
      <label className="pcb-setting-row">{uiText('レイヤー', 'Layer')}
        <select aria-label={uiText('テキストのレイヤー', 'Text layer')} className="pcb-setting-input" value={layer} onChange={(e)=>tool.changeLayer(e.target.value as PcbLayerId)}>
          {TEXT_LAYERS.map((id)=><option key={id} value={id}>{layerLabel(id)}</option>)}
        </select>
      </label>
      <label className="pcb-setting-row">{uiText('文字高 (mm)', 'Height (mm)')}
        <input aria-label={uiText('文字高 (mm)', 'Height (mm)')} className="pcb-setting-input" type="number" min="0.2" max="20" step="0.1" value={tool.settings.height/10} onChange={(e)=>patch({height:Number(e.target.value)*10})}/>
      </label>
      <label className="pcb-setting-row">{uiText('線幅 (mm)', 'Thickness (mm)')}
        <input aria-label={uiText('テキストの線幅 (mm)', 'Text thickness (mm)')} className="pcb-setting-input" type="number" min="0.05" max="2" step="0.05" value={tool.settings.thickness/10} onChange={(e)=>patch({thickness:Number(e.target.value)*10})}/>
      </label>
      <label className="pcb-setting-row">{uiText('回転 (°)', 'Rotation (°)')}
        <input aria-label={uiText('テキストの回転 (°)', 'Text rotation (°)')} className="pcb-setting-input" type="number" min="-360" max="360" step="90" value={tool.settings.rotation} onChange={(e)=>patch({rotation:Number(e.target.value)})}/>
      </label>
      <label className="pcb-setting-toggle"><input type="checkbox" checked={tool.settings.mirrored} onChange={(e)=>patch({mirrored:e.target.checked})}/>{uiText('左右反転', 'Mirrored')}</label>
    </div>
    {tool.error ? <p className="pcb-text-error" role="alert">{tool.error}</p> : <p className="pcb-layer-help" role="status">{tool.busy || !tool.geometry ? uiText('文字形状を生成中…', 'Generating glyph geometry…') : tool.editingText ? uiText('ドラッグで移動できます。', 'Drag to move.') : uiText('基板をクリックして配置 · Escで終了', 'Click the board to place · Esc to exit')}</p>}
    {tool.editingText ? <div className="pcb-mode-row">
      <button type="button" className="pcb-mode-button" disabled={!tool.geometry || tool.busy || !!tool.error} onClick={tool.applyEdit}>{uiText('変更を適用', 'Apply changes')}</button>
      <button type="button" className="pcb-mode-button" onClick={onDelete}>{uiText('テキストを削除', 'Delete text')}</button>
    </div> : null}
  </section>;
}
