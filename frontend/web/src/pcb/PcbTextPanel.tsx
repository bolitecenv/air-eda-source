import type { usePcbTextTool } from './usePcbTextTool';
import { TEXT_LAYERS } from './rendering/pcbText';
import { layerLabel, type PcbLayerId } from './types';

type TextTool = ReturnType<typeof usePcbTextTool>;
export function PcbTextPanel({tool,layer,onDelete}: {tool:TextTool;layer:PcbLayerId;onDelete:()=>void}) {
  const patch = (next:Partial<TextTool['settings']>) => tool.setSettings((previous)=>({...previous,...next}));
  return <section className="pcb-text-panel" aria-label="PCB text settings">
    <h4>{tool.editingText ? 'テキストを編集' : 'テキストを追加'}</h4>
    <label className="pcb-text-content">テキスト
      <textarea aria-label="テキスト" rows={3} maxLength={512} value={tool.settings.text} onChange={(e)=>patch({text:e.target.value})} />
    </label>
    <div className="pcb-setting-stack">
      <label className="pcb-setting-row">レイヤー
        <select aria-label="テキストのレイヤー" className="pcb-setting-input" value={layer} onChange={(e)=>tool.changeLayer(e.target.value as PcbLayerId)}>
          {TEXT_LAYERS.map((id)=><option key={id} value={id}>{layerLabel(id)}</option>)}
        </select>
      </label>
      <label className="pcb-setting-row">文字高 (mm)
        <input aria-label="文字高 (mm)" className="pcb-setting-input" type="number" min="0.2" max="20" step="0.1" value={tool.settings.height/10} onChange={(e)=>patch({height:Number(e.target.value)*10})}/>
      </label>
      <label className="pcb-setting-row">線幅 (mm)
        <input aria-label="テキストの線幅 (mm)" className="pcb-setting-input" type="number" min="0.05" max="2" step="0.05" value={tool.settings.thickness/10} onChange={(e)=>patch({thickness:Number(e.target.value)*10})}/>
      </label>
      <label className="pcb-setting-row">回転 (°)
        <input aria-label="テキストの回転 (°)" className="pcb-setting-input" type="number" min="-360" max="360" step="90" value={tool.settings.rotation} onChange={(e)=>patch({rotation:Number(e.target.value)})}/>
      </label>
      <label className="pcb-setting-toggle"><input type="checkbox" checked={tool.settings.mirrored} onChange={(e)=>patch({mirrored:e.target.checked})}/>左右反転</label>
    </div>
    {tool.error ? <p className="pcb-text-error" role="alert">{tool.error}</p> : <p className="pcb-layer-help" role="status">{tool.busy || !tool.geometry ? '文字形状を生成中…' : tool.editingText ? 'ドラッグで移動できます。' : '基板をクリックして配置 · Escで終了'}</p>}
    {tool.editingText ? <div className="pcb-mode-row">
      <button type="button" className="pcb-mode-button" disabled={!tool.geometry || tool.busy || !!tool.error} onClick={tool.applyEdit}>変更を適用</button>
      <button type="button" className="pcb-mode-button" onClick={onDelete}>テキストを削除</button>
    </div> : null}
  </section>;
}
