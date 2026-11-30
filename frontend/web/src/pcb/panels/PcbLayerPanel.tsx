import { useEffect, useState } from 'react';
import { layerColor } from '../pcbHelpers';
import { layerGroup, layerLongLabel, type PcbLayerGroup, type PcbLayerId } from '../types';

type Props = {
  layers: Array<{ id: PcbLayerId; label: string; visible: boolean }>;
  activeLayer: PcbLayerId;
  onSelect: (layer: PcbLayerId) => void;
  onToggle: (layer: PcbLayerId) => void;
};

export function PcbLayerPanel({ layers, activeLayer, onSelect, onToggle }: Props) {
  const [group, setGroup] = useState<PcbLayerGroup>(() => layerGroup(activeLayer));
  useEffect(() => setGroup(layerGroup(activeLayer)), [activeLayer]);
  return <>
    <p className="pcb-inspector-hint">レイヤー名で作業対象を切り替え、目のボタンで表示を切り替えます。</p>
    <div className="pcb-layer-groups" role="group" aria-label="Layer groups">
      {([['copper', 'Copper'], ['silk', 'Silk'], ['board', 'Board']] as const).map(([id, label]) => <button type="button" key={id} aria-pressed={group === id} onClick={() => setGroup(id)}>{label}</button>)}
    </div>
    <div className="pcb-inspector-layer-list">{layers.filter(layer => layerGroup(layer.id) === group).map(layer => <div key={layer.id} className={`pcb-inspector-layer-row ${activeLayer === layer.id ? 'is-active' : ''}`}>
      <button className="pcb-inspector-layer-select" type="button" aria-pressed={activeLayer === layer.id} aria-label={`${layer.label} を作業レイヤーにする`} title={layerLongLabel(layer.id)} onClick={() => onSelect(layer.id)}>
        <i aria-hidden="true" style={{ background: layerColor(layer.id) }} /><span>{layer.label}</span>{activeLayer === layer.id ? <small>作業中</small> : null}
      </button>
      <button className="pcb-inspector-layer-eye" type="button" aria-label={`${layer.label} の表示`} aria-pressed={layer.visible} title={`${layer.label} を${layer.visible ? '非表示' : '表示'}にする`} onClick={() => onToggle(layer.id)}>
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true"><path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7S2 12 2 12Z" /><circle cx="12" cy="12" r="3" />{!layer.visible ? <path d="m3 3 18 18" /> : null}</svg>
      </button>
    </div>)}</div>
  </>;
}
