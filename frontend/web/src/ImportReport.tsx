import { useText, useErrorText } from './common/language';
import { useLabel } from './common/labels';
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

const settingNames = (labelText: ReturnType<typeof useLabel>): Record<string,string> => ({ 'board.soldermask_expansion':labelText('uiMaskExpansion'), default_pour_clearance:labelText('uiZoneClearance'), default_track_width:labelText('uiDefaultTrackWidth'), default_via_diameter:labelText('uiDefaultViaDiameter'), default_via_drill:labelText('uiDefaultViaDrill'), min_clearance:labelText('uiMinimumCopperClearance'), min_track_width:labelText('uiMinimumTrackWidth'), min_via_diameter:labelText('uiMinimumViaDiameter'), min_via_drill:labelText('uiMinimumViaDrill') });

function findingLabel(code: string, t: ReturnType<typeof useText>): string | null {
  const fields = code.split(':');
  if (fields[0] === 'FOOTPRINT_TEXT_NOT_IMPORTED' && t('ja','en') === 'en') return 'Footprint text on ' + fields[1];
  if (fields[0] === 'GRAPHIC_NOT_IMPORTED' && t('ja','en') === 'en') return (fields[1] === 'gr_text' ? 'Text on ' : 'Graphic on ') + fields[2];
  const layers: Record<string, string> = { 'F.SilkS': '表面シルク', 'B.SilkS': '裏面シルク', 'F.Mask': '表面マスク', 'B.Mask': '裏面マスク', 'Cmts.User': 'コメント層' };
  if (fields[0] === 'FOOTPRINT_TEXT_NOT_IMPORTED') return `${layers[fields[1]] ?? fields[1]}の部品文字`;
  if (fields[0] === 'GRAPHIC_NOT_IMPORTED') return `${layers[fields[2]] ?? fields[2]}の${fields[1] === 'gr_text' ? '文字' : '図形'}`;
  return null;
}

export function ImportReport({ report, artwork, projectId, onUpdated, zoneSettings }: { report: CadImportReport; artwork?: { texts: number; maskGraphics: number; zones: number; holes: number }; projectId?: string; onUpdated?: () => Promise<void>; zoneSettings?: Array<{id:string;net:string;layer:string;priority:number;connection:string;gap:number;spoke:number;minimum:number}> }) {
  const labelText = useLabel();
  const t = useText();
  const describeError = useErrorText();
  const blocked = report.findings.some((finding) => finding.blocks_fabrication);
  const upload = useRef<HTMLInputElement>(null);
  const [busy,setBusy]=useState(false);
  const [status,setStatus]=useState('');
  async function refresh(file: File) {
    if (!projectId) return;
    setBusy(true); setStatus(labelText('uiCheckingTheSourceBoard'));
    try {
      if (file.size > 64*1024*1024) throw new Error('取り込みファイルは64 MiB以下にしてください。');
      const metaResponse=await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/versions`);
      if (!metaResponse.ok) throw await apiError(metaResponse);
      const meta=await metaResponse.json() as {current_hash:string};
      const response=await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/import/kicad/refresh?expected_hash=${encodeURIComponent(meta.current_hash)}`, {method:'POST',headers:{'Content-Type':'application/octet-stream'},body:file});
      if (!response.ok) throw await apiError(response);
      const result=await response.json() as {version:number};
      await onUpdated?.();
      setStatus(t(`取り込みを更新しました（保存版 v${result.version}）。`, `Import updated (saved version v${result.version}).`));
    } catch(error) {setStatus(error instanceof Error ? error.message : String(error));}
    finally {setBusy(false);if(upload.current) upload.current.value='';}
  }
  return <section className="panel" aria-labelledby="import-report-title">
    <h2 id="import-report-title">{labelText('importResults')}</h2>
    <p>{report.format} {labelText('fileFormat')} {report.source_version}</p>
    {artwork ? <p>{labelText('importedText')} {artwork.texts}{labelText('includingHidden')} {artwork.maskGraphics}{labelText('fillCount')} {artwork.zones}{labelText('holeCount')} {artwork.holes}{t('個','')}</p> : null}
    {projectId ? <div>
      <input ref={upload} type="file" accept=".kicad_pcb" aria-label={labelText('originalKiCadBoard')} hidden onChange={(event)=>{const file=event.target.files?.[0];if(file) void refresh(file);}} />
      <button type="button" disabled={busy} onClick={()=>upload.current?.click()}>{busy ? labelText('uiUpdating') : labelText('uiUpdateFromOriginalKiCadBoard')}</button>
      <p>{labelText('reimportTheSameSourceFile')}</p>
      {status ? <p role="status">{describeError(status)}</p> : null}
    </div> : null}
    <p>{blocked ? labelText('uiUnsupportedFabricationDataPreventsManufacturingGerber') : labelText('uiImportFindings')}</p>
    <ul>{report.findings.map((finding) => <li key={finding.code}>
      {findingLabel(finding.code, t) ? <strong>{findingLabel(finding.code, t)}: </strong> : null}{describeError(finding.message)}{t('（',' (')}{finding.count}{labelText('endCount')}{finding.blocks_fabrication ? labelText('uiActionRequired') : ''}
    </li>)}</ul>
    {report.omitted_footprint_copper?.length ? <details>
      <summary>{labelText('originalCopperInFootprints')}{report.omitted_footprint_copper.length}{labelText('endCount')}</summary>
      <p>{labelText('theseRecordsComeFromThe')}</p>
      {report.omitted_footprint_copper.map((item) => <details key={item.id}>
        <summary>{item.refdes} · {item.value} · {item.source_layer}</summary>
        <p>{item.retained_on_board ? labelText('uiCopperGeometryWasPreservedAssignIts') : labelText('uiOnlyTheOriginalDefinitionWasPreserved')}</p>
        {item.source_line_mm ? <p>{labelText('start')}{item.source_line_mm.start.map(v => v.toFixed(6)).join(', ')}{labelText('end')}{item.source_line_mm.end.map(v => v.toFixed(6)).join(', ')}{labelText('mmWidth')} {item.source_line_mm.width.toFixed(6)} mm</p> : <p>{labelText('seeTheOriginalDefinitionBelow')}</p>}
        <pre style={{whiteSpace:'pre-wrap',overflowWrap:'anywhere'}}>{item.source_item_sexpr}</pre>
        <details><summary>{labelText('originalFootprintDefinitionIncludingPads')}</summary><pre style={{whiteSpace:'pre-wrap',overflowWrap:'anywhere'}}>{item.source_footprint_sexpr}</pre></details>
      </details>)}
    </details> : null}
    {zoneSettings?.length ? <details>
      <summary>{labelText('kiCadZoneSettings')}{zoneSettings.length}{labelText('endCount')}</summary>
      <p>{labelText('theSavedFillUsesThese')}</p>
      <table><thead><tr><th>{labelText('net')}</th><th>{labelText('layer')}</th><th>{labelText('priority')}</th><th>{labelText('connection')}</th><th>{labelText('thermalGapMm')}</th><th>{labelText('spokeWidthMm')}</th><th>{labelText('minWidthMm')}</th></tr></thead><tbody>
        {zoneSettings.map((zone)=><tr key={zone.id}><td>{zone.net}</td><td>{zone.layer}</td><td>{zone.priority}</td><td>{zone.connection==='solid'?labelText('uiSolid'):zone.connection==='thermal'?labelText('uiThermal'):zone.connection}</td><td>{zone.gap/10}</td><td>{zone.spoke/10}</td><td>{zone.minimum/10}</td></tr>)}
      </tbody></table>
    </details> : null}
    {report.source_settings ? <details>
      <summary>{labelText('sourceBoardSettings')}</summary>
      <p>{labelText('thickness')} {report.source_settings.board_thickness_mm ?? labelText('uiNotSpecified')} {labelText('mmLayerOrder')} {report.source_settings.copper_layers?.join(' → ') ?? labelText('uiNotSpecified')}</p>
      <p>{labelText('onlyExplicitSettingsWereApplied')}</p>
      <table style={{borderSpacing:'12px 6px',textAlign:'left'}}><thead><tr><th>{labelText('appliedSettings')}</th><th>{labelText('valueMm')}</th></tr></thead><tbody>{Object.entries(report.source_settings.applied_rules ?? {}).map(([name,value])=><tr key={name}><td>{settingNames(labelText)[name] ?? name}</td><td>{value/10}</td></tr>)}</tbody></table>
      {report.source_settings.net_classes?.map((c)=><details key={c.name}><summary>{labelText('netClasses')} {c.name}{labelText('savedOverridesNotApplied')}</summary><pre style={{whiteSpace:'pre-wrap'}}>{c.definition}</pre></details>)}
      <details><summary>{labelText('originalSettings')}</summary><pre style={{whiteSpace:'pre-wrap'}}>{report.source_settings.setup_definition}</pre>{report.source_settings.stackup_definition ? <pre style={{whiteSpace:'pre-wrap'}}>{report.source_settings.stackup_definition}</pre> : <p>{labelText('theBoardFileHasNo')}</p>}</details>
    </details> : null}
    <details>
      <summary>{labelText('sourceDataAndIdentifiers')}</summary>
      <p>SHA-256: <code style={{ overflowWrap: 'anywhere' }}>{report.source_sha256}</code></p>
      <table><thead><tr><th>{labelText('item')}</th><th>{labelText('count')}</th></tr></thead><tbody>
        {Object.entries(report.source_counts).map(([kind, count]) => <tr key={kind}><td>{kind}</td><td>{count}</td></tr>)}
      </tbody></table>
    </details>
  </section>;
}
