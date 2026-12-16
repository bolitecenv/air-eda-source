import { localText } from '../common/catalog';
import type { Language } from '../common/language';
import type { PcbLayerId, PcbVia } from './types';

/// How a via is shown, KiCad-style: through vias, blind/buried vias and
/// microvias each have their own colour and visibility, a via joining only
/// hidden layers is not drawn, and a via that does not reach the working
/// layer can be dimmed (KiCad's high-contrast mode).
export type ViaDisplayKind = 'through' | 'blind_buried' | 'micro';

export type ViaDisplaySettings = {
  through: boolean;
  blind_buried: boolean;
  micro: boolean;
  /// Dim vias whose barrel does not reach the working layer.
  dimOffLayer: boolean;
};

export const VIA_DISPLAY_DEFAULTS: ViaDisplaySettings = {
  through: true,
  blind_buried: true,
  micro: true,
  dimOffLayer: true,
};

export const VIA_DISPLAY_KINDS: ReadonlyArray<{ kind: ViaDisplayKind; label: string; enLabel: string; color: string }> = [
  { kind: 'through', label: '貫通ビア', enLabel: 'Through via', color: '#2dd4bf' },
  { kind: 'blind_buried', label: 'ブラインド/ベリードビア', enLabel: 'Blind / buried via', color: '#d4a373' },
  { kind: 'micro', label: 'マイクロビア', enLabel: 'Microvia', color: '#e2e8f0' },
];

export function viaKindColor(kind: ViaDisplayKind): string {
  return VIA_DISPLAY_KINDS.find((entry) => entry.kind === kind)?.color ?? '#2dd4bf';
}

export function viaKindLabel(kind: ViaDisplayKind, language: Language = 'ja'): string {
  const entry = VIA_DISPLAY_KINDS.find((candidate) => candidate.kind === kind);
  if (!entry) return localText(language, 'ui.via');
  return localText(language, entry.label, entry.enLabel);
}

export function loadViaDisplay(raw: string | null): ViaDisplaySettings {
  try {
    const stored = JSON.parse(raw ?? '{}') as Partial<Record<keyof ViaDisplaySettings, unknown>>;
    return {
      through: stored.through !== false,
      blind_buried: stored.blind_buried !== false,
      micro: stored.micro !== false,
      dimOffLayer: stored.dimOffLayer !== false,
    };
  } catch {
    return VIA_DISPLAY_DEFAULTS;
  }
}

/// A via without a stack, or one the source called through, drills the board.
export function viaDisplayKind(via: Pick<PcbVia, 'stack'>): ViaDisplayKind {
  switch (via.stack?.kind) {
    case 'micro':
      return 'micro';
    case 'blind':
    case 'buried':
      return 'blind_buried';
    default:
      return 'through';
  }
}

/// Position from the front, as the server orders copper: front 0, inN N,
/// back after every inner layer whatever the stackup.
function copperOrder(layer: string): number | null {
  if (layer === 'front_copper') return 0;
  if (layer === 'back_copper') return Number.MAX_SAFE_INTEGER;
  const inner = /^in(\d+)_copper$/.exec(layer);
  const n = inner ? Number(inner[1]) : 0;
  return n > 0 ? n : null;
}

/// First and last copper layer the barrel joins, ordered from the front.
export function viaLayerSpan(via: Pick<PcbVia, 'stack'>): [PcbLayerId, PcbLayerId] {
  const stack = via.stack;
  if (!stack) return ['front_copper', 'back_copper'];
  // An unreadable end falls back to the board face, as the server does.
  const start = copperOrder(stack.start_layer);
  const end = copperOrder(stack.end_layer);
  const startLayer = (start === null ? 'front_copper' : stack.start_layer) as PcbLayerId;
  const endLayer = (end === null ? 'back_copper' : stack.end_layer) as PcbLayerId;
  return (start ?? 0) <= (end ?? Number.MAX_SAFE_INTEGER) ? [startLayer, endLayer] : [endLayer, startLayer];
}

/// Does the barrel carry copper on this layer? Non-copper layers never.
export function viaReachesLayer(via: Pick<PcbVia, 'stack'>, layer: string): boolean {
  const order = copperOrder(layer);
  if (order === null) return false;
  const [start, end] = viaLayerSpan(via).map((id) => copperOrder(id) ?? 0);
  return order >= start && order <= end;
}

/// Drawn (and pickable) when its kind is shown and it reaches a visible layer.
export function isViaShown(
  via: Pick<PcbVia, 'stack'>,
  visibleLayers: ReadonlySet<string>,
  settings: ViaDisplaySettings,
): boolean {
  if (!settings[viaDisplayKind(via)]) return false;
  for (const layer of visibleLayers) {
    if (viaReachesLayer(via, layer)) return true;
  }
  return false;
}

/// SVG paths for the two halves of a via's land, left in the colour of the
/// first layer it joins and right in the last, as KiCad marks a layer pair.
export function viaHalfPaths(x: number, y: number, r: number): { left: string; right: string } {
  const top = `${x},${y - r}`;
  const bottom = `${x},${y + r}`;
  return {
    left: `M${top}A${r},${r} 0 0 0 ${bottom}Z`,
    right: `M${top}A${r},${r} 0 0 1 ${bottom}Z`,
  };
}
