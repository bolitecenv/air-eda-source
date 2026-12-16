import { useLabel } from '../common/labels';
import { useText, useErrorText } from '../common/language';
import { useEffect, useState } from 'react';
import { Modal } from '../common/Modal';
import type { SchematicProjectDto } from './types';
import { unitSuffix, type SymbolUnitDefinition } from './symbolUnits';

type Preview = {base_revision:string; plan_hash:string; safe_to_apply:boolean; connectivity_preserved:boolean;
  board_unchanged:boolean; converted_net_count:number; library_component_id:string|null;
  views:Array<{key:string;reference:string;pin_count:number;placement:{x:number;y:number};width:number;height:number}>};
type Catalog = {reference:string; pins:Array<{number:string;name?:string}>; suggested_units:SymbolUnitDefinition[];
  placed_units:number[]|null; library_units:Array<{unit:number;label?:string;pins:Array<{number:string}>}>};
type Props = {projectId:string;moduleId:string;componentId:string;onFlush:()=>Promise<void>;
  onApplied:(project:SchematicProjectDto,preview:Preview)=>Promise<void>;onClose:()=>void};
export function SymbolUnitsModal(props:Props) {
  const labelText = useLabel();
  const uiText = useText();
  const describeError = useErrorText();
  const [catalog,setCatalog]=useState<Catalog|null>(null);
  const [units,setUnits]=useState<SymbolUnitDefinition[]>([]);
  const [pinDrafts,setPinDrafts]=useState<Record<string,string>>({});
  const [preview,setPreview]=useState<Preview|null>(null);
  const [error,setError]=useState('');const [busy,setBusy]=useState(true);
  const endpoint=`/api/v1/projects/${encodeURIComponent(props.projectId)}/schematic/symbol-units`;
  const identity={module_id:props.moduleId,component_id:props.componentId};
  useEffect(()=>{let live=true;void (async()=>{try {
    await props.onFlush();
    const response=await fetch(`${endpoint}?${new URLSearchParams(identity)}`);
    if(!response.ok)throw new Error(await response.text());
    const data=await response.json() as Catalog;
    if(live){setCatalog(data);setUnits(data.suggested_units);}
  }catch(e){if(live)setError(e instanceof Error ? e.message : String(e));}finally{if(live)setBusy(false);}})();return()=>{live=false;};},[]);
  function change(next:SymbolUnitDefinition[]){setPinDrafts({});setUnits(next);setPreview(null);setError('');}
  async function submit(apply:boolean){setBusy(true);setError('');try {
    await props.onFlush();
    const response=await fetch(`${endpoint}${apply?'':'/preview'}`,{method:'POST',headers:{'Content-Type':'application/json'},
      body:JSON.stringify({...identity,units,...(apply?{expected_revision:preview?.base_revision,expected_plan_hash:preview?.plan_hash}:{})})});
    if(!response.ok)throw new Error(await response.text());
    const data=await response.json();
    if(apply){await props.onApplied(data.project,data.preview);props.onClose();}else setPreview(data);
  }catch(e){setPreview(null);setError(e instanceof Error ? e.message : String(e));}finally{setBusy(false);}}
  return <Modal title={`ライブラリーユニット — ${catalog?.reference ?? ''}`} onClose={()=>{if(!busy)props.onClose();}} className="symbol-units-panel">
    <div className="overlay-content symbol-units-content">
      <p>{labelText('saveALibraryPartWith')}</p>
      <p>{labelText('connectedWiresWillBeReplaced')}</p>
      <div className="symbol-units-actions">
        <button disabled={busy||!catalog} onClick={()=>change(catalog!.suggested_units)}>{labelText('restoreSuggestedSplit')}</button>
        <button disabled={busy||units.length>=64} onClick={()=>change([...units,{id:`draft-${Date.now()}`,name:`Unit ${units.length+1}`,pins:[]}])}>{labelText('addUnit')}</button>
        <button disabled={busy||!catalog?.placed_units?.length} onClick={()=>change([])}>{labelText('mergeIntoOneSymbol')}</button>
      </div>
      {units.map((unit,index)=><fieldset key={unit.id} disabled={busy} className="symbol-unit-row">
        <legend>{catalog?.reference}{unitSuffix(index)} · {unit.pins.length} {labelText('pins')}</legend>
        <label>{labelText('unitName')}<input aria-label={`Unit ${index+1} name`} value={unit.name} onChange={e=>change(units.map((u,i)=>i===index?{...u,name:e.target.value}:u))}/></label>
        <label>{labelText('pinNumbersCommaOrSpace')}<textarea aria-label={`Unit ${index+1} pins`} rows={2} value={pinDrafts[unit.id] ?? unit.pins.join(', ')} onChange={e=>{setPinDrafts({...pinDrafts,[unit.id]:e.target.value});setUnits(units.map((u,i)=>i===index?{...u,pins:e.target.value.split(/[,\s]+/).filter(Boolean)}:u));setPreview(null);}}/></label>
        <button onClick={()=>change(units.filter((_,i)=>i!==index))}>{labelText('delete')}</button>
      </fieldset>)}
      {!units.length&&catalog?<p>{labelText('showAllPinsOnOne')}</p>:null}
      <details><summary>{labelText('originalPins')}{catalog?.pins.length ?? 0}）</summary><p className="symbol-unit-pin-list">{catalog?.pins.map(p=>`${p.number}: ${p.name ?? ''}`).join(' · ')}</p></details>
      {preview?<div role="status">{preview.safe_to_apply?labelText('uiConnectivityPreservedPCBUnchanged'):labelText('uiConnectivityCheckFailed')} · {preview.views.length} {labelText('units')} {preview.converted_net_count} {labelText('netsConvertedToLabels')}
        {preview.library_component_id?<p>{labelText('destinationLibrary')} <code>{preview.library_component_id}</code></p>:null}
        <ul>{preview.views.map(v=><li key={v.key}>{v.reference} — {v.pin_count} {labelText('pins')}</li>)}</ul></div>:null}
      {error?<p role="alert">{describeError(error)}</p>:null}
      <div className="symbol-units-actions"><button disabled={busy||!catalog} onClick={()=>void submit(false)}>{uiText('プレビュー', 'Preview')}</button>
        <button disabled={busy||!preview?.safe_to_apply} onClick={()=>void submit(true)}>{labelText('saveAndPlace')}</button></div>
    </div>
  </Modal>;
}
