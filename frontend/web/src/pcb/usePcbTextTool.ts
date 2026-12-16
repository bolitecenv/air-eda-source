import { useText } from '../common/language';
import { useEffect, useState } from 'react';
import type { BoardTextDto } from './boardSync';
import type { PcbLayerId, PcbSelected, PcbTool } from './types';
import { isEditableText, TEXT_LAYERS, textLayerId, textServerLayer, translateText } from './rendering/pcbText';

export type PcbTextSettings = { text: string; height: number; thickness: number; rotation: number; mirrored: boolean };

/** The preview is the same portable geometry we commit and export. */
export function usePcbTextTool({projectId, activeTool, setActiveTool, activeLayer, setActiveLayer, texts, selected, setTexts, selectOnly, markDirty, showLayer}: {
  projectId: string; activeTool: PcbTool; setActiveTool: (tool:PcbTool)=>void;
  activeLayer:PcbLayerId; setActiveLayer:(layer:PcbLayerId)=>void; texts:BoardTextDto[]; selected:PcbSelected;
  setTexts:React.Dispatch<React.SetStateAction<BoardTextDto[]>>; selectOnly:(item:Exclude<PcbSelected,null>)=>void;
  markDirty:()=>void; showLayer:(layer:PcbLayerId)=>void;
}) {
  const uiText = useText();
  const editingText = selected?.kind === 'text' ? texts.find((t)=>t.id===selected.id && isEditableText(t)) : undefined;
  const [settings,setSettings] = useState<PcbTextSettings>({text:'Text',height:10,thickness:1.5,rotation:0,mirrored:false});
  const [geometry,setGeometry] = useState<BoardTextDto|null>(null);
  const [busy,setBusy] = useState(false);
  const [error,setError] = useState('');
  const editingId = editingText?.id;
  const enabled = activeTool === 'text' || (activeTool === 'move' && !!editingText);
  useEffect(() => {
    if (enabled && !TEXT_LAYERS.includes(activeLayer)) setActiveLayer(editingText ? textLayerId(editingText.layer) : 'silkscreen');
  },[enabled,activeLayer,editingText,setActiveLayer]);
  useEffect(() => {
    if (!editingText) return;
    setSettings({text:editingText.text,height:editingText.size[1],thickness:editingText.thickness,rotation:editingText.rotation,mirrored:editingText.mirrored});
    setActiveLayer(textLayerId(editingText.layer));
    // Selection starts an editing session. Pointer movement does not reset inputs.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  },[editingId]);
  useEffect(() => {
    setGeometry(null); setError('');
    if (!enabled) { setBusy(false); return; }
    if (!settings.text.trim()) { setBusy(false); setError(uiText('テキストを入力してください。', 'Enter text.')); return; }
    if (settings.text.length>512 || settings.height<2 || settings.height>200 || settings.thickness<0.5 || settings.thickness>20 || settings.thickness>settings.height/2 || !Number.isFinite(settings.rotation)) {
      setBusy(false); setError(uiText('文字高は0.2〜20 mm、線幅は0.05〜2 mmかつ文字高の半分以下にしてください。', 'Set text height to 0.2–20 mm and line width to 0.05–2 mm, up to half the text height.')); return;
    }
    const abort = new AbortController();
    setBusy(true);
    const timer = window.setTimeout(async () => {
      try {
        const response = await fetch(`/api/v1/projects/${projectId}/board/text-geometry`, {
          method:'POST',headers:{'Content-Type':'application/json'},signal:abort.signal,
          body:JSON.stringify({text:settings.text,size:settings.height,thickness:settings.thickness,rotation:settings.rotation,mirrored:settings.mirrored}),
        });
        const result = await response.json();
        if (!response.ok) throw new Error(result.error || '文字形状を生成できませんでした。');
        if (!abort.signal.aborted) setGeometry(result as BoardTextDto);
      } catch(error) { if(!abort.signal.aborted) setError((error as Error).message); }
      finally { if(!abort.signal.aborted) setBusy(false); }
    },250);
    return () => { window.clearTimeout(timer); abort.abort(); };
  },[projectId,enabled,settings,uiText]);

  const changeLayer = (layer:PcbLayerId) => {
    setActiveLayer(layer); showLayer(layer);
    setSettings((s)=>({...s,mirrored:layer==='silkscreen_back' || layer==='back_fab'}));
  };
  const at = (x:number,y:number) => geometry && TEXT_LAYERS.includes(activeLayer)
    ? {...translateText(geometry,x,y),layer:textServerLayer(activeLayer)} : null;
  const place = (x:number,y:number) => {
    const draft=at(x,y); if(!draft || busy) return;
    const text={...draft,id:`pcb-text-${crypto.randomUUID()}`};
    markDirty(); setTexts((all)=>[...all,text]); showLayer(activeLayer);
    selectOnly({kind:'text',id:text.id}); setActiveTool('move');
  };
  const applyEdit = () => {
    if(!editingText || busy) return;
    const draft=at(...editingText.position); if(!draft) return;
    markDirty(); setTexts((all)=>all.map((t)=>t.id===editingText.id ? {...draft,id:t.id} : t)); showLayer(activeLayer);
  };
  return {settings,setSettings,busy,error,geometry,editingText,enabled,changeLayer,at,place,applyEdit};
}
