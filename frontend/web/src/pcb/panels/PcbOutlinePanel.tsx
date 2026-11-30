import { outlineRectangle, rectangleOutline, type OutlineCorner } from '../boardOutline';
import type { usePcbOutlineTool } from '../usePcbOutlineTool';
type Tool = ReturnType<typeof usePcbOutlineTool>;
export function PcbOutlinePanel({ tool }: { tool: Tool }) {
  const rect = outlineRectangle(tool.draft), vertex = tool.draft.kind === 'polygon' ? tool.draft.vertices[tool.selectedVertex] : null;
  const number = (label: string, value: number, onChange: (v: number) => void, min?: number) => <label className="pcb-setting-row">{label}<input aria-label={label} className="pcb-setting-input" type="number" step="0.1" min={min} value={value / 10} onChange={e => { const raw=e.target.value; const value=Number(raw); if(raw!=='' && Number.isFinite(value) && (min===undefined || value>=min)) onChange(value*10); }} disabled={tool.busy} /></label>;
  const setRect = (index: number, value: number) => { if (rect && tool.draft.kind === 'polygon') { const next = [...rect]; next[index] = value; tool.change(rectangleOutline(next[0], next[1], next[2], next[3], tool.draft.vertices.map(v => v.corner))); } };
  const setKind = (kind: OutlineCorner['kind']) => tool.corner(kind === 'sharp' ? { kind } : { kind, size: vertex?.corner.kind !== 'sharp' ? vertex?.corner.size ?? 10 : 10 });
  const safe = tool.review?.preview.safe_to_apply && tool.review.preview.regression_issue_count === 0;
  return <section className="pcb-outline-panel" aria-label="基板外形設定">
    <h4>基板外形</h4>
    <div className="pcb-outline-shapes" role="group" aria-label="外形の種類">{([['rectangle', '矩形'], ['circle', '円'], ['polygon', '多角形']] as const).map(([key, label]) => <button key={key} className={`pcb-mode-button ${tool.mode === key ? 'pcb-mode-button-active' : ''}`} disabled={tool.busy} aria-pressed={tool.mode === key} onClick={() => tool.shape(key)}>{label}</button>)}</div>
    <p className="pcb-layer-help">{tool.drawing ? '基板をクリックして頂点を追加。始点クリックまたはダブルクリックで閉じます。' : tool.mode === 'circle' ? '基板クリックで中心を指定。寸法はmmです。' : tool.mode === 'rectangle' ? (tool.rectAnchorSet ? '対角の位置をクリックすると、その2点で矩形の大きさが決まります（数値入力でも指定できます）。' : '基板をクリックして1つ目の角を指定し、続けて対角をクリック。角を選択してC/R加工できます。') : '頂点を選択して位置やC/R加工を編集。寸法はmmです。'}</p>
    {rect ? <div className="pcb-setting-stack">{number('左上 X (mm)', rect[0], v => setRect(0, v))}{number('左上 Y (mm)', rect[1], v => setRect(1, v))}{number('外形の幅 (mm)', rect[2], v => setRect(2, v), 0.1)}{number('外形の高さ (mm)', rect[3], v => setRect(3, v), 0.1)}</div> : null}
    {tool.draft.kind === 'circle' ? <div className="pcb-setting-stack">
      {number('中心 X (mm)', tool.draft.center[0], v => { if (tool.draft.kind === 'circle') tool.change({ ...tool.draft, center: [v, tool.draft.center[1]] }); })}
      {number('中心 Y (mm)', tool.draft.center[1], v => { if (tool.draft.kind === 'circle') tool.change({ ...tool.draft, center: [tool.draft.center[0], v] }); })}
      {number('直径 (mm)', tool.draft.radius * 2, v => { if (tool.draft.kind === 'circle') tool.change({ ...tool.draft, radius: v / 2 }); }, 0.1)}
    </div> : null}
    {tool.draft.kind === 'polygon' ? <>
      <div className="pcb-outline-vertices" role="group" aria-label="外形の頂点">{tool.draft.vertices.map((v, i) => <button key={i} className={`pcb-mode-button ${tool.selectedVertex === i ? 'pcb-mode-button-active' : ''}`} disabled={tool.busy} aria-label={`頂点 ${i + 1}`} aria-pressed={tool.selectedVertex === i} onClick={() => tool.setSelectedVertex(i)}>{i + 1}<small>{v.corner.kind === 'sharp' ? '角' : `${v.corner.kind === 'chamfer' ? 'C' : 'R'}${(v.corner.size / 10).toFixed(1)}`}</small></button>)}</div>
      {vertex ? <fieldset disabled={tool.busy} className="pcb-outline-corner"><legend>頂点 {tool.selectedVertex + 1}</legend>
        {tool.mode === 'polygon' ? <>{number('頂点 X (mm)', vertex.point[0], v => tool.vertexPoint([v, vertex.point[1]]))}{number('頂点 Y (mm)', vertex.point[1], v => tool.vertexPoint([vertex.point[0], v]))}</> : null}
        <label className="pcb-setting-row">角の加工<select aria-label="角の加工" className="pcb-setting-input" value={vertex.corner.kind} onChange={e => setKind(e.target.value as OutlineCorner['kind'])}><option value="sharp">加工なし</option><option value="chamfer">C面取り</option><option value="fillet">R角丸</option></select></label>
        {vertex.corner.kind !== 'sharp' ? number(vertex.corner.kind === 'fillet' ? 'R半径 (mm)' : 'C寸法 (mm)', vertex.corner.size, v => tool.corner({ kind: vertex.corner.kind === 'sharp' ? 'chamfer' : vertex.corner.kind, size: v }), 0.1) : null}
        <button className="pcb-mode-button" onClick={() => tool.corner(vertex.corner, true)}>すべての角に適用</button>
        {tool.mode === 'polygon' ? <button className="pcb-mode-button" onClick={() => { if (tool.draft.kind === 'polygon') { tool.change({ ...tool.draft, vertices: tool.draft.vertices.filter((_, i) => i !== tool.selectedVertex) }); tool.setSelectedVertex(0); } }}>この頂点を削除</button> : null}
      </fieldset> : null}
      {tool.drawing ? <button className="pcb-mode-button" disabled={tool.draft.vertices.length < 3} onClick={() => tool.setDrawing(false)}>多角形を閉じる</button> : null}
    </> : null}
    {tool.error ? <p className="pcb-text-error" role="alert">{tool.error}</p> : null}
    {tool.review ? <div role="status" className="pcb-outline-review"><strong>{safe ? 'DRC差分なし・適用できます' : '外形を調整してください'}</strong>{tool.review.preview.new_issues.slice(0, 6).map((i, index) => <p key={index}>{i.code}: {i.message}</p>)}</div> : null}
    {!tool.review && !tool.drawing ? <p className="pcb-layer-help">「外形をプレビュー」で確認すると適用できます。位置や寸法を変えたら、もう一度プレビューしてください。</p> : null}
    <div className="pcb-mode-row"><button className="pcb-mode-button" disabled={tool.busy || !tool.geometry || tool.drawing} onClick={() => void tool.submit()}>外形をプレビュー</button><button className="pcb-mode-button" disabled={tool.busy || !safe || tool.drawing} onClick={() => void tool.submit(true)}>外形を適用</button></div>
  </section>;
}
