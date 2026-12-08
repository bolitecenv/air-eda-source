import { useText } from '../common/language';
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
  const uiText = useText();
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
  }catch(e){if(live)setError(String(e));}finally{if(live)setBusy(false);}})();return()=>{live=false;};},[]);
  function change(next:SymbolUnitDefinition[]){setPinDrafts({});setUnits(next);setPreview(null);setError('');}
  async function submit(apply:boolean){setBusy(true);setError('');try {
    await props.onFlush();
    const response=await fetch(`${endpoint}${apply?'':'/preview'}`,{method:'POST',headers:{'Content-Type':'application/json'},
      body:JSON.stringify({...identity,units,...(apply?{expected_revision:preview?.base_revision,expected_plan_hash:preview?.plan_hash}:{})})});
    if(!response.ok)throw new Error(await response.text());
    const data=await response.json();
    if(apply){await props.onApplied(data.project,data.preview);props.onClose();}else setPreview(data);
  }catch(e){setPreview(null);setError(String(e));}finally{setBusy(false);}}
  return <Modal title={`ライブラリーユニット — ${catalog?.reference ?? ''}`} onClose={()=>{if(!busy)props.onClose();}} className="symbol-units-panel">
    <div className="overlay-content symbol-units-content">
      <p>ユニット名・ピンの所属・形状を持つライブラリー部品を保存します。回路図では同じ部品の各ユニットを個別に配置でき、BOM・PCBでは1部品のままです。</p>
      <p>接続済みの配線は、接続先すべてに同名ネットラベルを付けた表現へ変換します。</p>
      <div className="symbol-units-actions">
        <button disabled={busy||!catalog} onClick={()=>change(catalog!.suggested_units)}>分割案に戻す</button>
        <button disabled={busy||units.length>=64} onClick={()=>change([...units,{id:`draft-${Date.now()}`,name:`Unit ${units.length+1}`,pins:[]}])}>ユニット追加</button>
        <button disabled={busy||!catalog?.placed_units?.length} onClick={()=>change([])}>1つの表示にまとめる</button>
      </div>
      {units.map((unit,index)=><fieldset key={unit.id} disabled={busy} className="symbol-unit-row">
        <legend>{catalog?.reference}{unitSuffix(index)} · {unit.pins.length} pins</legend>
        <label>ユニット名<input aria-label={`Unit ${index+1} name`} value={unit.name} onChange={e=>change(units.map((u,i)=>i===index?{...u,name:e.target.value}:u))}/></label>
        <label>ピン番号（カンマ・空白区切り）<textarea aria-label={`Unit ${index+1} pins`} rows={2} value={pinDrafts[unit.id] ?? unit.pins.join(', ')} onChange={e=>{setPinDrafts({...pinDrafts,[unit.id]:e.target.value});setUnits(units.map((u,i)=>i===index?{...u,pins:e.target.value.split(/[,\s]+/).filter(Boolean)}:u));setPreview(null);}}/></label>
        <button onClick={()=>change(units.filter((_,i)=>i!==index))}>削除</button>
      </fieldset>)}
      {!units.length&&catalog?<p>全ピンを1つのシンボルとして表示します。ライブラリーの分割定義は保持されます。</p>:null}
      <details><summary>元のピン一覧（{catalog?.pins.length ?? 0}）</summary><p className="symbol-unit-pin-list">{catalog?.pins.map(p=>`${p.number}: ${p.name ?? ''}`).join(' · ')}</p></details>
      {preview?<div role="status">{preview.safe_to_apply?'接続を維持・PCB変更なし':'接続の検証に失敗しました'} · {preview.views.length} ユニット · {preview.converted_net_count} ネットをラベル化
        {preview.library_component_id?<p>保存するライブラリー: <code>{preview.library_component_id}</code></p>:null}
        <ul>{preview.views.map(v=><li key={v.key}>{v.reference} — {v.pin_count} pins</li>)}</ul></div>:null}
      {error?<p role="alert">{error}</p>:null}
      <div className="symbol-units-actions"><button disabled={busy||!catalog} onClick={()=>void submit(false)}>{uiText('プレビュー', 'Preview')}</button>
        <button disabled={busy||!preview?.safe_to_apply} onClick={()=>void submit(true)}>保存して配置</button></div>
    </div>
  </Modal>;
}
