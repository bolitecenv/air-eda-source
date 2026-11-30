import { useRef, useState } from 'react';
import { apiError } from './common/projectTransfer';

export type CadImportReport = {
  source_settings?: { status:string; board_thickness_mm?:number; copper_layers?:string[]; applied_rules?:Record<string,number>; net_classes?:Array<{name:string;definition:string}>; unapplied_settings?:string[]; setup_definition?:string; stackup_definition?:string|null };
  format: string;
  source_version: string;
  source_sha256: string;
  source_counts: Record<string, number>;
  findings: Array<{ code: string; count: number; message: string; blocks_fabrication: boolean }>;
  omitted_footprint_copper?: Array<{
    id: string; refdes: string; value: string; source_layer: string; source_kind: string; retained_on_board?: boolean;
    source_item_sexpr: string; source_footprint_sexpr: string;
    source_line_mm?: { start: [number, number]; end: [number, number]; width: number };
  }>;
};

const settingNames: Record<string,string> = { 'board.soldermask_expansion':'マスク拡張', default_pour_clearance:'ゾーン間隔', default_track_width:'既定配線幅', default_via_diameter:'既定ビア径', default_via_drill:'既定ビア穴径', min_clearance:'最小銅箔間隔', min_track_width:'最小配線幅', min_via_diameter:'最小ビア径', min_via_drill:'最小ビア穴径' };

function findingLabel(code: string): string | null {
  const fields = code.split(':');
  const layers: Record<string, string> = { 'F.SilkS': '表面シルク', 'B.SilkS': '裏面シルク', 'F.Mask': '表面マスク', 'B.Mask': '裏面マスク', 'Cmts.User': 'コメント層' };
  if (fields[0] === 'FOOTPRINT_TEXT_NOT_IMPORTED') return `${layers[fields[1]] ?? fields[1]}の部品文字`;
  if (fields[0] === 'GRAPHIC_NOT_IMPORTED') return `${layers[fields[2]] ?? fields[2]}の${fields[1] === 'gr_text' ? '文字' : '図形'}`;
  return null;
}

export function ImportReport({ report, artwork, projectId, onUpdated, zoneSettings }: { report: CadImportReport; artwork?: { texts: number; maskGraphics: number; zones: number; holes: number }; projectId?: string; onUpdated?: () => Promise<void>; zoneSettings?: Array<{id:string;net:string;layer:string;priority:number;connection:string;gap:number;spoke:number;minimum:number}> }) {
  const blocked = report.findings.some((finding) => finding.blocks_fabrication);
  const upload = useRef<HTMLInputElement>(null);
  const [busy,setBusy]=useState(false);
  const [status,setStatus]=useState('');
  async function refresh(file: File) {
    if (!projectId) return;
    setBusy(true); setStatus('元の基板データを確認しています…');
    try {
      if (file.size > 64*1024*1024) throw new Error('取り込みファイルは64 MiB以下にしてください。');
      const metaResponse=await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/versions`);
      if (!metaResponse.ok) throw await apiError(metaResponse);
      const meta=await metaResponse.json() as {current_hash:string};
      const response=await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/import/kicad/refresh?expected_hash=${encodeURIComponent(meta.current_hash)}`, {method:'POST',headers:{'Content-Type':'application/octet-stream'},body:file});
      if (!response.ok) throw await apiError(response);
      const result=await response.json() as {version:number};
      await onUpdated?.();
      setStatus(`取り込みを更新しました（保存版 v${result.version}）。`);
    } catch(error) {setStatus(error instanceof Error ? error.message : String(error));}
    finally {setBusy(false);if(upload.current) upload.current.value='';}
  }
  return <section className="panel" aria-labelledby="import-report-title">
    <h2 id="import-report-title">インポート結果</h2>
    <p>{report.format} · ファイル形式 {report.source_version}</p>
    {artwork ? <p>取り込み済み: 文字 {artwork.texts}件（非表示を含む） · マスク図形 {artwork.maskGraphics}件 · ゾーン銅箔 {artwork.zones}件・穴 {artwork.holes}個</p> : null}
    {projectId ? <div>
      <input ref={upload} type="file" accept=".kicad_pcb" aria-label="元のKiCad基板" hidden onChange={(event)=>{const file=event.target.files?.[0];if(file) void refresh(file);}} />
      <button type="button" disabled={busy} onClick={()=>upload.current?.click()}>{busy ? '更新中…' : '元のKiCad基板から取り込みを更新'}</button>
      <p>同じ元ファイルで追加対応を反映します。部品・配線の編集がある場合は更新を中止し、保存版を保持します。</p>
      {status ? <p role="status">{status}</p> : null}
    </div> : null}
    <p>{blocked ? '未対応の製造データがあるため、製造用Gerber出力を保留しています。' : '取り込み時の確認事項'}</p>
    <ul>{report.findings.map((finding) => <li key={finding.code}>
      {findingLabel(finding.code) ? <strong>{findingLabel(finding.code)}: </strong> : null}{finding.message}（{finding.count}件）{finding.blocks_fabrication ? ' — 要対応' : ''}
    </li>)}</ul>
    {report.omitted_footprint_copper?.length ? <details>
      <summary>部品内銅箔の元形状（{report.omitted_footprint_copper.length}件）</summary>
      <p>元ファイルから保存した証跡です。各項目の保持状態を確認してください。ネット間接続の承認は未完了です。座標は元基板のmm単位で、部品移動後の位置は表しません。</p>
      {report.omitted_footprint_copper.map((item) => <details key={item.id}>
        <summary>{item.refdes} · {item.value} · {item.source_layer}</summary>
        <p>{item.retained_on_board ? '基板に銅箔形状を保持しています。ネット未割当のため、製造出力は保留しています。' : '基板には未取り込みです。元定義のみ保持しています。'}</p>
        {item.source_line_mm ? <p>始点 ({item.source_line_mm.start.map(v => v.toFixed(6)).join(', ')}) → 終点 ({item.source_line_mm.end.map(v => v.toFixed(6)).join(', ')}) mm · 線幅 {item.source_line_mm.width.toFixed(6)} mm</p> : <p>この図形の座標は以下の元定義で確認してください。</p>}
        <pre style={{whiteSpace:'pre-wrap',overflowWrap:'anywhere'}}>{item.source_item_sexpr}</pre>
        <details><summary>パッド・ネットを含む元フットプリント定義</summary><pre style={{whiteSpace:'pre-wrap',overflowWrap:'anywhere'}}>{item.source_footprint_sexpr}</pre></details>
      </details>)}
    </details> : null}
    {zoneSettings?.length ? <details>
      <summary>KiCadゾーン設定（{zoneSettings.length}件）</summary>
      <p>保存済み銅箔に反映された元の設定です。銅箔に関わる編集後はKiCadで再充填して再取り込みしてください。</p>
      <table><thead><tr><th>ネット</th><th>層</th><th>優先度</th><th>接続</th><th>サーマル間隔 mm</th><th>スポーク幅 mm</th><th>最小幅 mm</th></tr></thead><tbody>
        {zoneSettings.map((zone)=><tr key={zone.id}><td>{zone.net}</td><td>{zone.layer}</td><td>{zone.priority}</td><td>{zone.connection==='solid'?'直接':zone.connection==='thermal'?'サーマル':zone.connection}</td><td>{zone.gap/10}</td><td>{zone.spoke/10}</td><td>{zone.minimum/10}</td></tr>)}
      </tbody></table>
    </details> : null}
    {report.source_settings ? <details>
      <summary>元基板の設計設定</summary>
      <p>基板厚 {report.source_settings.board_thickness_mm ?? '未記載'} mm · 層順 {report.source_settings.copper_layers?.join(' → ') ?? '未記載'}</p>
      <p>明示された設定のみ反映しています。ネットクラスの個別条件・外部プロジェクトルール・物理スタックアップは製造前の確認が必要です。</p>
      <table style={{borderSpacing:'12px 6px',textAlign:'left'}}><thead><tr><th>反映した項目</th><th>値 mm</th></tr></thead><tbody>{Object.entries(report.source_settings.applied_rules ?? {}).map(([name,value])=><tr key={name}><td>{settingNames[name] ?? name}</td><td>{value/10}</td></tr>)}</tbody></table>
      {report.source_settings.net_classes?.map((c)=><details key={c.name}><summary>ネットクラス: {c.name}（保存済み・個別条件は未適用）</summary><pre style={{whiteSpace:'pre-wrap'}}>{c.definition}</pre></details>)}
      <details><summary>元の設定定義</summary><pre style={{whiteSpace:'pre-wrap'}}>{report.source_settings.setup_definition}</pre>{report.source_settings.stackup_definition ? <pre style={{whiteSpace:'pre-wrap'}}>{report.source_settings.stackup_definition}</pre> : <p>物理スタックアップの定義は基板ファイルにありません。</p>}</details>
    </details> : null}
    <details>
      <summary>元データの内訳と識別情報</summary>
      <p>SHA-256: <code style={{ overflowWrap: 'anywhere' }}>{report.source_sha256}</code></p>
      <table><thead><tr><th>項目</th><th>件数</th></tr></thead><tbody>
        {Object.entries(report.source_counts).map(([kind, count]) => <tr key={kind}><td>{kind}</td><td>{count}</td></tr>)}
      </tbody></table>
    </details>
  </section>;
}
