/// Where the symbols are, what they cover, and where their pins land.
///
/// Everything else the sheet draws is built on these: the hierarchy model, the
/// wire routes, the junction dots, and every gesture that has to decide what a
/// point on the sheet means. They are rebuilt on every mouse move of a drag,
/// which is what makes their memoisation load-bearing rather than an
/// optimisation — see the note on `entries` below.
///
/// Measured at 24 symbols and 23 wires in a dev build, a drag holds a full 60fps
/// with this chain rebuilding every frame; `e2e/schematic-drag-performance.spec.ts`
/// keeps it that way.

import { useMemo } from 'react';
import { symbolUnitKey, unitSuffix } from './symbolUnits';
import { layoutBoundsAt } from './layoutBounds';
import { normalizeRotation } from './pinGeometry';
import { resolveComponentGraphic, type SymbolGraphic } from './symbolGraphics';
import type { SheetPinAnchor, SheetSymbol } from './useSchematicSheet';
import type { SchematicPoint } from './types';

type ComponentDto = {
  id: string;
  refdes: string;
  value: string;
  footprint_ref: string | null;
  symbol_ref?: string | null;
};

export type PinAnchorWithLabel = {
  pin: string;
  x: number;
  y: number;
};

type Params = {
  components: ComponentDto[];
  symbolUnits?: Record<string,number[]>;
  symbolGraphics: Record<string, SymbolGraphic>;
  /// Bumped when the module-level graphics cache changes, which React cannot
  /// see: `resolveComponentGraphic` reads it as well as the map above.
  symbolGraphicsVersion: number;
  symbolOf: (componentId: string) => SheetSymbol;
  componentPositions: Record<string, SchematicPoint>;
  componentRotations: Record<string, number>;
  serverPinAnchors: SheetPinAnchor[];
};

export function useSymbolGeometry(params: Params) {
  // Memoised deliberately: this list is the input to the boxes and the anchors
  // and — through those — the hierarchy model and the routes. Rebuilt on every
  // render it gives all of them a new dependency identity every time, so they
  // recompute on every keystroke and every mouse move of a drag, and the
  // memoisation below becomes decorative.
  //
  // The same applies to what is passed in: `symbolOf` has to be a stable
  // reference, or this memo is the decorative one.
  const entries = useMemo(
    () =>
      params.components.flatMap((component, index) => {
        const units=params.symbolUnits?.[component.id];
        if(units?.length) return units.map((unit,unitIndex)=>({
          component:{...component,refdes:`${component.refdes}${unitSuffix(unitIndex)}`},index,
          unitName:resolveComponentGraphic(params.symbolGraphics,component)?.units?.find(u=>u.unit===unit)?.label ?? undefined,
          instanceKey:symbolUnitKey(component.id,`unit-${unit}`),
          graphic:resolveComponentGraphic(params.symbolGraphics,{...component,symbol_ref:`${component.symbol_ref?.split('#')[0]}#${unit}`}),
          layout:params.symbolOf(symbolUnitKey(component.id,`unit-${unit}`)),
        }));
        return [{component,index,unitName:undefined,instanceKey:`${component.id}#${index}`,
          graphic:resolveComponentGraphic(params.symbolGraphics,component),layout:params.symbolOf(component.id)}];
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [params.components, params.symbolUnits, params.symbolGraphics, params.symbolGraphicsVersion, params.symbolOf],
  );

  /// A symbol's placement, keyed either way: the canvas addresses symbols by
  /// instance key, the project stores them by component id.
  function placementOf(entry: { instanceKey: string; component: ComponentDto }) {
    const point = params.componentPositions[entry.instanceKey]
      ?? params.componentPositions[entry.component.id];
    if (!point) {
      return null;
    }
    const rotation = normalizeRotation(
      params.componentRotations[entry.instanceKey] ?? params.componentRotations[entry.component.id] ?? 0,
    );
    return { point, rotation };
  }

  /// What each symbol covers, for the router to route around and for a marquee
  /// to catch.
  const boxes = useMemo(
    () =>
      entries.flatMap((entry) => {
        const placement = placementOf(entry);
        return placement ? [layoutBoundsAt(placement.point, entry.layout, placement.rotation)] : [];
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [entries, params.componentPositions, params.componentRotations],
  );

  // Pin coordinates are server-owned. A symbol being dragged is the sole
  // exception: translate the already-resolved anchor by its in-flight visual
  // delta until the next sheet response arrives. An empty response means no
  // anchors are available yet; never manufacture them from symbol geometry.
  const anchors = useMemo(() => {
    return params.serverPinAnchors.map((anchor) => {
      const live = params.componentPositions[anchor.view_id ?? anchor.component_id];
      const dx = live ? live.x - anchor.placement_x : 0;
      const dy = live ? live.y - anchor.placement_y : 0;
      return {
        pin: anchor.pin,
        x: anchor.x + dx,
        y: anchor.y + dy,
      };
    });
  }, [params.serverPinAnchors, params.componentPositions]);

  return { entries, boxes, anchors };
}
