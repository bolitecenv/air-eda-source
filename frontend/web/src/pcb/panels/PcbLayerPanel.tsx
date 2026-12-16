import { useLabel } from '../../common/labels';
import { useText } from '../../common/language';
import { useEffect, useState } from 'react';
import { layerColor } from '../pcbHelpers';
import { layerGroup, layerLongLabel, type PcbLayerGroup, type PcbLayerId } from '../types';

type Props = {
  layers: Array<{ id: PcbLayerId; label: string; visible: boolean }>;
  activeLayer: PcbLayerId;
  focus: PcbLayerId | null;
  onFocusLayer: (id: PcbLayerId | null) => void;
  onSelect: (layer: PcbLayerId) => void;
  onToggle: (layer: PcbLayerId) => void;
};

export function PcbLayerPanel({ layers, activeLayer, onSelect, onToggle, focus, onFocusLayer }: Props) {
  const labelText = useLabel();
  const uiText = useText();
  const [group, setGroup] = useState<PcbLayerGroup>(() => layerGroup(activeLayer));
  useEffect(() => setGroup(layerGroup(activeLayer)), [activeLayer]);
  return <>
    <div className="pcb-layer-groups" role="group" aria-label={labelText('layerGroups')}>
      {([['copper', 'Copper'], ['silk', 'Silk'], ['board', 'Board']] as const).map(([id, label]) => <button type="button" key={id} aria-pressed={group === id} onClick={() => setGroup(id)}>{label}</button>)}
    </div>
    <div className="pcb-layer-focus">
      <span>{uiText('強調表示', 'Highlight')}{focus && <strong> · {layers.find(l => l.id === focus)?.label}</strong>}</span>
      <label><input type="radio" name="pcb-layer-focus" checked={focus === null} onChange={() => onFocusLayer(null)} />{uiText('なし', 'None')}</label>
    </div>
    <div className="pcb-inspector-layer-list">{layers.filter(layer => layerGroup(layer.id) === group).map(layer => <div key={layer.id} className={`pcb-inspector-layer-row ${activeLayer === layer.id ? 'is-active' : ''}`}>
      <label className="pcb-layer-focus-choice" title={uiText(`${layer.label} 以外を薄く表示`, `Dim all layers except ${layer.label}`)}>
        <input type="radio" name="pcb-layer-focus" aria-label={uiText(`${layer.label} を強調`, `Highlight ${layer.label}`)}
          checked={focus === layer.id} onChange={() => { if (!layer.visible) onToggle(layer.id); onFocusLayer(layer.id); }} />
      </label>
      <button className="pcb-inspector-layer-select" type="button" aria-pressed={activeLayer === layer.id} aria-label={uiText(`${layer.label} を作業レイヤーにする`, `Set ${layer.label} as active layer`)} title={layerLongLabel(layer.id)} onClick={() => onSelect(layer.id)}>
        <i aria-hidden="true" style={{ background: layerColor(layer.id) }} /><span>{layer.label}</span>{activeLayer === layer.id ? <small>{uiText('作業中', 'Active')}</small> : null}
      </button>
      <button className="pcb-inspector-layer-eye" type="button" aria-label={uiText(`${layer.label} の表示`, `Show ${layer.label}`)} aria-pressed={layer.visible} title={uiText(`${layer.label} を${layer.visible ? '非表示' : '表示'}にする`, `${layer.visible ? 'Hide' : 'Show'} ${layer.label}`)} onClick={() => { if (focus === layer.id) onFocusLayer(null); onToggle(layer.id); }}>
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true"><path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7S2 12 2 12Z" /><circle cx="12" cy="12" r="3" />{!layer.visible ? <path d="m3 3 18 18" /> : null}</svg>
      </button>
    </div>)}</div>
  </>;
}
