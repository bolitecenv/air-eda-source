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
  return <section className="pcb-outline-panel" aria-label={uiText('ui.board_outline_settings')}>
    <h4>{uiText('ui.board_outline_2')}</h4>
    <div className="pcb-outline-shapes" role="group" aria-label={uiText('ui.outline_shape')}>{([['rectangle', uiText('ui.rectangle')], ['circle', uiText('ui.circle')], ['polygon', uiText('ui.polygon')]] as const).map(([key, label]) => <button key={key} className={`pcb-mode-button ${tool.mode === key ? 'pcb-mode-button-active' : ''}`} disabled={tool.busy} aria-pressed={tool.mode === key} onClick={() => tool.shape(key)}>{label}</button>)}</div>
    <p className="pcb-layer-help">{tool.drawing
      ? uiText('ui.click_the_board_to_add_vertices_click')
      : tool.mode === 'circle'
        ? uiText('ui.drag_the_center_or_circumference_to_move')
        : tool.mode === 'rectangle'
          ? (tool.rectAnchorSet
            ? uiText('ui.click_the_opposite_corner_to_define_the')
            : uiText('ui.drag_edges_or_vertices_directly_to_resize'))
          : uiText('ui.drag_vertices_or_edges_to_reshape_or')}</p>
    {rect ? <div className="pcb-setting-stack">{number(uiText('ui.left_x_mm'), rect[0], v => setRect(0, v))}{number(uiText('ui.top_y_mm'), rect[1], v => setRect(1, v))}{number(uiText('ui.width_mm_3'), rect[2], v => setRect(2, v), 0.1)}{number(uiText('ui.height_mm_4'), rect[3], v => setRect(3, v), 0.1)}</div> : null}
    {tool.draft.kind === 'circle' ? <div className="pcb-setting-stack">
      {number(uiText('ui.center_x_mm_2'), tool.draft.center[0], v => { if (tool.draft.kind === 'circle') tool.change({ ...tool.draft, center: [v, tool.draft.center[1]] }); })}
      {number(uiText('ui.center_y_mm_2'), tool.draft.center[1], v => { if (tool.draft.kind === 'circle') tool.change({ ...tool.draft, center: [tool.draft.center[0], v] }); })}
      {number(uiText('ui.diameter_mm'), tool.draft.radius * 2, v => { if (tool.draft.kind === 'circle') tool.change({ ...tool.draft, radius: v / 2 }); }, 0.1)}
    </div> : null}
    {tool.draft.kind === 'polygon' ? <>
      <div className="pcb-outline-vertices" role="group" aria-label={uiText('ui.outline_vertices')}>{tool.draft.vertices.map((v, i) => <button key={i} className={`pcb-mode-button ${tool.selectedVertex === i ? 'pcb-mode-button-active' : ''}`} disabled={tool.busy} aria-label={uiText('ui.vertex_0', i + 1)} aria-pressed={tool.selectedVertex === i} onClick={() => tool.setSelectedVertex(i)}>{i + 1}<small>{v.corner.kind === 'sharp' ? uiText('ui.sharp') : `${v.corner.kind === 'chamfer' ? 'C' : 'R'}${(v.corner.size / 10).toFixed(1)}`}</small></button>)}</div>
      {vertex ? <fieldset disabled={tool.busy} className="pcb-outline-corner"><legend>{uiText('ui.vertex_0', tool.selectedVertex + 1)}</legend>
        {tool.mode === 'polygon' ? <>{number(uiText('ui.vertex_x_mm'), vertex.point[0], v => tool.vertexPoint([v, vertex.point[1]]))}{number(uiText('ui.vertex_y_mm'), vertex.point[1], v => tool.vertexPoint([vertex.point[0], v]))}</> : null}
        <label className="pcb-setting-row">{uiText('ui.corner_style')}<select aria-label={uiText('ui.corner_style')} className="pcb-setting-input" value={vertex.corner.kind} onChange={e => setKind(e.target.value as OutlineCorner['kind'])}><option value="sharp">{uiText('ui.sharp_2')}</option><option value="chamfer">{uiText('ui.chamfer')}</option><option value="fillet">{uiText('ui.fillet')}</option></select></label>
        {vertex.corner.kind !== 'sharp' ? number(vertex.corner.kind === 'fillet' ? uiText('ui.fillet_radius_mm') : uiText('ui.chamfer_size_mm'), vertex.corner.size, v => tool.corner({ kind: vertex.corner.kind === 'sharp' ? 'chamfer' : vertex.corner.kind, size: v }), 0.1) : null}
        <button className="pcb-mode-button" onClick={() => tool.corner(vertex.corner, true)}>{uiText('ui.apply_to_all_corners')}</button>
        {tool.mode === 'polygon' ? <button className="pcb-mode-button" onClick={() => { if (tool.draft.kind === 'polygon') { tool.change({ ...tool.draft, vertices: tool.draft.vertices.filter((_, i) => i !== tool.selectedVertex) }); tool.setSelectedVertex(0); } }}>{uiText('ui.delete_vertex')}</button> : null}
      </fieldset> : null}
      {tool.drawing ? <button className="pcb-mode-button" disabled={tool.draft.vertices.length < 3} onClick={() => tool.setDrawing(false)}>{uiText('ui.close_polygon')}</button> : null}
    </> : null}
    {tool.error ? <p className="pcb-text-error" role="alert">{tool.error}</p> : null}
    {tool.review ? <div role="status" className="pcb-outline-review"><strong>{safe ? uiText('ui.no_drc_regression_ready_to_apply') : uiText('ui.adjust_outline')}</strong>{tool.review.preview.new_issues.slice(0, 6).map((i, index) => <p key={index}>{i.code}: {i.message}</p>)}</div> : null}
    {!tool.review && !tool.drawing ? <p className="pcb-layer-help">{uiText('ui.click_apply_outline_after_editing_values_use')}</p> : null}
    <div className="pcb-mode-row"><button className="pcb-mode-button" disabled={tool.busy || !tool.draftPath || tool.drawing} onClick={() => void tool.submit()}>{uiText('ui.preview_outline')}</button><button className="pcb-mode-button" disabled={tool.busy || !tool.draftPath || tool.drawing} onClick={() => void tool.submit(true)}>{uiText('ui.apply_outline')}</button></div>
  </section>;
}
