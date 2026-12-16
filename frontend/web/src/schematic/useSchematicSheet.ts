import { useCallback, useEffect, useRef, useState } from 'react';

export type SheetPin = {
  number: string;
  /// Pin name as the library spells it (the editor normalizes "~" to none).
  name: string;
  /// Position within the symbol's cell, before placement and rotation.
  x: number;
  y: number;
  /// Where the pin's stub meets the body, giving the direction it points.
  inner_x: number;
  inner_y: number;
};

/// A symbol primitive already scaled into the cell the backend resolved, so the
/// editor draws it here instead of re-deriving the transform.
export type SheetPrimitive =
  | { kind: 'rectangle'; x1: number; y1: number; x2: number; y2: number }
  | { kind: 'polyline'; points: Array<[number, number]> }
  | { kind: 'circle'; cx: number; cy: number; r: number }
  | { kind: 'arc'; x1: number; y1: number; xm: number; ym: number; x2: number; y2: number };

export type SheetSymbol = {
  width: number;
  height: number;
  /// Point the symbol rotates about.
  cx: number;
  cy: number;
  /// The library has no graphic for it: drawn as a pinless placeholder.
  unresolved: boolean;
  pins: SheetPin[];
  primitives: SheetPrimitive[];
};

export type SheetWire = {
  key: string;
  net: string;
  /// Stored wire geometry is the electrical object itself.  Keep its points
  /// fixed until a wire-edit ChangeSet says otherwise.
  authored: boolean;
  from_pin: string;
  to_pin: string;
  points: Array<[number, number]>;
};

/** Electrical junction marker calculated from the server's resolved wires. */
export type SheetJunction = {
  key: string;
  net: string;
  x: number;
  y: number;
};

/** Server-derived visual contacts for annotation-only loose wires. */
export type AnnotationContact = {
  pins: string[];
  label_keys: string[];
};

/** Absolute pin position resolved by the server sheet. */
export type SheetPinAnchor = {
  pin: string;
  component_id: string;
  view_id?: string;
  x: number;
  y: number;
  placement_x: number;
  placement_y: number;
  connected: boolean;
  net_name: string | null;
};

/// A generated pin name. Power-port rails use this while their glyph provides
/// the electrical label; old `label_nets` data is converted to normal labels
/// and authored wires before it reaches the editor.
export type SheetLabel = {
  key: string;
  net: string;
  /// The pin it names, as the netlist writes it ("cmp-r1:2").
  pin: string;
  /// The stub, from the pin outward.
  pin_x: number;
  pin_y: number;
  x: number;
  y: number;
  /// Direction the stub runs: an axis unit vector.
  dx: number;
  dy: number;
  /// The stub as the backend routed it: the pin, any corners, then the text
  /// anchor, axis-aligned throughout. Drawn as given — joining the pin to a
  /// dragged label with one straight line would put a diagonal on the sheet.
  points?: Array<[number, number]>;
};

/// The hierarchy layout the backend resolves for the module currently open:
/// child instances as boxes with their ports and the module's own ports as edge
/// terminals. Wires are authored sheet polylines; labels are overlaid by the
/// editor because they follow its rendered pin anchors.
export type HierarchyInstancePort = import('./types').ModulePortDto & {
  x: number;
  y: number;
  side: 'left' | 'right' | 'top' | 'bottom';
  connected: boolean;
};

export type HierarchyInstance = {
  id: string;
  refdes: string;
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
  ports: HierarchyInstancePort[];
};

export type HierarchyTerminal = import('./types').ModulePortDto & {
  key: string;
  x: number;
  y: number;
  side: 'left' | 'right';
  connected: boolean;
  net_name?: string | null;
};

export type HierarchyBox = {
  left: number;
  top: number;
  right: number;
  bottom: number;
};

/// A net name standing on its own on the sheet rather than written at one pin.
/// Wires run to it as they do to a module terminal, and two carrying the same
/// name are one net whether or not a line joins them.
export type HierarchyNetLabel = {
  /// `netlabel:<index>:<net>`, its key in `layout.labels`.
  key: string;
  net: string;
  x: number;
  y: number;
  connected: boolean;
};

/** A server-resolved net name attached to a component pin by a hierarchy port. */
export type HierarchyPinLabel = {
  key: string;
  name: string;
  x: number;
  y: number;
  anchor: 'start' | 'end';
  pin: string;
  pin_x: number;
  pin_y: number;
  default_x: number;
  default_y: number;
  connected: boolean;
};

export type HierarchySheet = {
  instances: HierarchyInstance[];
  terminals: HierarchyTerminal[];
  boxes: HierarchyBox[];
  pin_labels: HierarchyPinLabel[];
  net_labels?: HierarchyNetLabel[];
};

type SheetDto = {
  symbols: Record<string, SheetSymbol>;
  wires: SheetWire[];
  junctions: SheetJunction[];
  annotation_contacts?: AnnotationContact[];
  labels?: SheetLabel[];
  pin_anchors?: SheetPinAnchor[];
  hierarchy?: HierarchySheet | null;
};

/// Cell used until the backend has answered, and for a component whose symbol
/// the library does not have. Deliberately pinless: inventing a symbol would
/// offer pins to wire that the part does not have.
export const PLACEHOLDER_SYMBOL: SheetSymbol = {
  width: 120,
  height: 60,
  cx: 60,
  cy: 30,
  unresolved: true,
  pins: [],
  primitives: [],
};

/// The sheet as the backend resolves it: where each symbol's pins sit in its
/// cell, the wires routed between them, and the hierarchy layout. The editor
/// draws this rather than working the geometry out again, so what is on screen
/// and what the design check judges are the same drawing.
///
/// Placement stays the editor's to decide moment to moment — a symbol being
/// dragged is translated and rotated locally, because these cell coordinates
/// do not depend on where the symbol sits.
export function useSchematicSheet(
  projectId: string | null,
  moduleId: string | null,
  revision: unknown,
) {
  const [symbols, setSymbols] = useState<Record<string, SheetSymbol>>({});
  const [wires, setWires] = useState<SheetWire[]>([]);
  const [junctions, setJunctions] = useState<SheetJunction[]>([]);
  const [annotationContacts, setAnnotationContacts] = useState<AnnotationContact[]>([]);
  const [netLabels, setNetLabels] = useState<SheetLabel[]>([]);
  const [pinAnchors, setPinAnchors] = useState<SheetPinAnchor[]>([]);
  const [hierarchy, setHierarchy] = useState<HierarchySheet | null>(null);
  const [loaded, setLoaded] = useState(false);
  /// Set when the last refresh failed. The drawing on screen is then the last
  /// good one and no longer reflects the design, which the editor has to say —
  /// silently showing a stale sheet is how an operator ends up wiring against a
  /// picture the backend has already moved on from.
  const [staleError, setStaleError] = useState<string | null>(null);
  /// Orders the requests. Two refreshes can be in flight after quick successive
  /// edits, and the first to be asked for is not always the first to answer —
  /// applying a late reply from the older one would put the previous geometry
  /// back on screen and leave it there until something else moved.
  const requestSeqRef = useRef(0);
  const appliedSeqRef = useRef(0);

  const refresh = useCallback(async () => {
    if (!projectId) {
      return;
    }
    const url = moduleId
      ? `/api/v1/projects/${projectId}/modules/${encodeURIComponent(moduleId)}/sheet`
      : `/api/v1/projects/${projectId}/schematic/sheet`;
    requestSeqRef.current += 1;
    const seq = requestSeqRef.current;
    try {
      const response = await fetch(url);
      if (!response.ok) {
        throw new Error(`${response.status}`);
      }
      const data = (await response.json()) as SheetDto;
      if (seq < appliedSeqRef.current) {
        return;
      }
      appliedSeqRef.current = seq;
      setSymbols(data.symbols);
      setWires(data.wires);
      setJunctions(data.junctions ?? []);
      setAnnotationContacts(data.annotation_contacts ?? []);
      setNetLabels(data.labels ?? []);
      setPinAnchors(data.pin_anchors ?? []);
      setHierarchy(data.hierarchy ?? null);
      setLoaded(true);
      setStaleError(null);
    } catch (error) {
      // Keep the last drawing rather than blanking the sheet, but say that it
      // is no longer current.
      if (seq >= appliedSeqRef.current) {
        setStaleError((error as Error).message);
      }
    }
  }, [projectId, moduleId]);

  // Asked for as soon as the revision moves. The zero-delay timer is only there
  // to fold a burst of bumps landing in one tick into a single request — the
  // sheet is what the editor draws, so any wait here is wait the operator sees
  // between letting go of a part and its wires being routed again.
  useEffect(() => {
    const timer = setTimeout(() => {
      void refresh();
    }, 0);
    return () => clearTimeout(timer);
  }, [refresh, revision]);

  const symbolOf = useCallback(
    (componentId: string): SheetSymbol => symbols[componentId] ?? PLACEHOLDER_SYMBOL,
    [symbols],
  );

  return { symbols, symbolOf, wires, junctions, annotationContacts, netLabels, pinAnchors, hierarchy, loaded, staleError, refresh };
}
