import { useEffect, useRef, useState, type ReactNode } from 'react';
import { WorkspaceIcon } from '../../project/WorkspaceIcon';
import { layerColor } from '../pcbHelpers';
import { layerLabel, type PcbLayerId } from '../types';
import '../pcb-inspector.css';

type Section = 'layers' | 'display' | 'edit';
const sections: Array<{ id: Section; label: string }> = [
  { id: 'layers', label: 'レイヤ' }, { id: 'display', label: '表示' },
  { id: 'edit', label: '編集' },
];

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
      aria-label="PCBパネルを開く" aria-expanded={open} aria-controls="pcb-inspector"
      onClick={() => setOpen(true)}><WorkspaceIcon name="list" size={16} /><span>パネル</span></button>
    <aside id="pcb-inspector" className="pcb-right-nav pcb-inspector project-light" aria-label="PCBパネル" hidden={!open}>
      <header className="pcb-inspector-heading"><h3>基板パネル</h3><button type="button" aria-label="PCBパネルを閉じる" title="PCBパネルを閉じる" onClick={() => setOpen(false)}>×</button></header>
      <div className="pcb-inspector-tabs" role="tablist" aria-label="PCBパネルの項目">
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
      <label className="pcb-inspector-active-layer"><span>作業レイヤー</span><i aria-hidden="true" style={{ background: layerColor(props.activeLayer) }} />
        <select aria-label="作業レイヤー" value={props.activeLayer} onChange={event => props.onSelectLayer(event.target.value as PcbLayerId)}>
          {props.layerIds.map(id => <option key={id} value={id}>{layerLabel(id)}</option>)}
        </select>
      </label>
      {sections.map(({ id }) => <div key={id} className="pcb-inspector-content" id={`pcb-inspector-${id}`} role="tabpanel" aria-labelledby={`pcb-inspector-tab-${id}`} hidden={section !== id}>
        {props[id]}
      </div>)}
    </aside>
  </>;
}
