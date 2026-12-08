import { useText } from '../../common/language';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { WorkspaceIcon } from '../../project/WorkspaceIcon';
import { layerColor } from '../pcbHelpers';
import { layerLabel, type PcbLayerId } from '../types';
import '../pcb-inspector.css';

type Section = 'layers' | 'display' | 'edit';

type Props = {
  contextKey: string;
  activeTool: string;
  activeLayer: PcbLayerId;
  layerIds: PcbLayerId[];
  onSelectLayer: (layer: PcbLayerId) => void;
  layers: ReactNode;
  display: ReactNode;
  edit: ReactNode;
};

export function PcbInspector(props: Props) {
  const uiText = useText();
  const sections: Array<{ id: Section; label: string }> = [
    { id: 'layers', label: uiText('レイヤ', 'Layers') }, { id: 'display', label: uiText('表示', 'Display') },
    { id: 'edit', label: uiText('編集', 'Edit') },
  ];
  const [open, setOpen] = useState(() => !window.matchMedia('(max-width: 720px)').matches);
  const [section, setSection] = useState<Section>('layers');
  const toggleRef = useRef<HTMLButtonElement>(null);
  const previousOpen = useRef(open);
  useEffect(() => {
    if (!open && previousOpen.current) toggleRef.current?.focus();
    previousOpen.current = open;
  }, [open]);
  // Selecting a new tool brings its controls forward; changing a draft field
  // does not steal the user's chosen tab or reset an input.
  useEffect(() => {
    if (props.contextKey) {
      setSection('edit');
      if (props.activeTool !== 'move') setOpen(true);
    } else {
      setSection(current => current === 'edit' ? 'layers' : current);
    }
  }, [props.contextKey, props.activeTool]);

  return <>
    <button ref={toggleRef} type="button" className="pcb-inspector-reopen project-light" hidden={open}
      aria-label={uiText('PCBパネルを開く', 'Open PCB panel')} aria-expanded={open} aria-controls="pcb-inspector"
      onClick={() => setOpen(true)}><WorkspaceIcon name="list" size={16} /><span>{uiText('パネル', 'Panel')}</span></button>
    <aside id="pcb-inspector" className="pcb-right-nav pcb-inspector project-light" aria-label={uiText('PCBパネル', 'PCB panel')} hidden={!open}>
      <header className="pcb-inspector-heading"><h3>{uiText('基板パネル', 'Board panel')}</h3><button type="button" aria-label={uiText('PCBパネルを閉じる', 'Close PCB panel')} title={uiText('PCBパネルを閉じる', 'Close PCB panel')} onClick={() => setOpen(false)}>×</button></header>
      <div className="pcb-inspector-tabs" role="tablist" aria-label={uiText('PCBパネルの項目', 'PCB panel tabs')}>
        {sections.map(({ id, label }, index) => <button key={id} type="button" role="tab" className="pcb-inspector-tab"
          id={`pcb-inspector-tab-${id}`} aria-selected={section === id} aria-controls={`pcb-inspector-${id}`}
          tabIndex={section === id ? 0 : -1} onClick={() => setSection(id)}
          onKeyDown={event => {
            const next = event.key === 'ArrowRight' ? (index + 1) % sections.length
              : event.key === 'ArrowLeft' ? (index + sections.length - 1) % sections.length
              : event.key === 'Home' ? 0 : event.key === 'End' ? sections.length - 1 : null;
            if (next === null) return;
            event.preventDefault();
            setSection(sections[next].id);
            document.getElementById(`pcb-inspector-tab-${sections[next].id}`)?.focus();
          }}>{label}</button>)}
      </div>
      <label className="pcb-inspector-active-layer"><span>{uiText('作業レイヤー', 'Active layer')}</span><i aria-hidden="true" style={{ background: layerColor(props.activeLayer) }} />
        <select aria-label={uiText('作業レイヤー', 'Active layer')} value={props.activeLayer} onChange={event => props.onSelectLayer(event.target.value as PcbLayerId)}>
          {props.layerIds.map(id => <option key={id} value={id}>{layerLabel(id)}</option>)}
        </select>
      </label>
      {sections.map(({ id }) => <div key={id} className="pcb-inspector-content" id={`pcb-inspector-${id}`} role="tabpanel" aria-labelledby={`pcb-inspector-tab-${id}`} hidden={section !== id}>
        {props[id]}
      </div>)}
    </aside>
  </>;
}
