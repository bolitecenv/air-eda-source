import { useText } from '../../common/language';
import { outlineRectangle, rectangleOutline, type OutlineCorner } from '../boardOutline';
import type { usePcbOutlineTool } from '../usePcbOutlineTool';
type Tool = ReturnType<typeof usePcbOutlineTool>;
export function PcbOutlinePanel({ tool }: { tool: Tool }) {
  const uiText = useText();
  const rect = outlineRectangle(tool.draft), vertex = tool.draft.kind === 'polygon' ? tool.draft.vertices[tool.selectedVertex] : null;
  const number = (label: string, value: number, onChange: (v: number) => void, min?: number) => <label className="pcb-setting-row">{label}<input aria-label={label} className="pcb-setting-input" type="number" step="0.1" min={min} value={value / 10} onChange={e => { const raw=e.target.value; const value=Number(raw); if(raw!=='' && Number.isFinite(value) && (min===undefined || value>=min)) onChange(value*10); }} disabled={tool.busy} /></label>;
  const setRect = (index: number, value: number) => { if (rect && tool.draft.kind === 'polygon') { const next = [...rect]; next[index] = value; tool.change(rectangleOutline(next[0], next[1], next[2], next[3], tool.draft.vertices.map(v => v.corner))); } };
  const setKind = (kind: OutlineCorner['kind']) => tool.corner(kind === 'sharp' ? { kind } : { kind, size: vertex?.corner.kind !== 'sharp' ? vertex?.corner.size ?? 10 : 10 });
  const safe = tool.review?.preview.safe_to_apply && tool.review.preview.regression_issue_count === 0;
  return <section className="pcb-outline-panel" aria-label={uiText('基板外形設定', 'Board outline settings')}>
    <h4>{uiText('基板外形', 'Board Outline')}</h4>
    <div className="pcb-outline-shapes" role="group" aria-label={uiText('外形の種類', 'Outline shape')}>{([['rectangle', uiText('矩形', 'Rectangle')], ['circle', uiText('円', 'Circle')], ['polygon', uiText('多角形', 'Polygon')]] as const).map(([key, label]) => <button key={key} className={`pcb-mode-button ${tool.mode === key ? 'pcb-mode-button-active' : ''}`} disabled={tool.busy} aria-pressed={tool.mode === key} onClick={() => tool.shape(key)}>{label}</button>)}</div>
    <p className="pcb-layer-help">{tool.drawing
      ? uiText('基板をクリックして頂点を追加。始点クリックまたはダブルクリックで閉じます。', 'Click the board to add vertices. Click the first point or double-click to close.')
      : tool.mode === 'circle'
        ? uiText('中心点や外周をドラッグして移動・サイズ変更できます（数値入力も可）。離すとそのまま適用されます。', 'Drag the center or circumference to move or resize (or enter values). Applies immediately on release.')
        : tool.mode === 'rectangle'
          ? (tool.rectAnchorSet
            ? uiText('対角の位置をクリックすると、その2点で矩形の大きさが決まります（数値入力でも指定できます）。', 'Click the opposite corner to define the rectangle (or enter numeric values).')
            : uiText('辺や頂点を直接ドラッグしてサイズ変更できます。角を選択してC/R加工、または2点クリックで描き直しもできます。', 'Drag edges or vertices directly to resize, select a corner to chamfer/fillet, or click two corners to redraw.'))
          : uiText('頂点や辺をドラッグして移動・変形できます。頂点を選択して数値やC/R加工も編集できます。', 'Drag vertices or edges to reshape, or select a vertex to edit coordinates or chamfer/fillet.')}</p>
    {rect ? <div className="pcb-setting-stack">{number(uiText('左上 X (mm)', 'Left X (mm)'), rect[0], v => setRect(0, v))}{number(uiText('左上 Y (mm)', 'Top Y (mm)'), rect[1], v => setRect(1, v))}{number(uiText('外形の幅 (mm)', 'Width (mm)'), rect[2], v => setRect(2, v), 0.1)}{number(uiText('外形の高さ (mm)', 'Height (mm)'), rect[3], v => setRect(3, v), 0.1)}</div> : null}
    {tool.draft.kind === 'circle' ? <div className="pcb-setting-stack">
      {number(uiText('中心 X (mm)', 'Center X (mm)'), tool.draft.center[0], v => { if (tool.draft.kind === 'circle') tool.change({ ...tool.draft, center: [v, tool.draft.center[1]] }); })}
      {number(uiText('中心 Y (mm)', 'Center Y (mm)'), tool.draft.center[1], v => { if (tool.draft.kind === 'circle') tool.change({ ...tool.draft, center: [tool.draft.center[0], v] }); })}
      {number(uiText('直径 (mm)', 'Diameter (mm)'), tool.draft.radius * 2, v => { if (tool.draft.kind === 'circle') tool.change({ ...tool.draft, radius: v / 2 }); }, 0.1)}
    </div> : null}
    {tool.draft.kind === 'polygon' ? <>
      <div className="pcb-outline-vertices" role="group" aria-label={uiText('外形の頂点', 'Outline vertices')}>{tool.draft.vertices.map((v, i) => <button key={i} className={`pcb-mode-button ${tool.selectedVertex === i ? 'pcb-mode-button-active' : ''}`} disabled={tool.busy} aria-label={uiText(`頂点 ${i + 1}`, `Vertex ${i + 1}`)} aria-pressed={tool.selectedVertex === i} onClick={() => tool.setSelectedVertex(i)}>{i + 1}<small>{v.corner.kind === 'sharp' ? uiText('角', 'Sharp') : `${v.corner.kind === 'chamfer' ? 'C' : 'R'}${(v.corner.size / 10).toFixed(1)}`}</small></button>)}</div>
      {vertex ? <fieldset disabled={tool.busy} className="pcb-outline-corner"><legend>{uiText(`頂点 ${tool.selectedVertex + 1}`, `Vertex ${tool.selectedVertex + 1}`)}</legend>
        {tool.mode === 'polygon' ? <>{number(uiText('頂点 X (mm)', 'Vertex X (mm)'), vertex.point[0], v => tool.vertexPoint([v, vertex.point[1]]))}{number(uiText('頂点 Y (mm)', 'Vertex Y (mm)'), vertex.point[1], v => tool.vertexPoint([vertex.point[0], v]))}</> : null}
        <label className="pcb-setting-row">{uiText('角の加工', 'Corner style')}<select aria-label={uiText('角の加工', 'Corner style')} className="pcb-setting-input" value={vertex.corner.kind} onChange={e => setKind(e.target.value as OutlineCorner['kind'])}><option value="sharp">{uiText('加工なし', 'Sharp')}</option><option value="chamfer">{uiText('C面取り', 'Chamfer')}</option><option value="fillet">{uiText('R角丸', 'Fillet')}</option></select></label>
        {vertex.corner.kind !== 'sharp' ? number(vertex.corner.kind === 'fillet' ? uiText('R半径 (mm)', 'Fillet radius (mm)') : uiText('C寸法 (mm)', 'Chamfer size (mm)'), vertex.corner.size, v => tool.corner({ kind: vertex.corner.kind === 'sharp' ? 'chamfer' : vertex.corner.kind, size: v }), 0.1) : null}
        <button className="pcb-mode-button" onClick={() => tool.corner(vertex.corner, true)}>{uiText('すべての角に適用', 'Apply to all corners')}</button>
        {tool.mode === 'polygon' ? <button className="pcb-mode-button" onClick={() => { if (tool.draft.kind === 'polygon') { tool.change({ ...tool.draft, vertices: tool.draft.vertices.filter((_, i) => i !== tool.selectedVertex) }); tool.setSelectedVertex(0); } }}>{uiText('この頂点を削除', 'Delete vertex')}</button> : null}
      </fieldset> : null}
      {tool.drawing ? <button className="pcb-mode-button" disabled={tool.draft.vertices.length < 3} onClick={() => tool.setDrawing(false)}>{uiText('多角形を閉じる', 'Close polygon')}</button> : null}
    </> : null}
    {tool.error ? <p className="pcb-text-error" role="alert">{tool.error}</p> : null}
    {tool.review ? <div role="status" className="pcb-outline-review"><strong>{safe ? uiText('DRC差分なし・適用できます', 'No DRC regression — ready to apply') : uiText('外形を調整してください', 'Adjust outline')}</strong>{tool.review.preview.new_issues.slice(0, 6).map((i, index) => <p key={index}>{i.code}: {i.message}</p>)}</div> : null}
    {!tool.review && !tool.drawing ? <p className="pcb-layer-help">{uiText('数値変更後は「外形を適用」で反映できます（DRC差分を見たい場合のみプレビューを使用）。', 'Click "Apply outline" after editing values (use Preview only if you want to inspect DRC deltas).')}</p> : null}
    <div className="pcb-mode-row"><button className="pcb-mode-button" disabled={tool.busy || !tool.draftPath || tool.drawing} onClick={() => void tool.submit()}>{uiText('外形をプレビュー', 'Preview outline')}</button><button className="pcb-mode-button" disabled={tool.busy || !tool.draftPath || tool.drawing} onClick={() => void tool.submit(true)}>{uiText('外形を適用', 'Apply outline')}</button></div>
  </section>;
}
