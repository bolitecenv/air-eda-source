import { useMemo, useRef } from 'react';
import { connectedCopper, padsTouchedBy } from './routing/connectedCopper';
import { getFootprintGeometry, transformFootprintPoint } from './footprints';
import type { SegmentEndpoint } from '../common/routing';
import type { PcbControllerParams, PcbTool } from './types';
import type { usePcbBoardState } from './usePcbBoardState';
import type { usePcbSelectionInteraction } from './usePcbSelectionInteraction';
import type { usePcbConnectivityGeometry } from './usePcbConnectivityGeometry';
import type { usePcbFootprintGeometry } from './usePcbFootprintGeometry';

type Params = Pick<ReturnType<typeof usePcbSelectionInteraction>, 'selected' | 'selectedItems' | 'selectedPartIds' | 'selectItems'>
  & Pick<ReturnType<typeof usePcbBoardState>, 'parts' | 'traces' | 'drawings' | 'vias'>
  & Pick<ReturnType<typeof usePcbConnectivityGeometry>, 'livePads'>
  & Pick<ReturnType<typeof usePcbFootprintGeometry>, 'footprintModelMap'>
  & Pick<PcbControllerParams, 'libraryParts'>
  & { activeTool: PcbTool; setStatus: (status: string) => void };

/** Derives selection presentation and expands copper selection without editing the board. */
export function usePcbSelectionDetails({
  selected, selectedItems, selectedPartIds, selectItems, parts, traces, drawings, vias, livePads,
  activeTool, footprintModelMap, libraryParts, setStatus,
}: Params) {
  // Use resolved physical-pad ownership, including the hierarchy occurrence:
  // two instances of the same component can belong to different nets.
  const selectedPartNetNames = useMemo(() => {
    const ids = new Set([
      ...selectedPartIds,
      ...selectedItems.filter((item) => item.kind === 'part').map((item) => item.id),
      ...(selected?.kind === 'part' ? [selected.id] : []),
    ]);
    const owners = new Set(parts.filter((part) => ids.has(part.id)).map((part) => part.componentPath ?? part.componentId));
    return new Set(livePads.flatMap((pad) => pad.net && owners.has(pad.component_path ?? pad.component_id) ? [pad.net] : []));
  }, [selectedPartIds, selectedItems, selected, parts, livePads]);
  const lastConnectedSelectionRef = useRef<string | null>(null);
  const selectionSignature = (items: readonly { kind: string; id: string }[]) =>
    items.map((item) => `${item.kind}:${item.id}`).sort().join('|');
  // One selection, one focus: whatever picked the copper — a click, a
  // marquee, U — everything outside the selection fades, as it does while
  // routing. A selection of parts alone keeps the board solid, since moving
  // a part means seeing what is around it.
  const selectionFocus = useMemo(() => {
    const items = selectedItems.length > 0 ? selectedItems : selected ? [selected] : [];
    const traceIds = new Set(items.filter((item) => item.kind === 'trace').map((item) => item.id));
    const viaIds = new Set(items.filter((item) => item.kind === 'via').map((item) => item.id));
    if (traceIds.size === 0 && viaIds.size === 0) return null;
    const partIds = new Set([...selectedPartIds, ...items.filter((item) => item.kind === 'part').map((item) => item.id)]);
    const partComponents = new Set(parts.filter((part) => partIds.has(part.id))
      .flatMap((part) => [part.componentId, part.componentPath].filter((key): key is string => Boolean(key))));
    const padKey = (pad: { component_path: string | null; component_id: string; pin: string }) =>
      `${pad.component_path ?? pad.component_id}:${pad.pin.trim()}`;
    const touched = padsTouchedBy({ traceIds: [...traceIds], viaIds: [...viaIds] }, traces, vias, livePads);
    const ofParts = livePads.filter((pad) => partComponents.has(pad.component_path ?? '') || partComponents.has(pad.component_id));
    return { traceIds, viaIds, padKeys: new Set([...touched, ...ofParts].map(padKey)) };
  }, [selectedItems, selected, selectedPartIds, parts, traces, vias, livePads]);
  function selectConnected() {
    const current = selectedItems.length > 0 ? selectedItems : selected ? [selected] : [];
    const seed = {
      traceIds: current.filter((item) => item.kind === 'trace').map((item) => item.id),
      viaIds: current.filter((item) => item.kind === 'via').map((item) => item.id),
    };
    if (seed.traceIds.length === 0 && seed.viaIds.length === 0) {
      setStatus('配線かビアを選択してから U を押してください');
      return;
    }
    const mode = lastConnectedSelectionRef.current === selectionSignature(current) ? 'net' : 'run';
    const found = connectedCopper(seed, traces, vias, livePads, mode);
    const items = [
      ...found.traceIds.map((id) => ({ kind: 'trace' as const, id })),
      ...found.viaIds.map((id) => ({ kind: 'via' as const, id })),
    ];
    selectItems(items);
    lastConnectedSelectionRef.current = selectionSignature(items);
    const counts = `${found.traceIds.length} track(s), ${found.viaIds.length} via(s)`;
    setStatus(mode === 'run'
      ? `Selected ${counts} between pads — U again for the whole net, Delete to remove`
      : `Selected ${counts} on the net — Delete to remove`);
  }

  const selectedSegmentEndpoints = useMemo(() => {
    // The drag handles swallow the mouse-down. While routing, a click on a
    // still-selected trace's end must start a route there, not drag it.
    if (activeTool === 'route' || !selected || (selected.kind !== 'trace' && selected.kind !== 'drawing')) {
      return [] as Array<{ kind: 'trace' | 'drawing'; id: string; endpoint: SegmentEndpoint; x: number; y: number }>;
    }

    const source = selected.kind === 'trace' ? traces : drawings;
    const segment = source.find((item) => item.id === selected.id);
    if (!segment) {
      return [] as Array<{ kind: 'trace' | 'drawing'; id: string; endpoint: SegmentEndpoint; x: number; y: number }>;
    }

    return [
      { kind: selected.kind, id: selected.id, endpoint: 'start', x: segment.x1, y: segment.y1 },
      { kind: selected.kind, id: selected.id, endpoint: 'end', x: segment.x2, y: segment.y2 },
    ];
  }, [activeTool, selected, traces, drawings]);

  const selectedPart = useMemo(() => {
    if (!selected || selected.kind !== 'part') {
      return null;
    }
    return parts.find((part) => part.id === selected.id) ?? null;
  }, [selected, parts]);

  const selectedPartPinPadMap = useMemo(() => {
    if (!selectedPart) {
      return [] as Array<{
        pinNumber: string;
        pinName: string;
        padCenterX: number | null;
        padCenterY: number | null;
        matched: boolean;
      }>;
    }

    const geometry = getFootprintGeometry(selectedPart.footprint, footprintModelMap);
    if (!geometry) {
      return [];
    }
    const byPin = new Map(geometry.pads.map((pad) => [String(pad.pin), pad]));
    const sourceLibraryPart = (libraryParts ?? []).find((part) => part.footprint_ref === selectedPart.footprint);
    const pins = sourceLibraryPart?.pins ?? [];

    const worldPadCenter = (pad: { x: number; y: number; w: number; h: number }) => {
      const local = transformFootprintPoint(geometry, selectedPart, pad.x + pad.w / 2, pad.y + pad.h / 2);
      return { x: selectedPart.x + local.x, y: selectedPart.y + local.y };
    };

    if (pins.length === 0) {
      return geometry.pads.map((pad) => {
        const center = worldPadCenter(pad);
        return {
          pinNumber: String(pad.pin),
          pinName: `PAD_${pad.pin}`,
          padCenterX: center.x,
          padCenterY: center.y,
          matched: true,
        };
      });
    }

    return pins.map((pin) => {
      const pad = byPin.get(String(pin.pin_number));
      const center = pad ? worldPadCenter(pad) : null;
      return {
        pinNumber: pin.pin_number,
        pinName: pin.pin_name,
        padCenterX: center ? center.x : null,
        padCenterY: center ? center.y : null,
        matched: !!pad,
      };
    });
  }, [selectedPart, footprintModelMap, libraryParts]);

  return {
    selectedPartNetNames, selectionFocus, selectConnected, selectedSegmentEndpoints, selectedPart,
    selectedPartPinPadMap,
  };
}
