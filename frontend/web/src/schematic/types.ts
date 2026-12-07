export type SchematicPoint = {
  x: number;
  y: number;
};

export type ComponentDto = {
  id: string;
  refdes: string;
  value: string;
  footprint_ref: string | null;
  symbol_ref?: string | null;
};

export type SchematicProjectDto = {
  library?: { components?: Record<string, {
    name?: string; shared_library?: { publisher: string; version: number }; footprint?: { name?: string };
    category?: string; symbol?: { designator_prefix?: string; pins?: unknown[] };
  }> };
  id: string;
  name: string;
  schematic: {
    components: ComponentDto[];
    nets: Array<{ name: string; pins: string[] }>;
    /// Sheet layout owned by the backend: symbol placement and authored
    /// electrical geometry.
    layout?: SchematicLayoutDto;
  };
  board: {
    footprints: string[];
  };
  constraints: {
    rules: string[];
  };
};

export type AddComponentOperation = {
  op: 'add_component';
  component: {
    id: string;
    refdes: string;
    value: string;
    footprint_ref: string;
    symbol_ref?: string;
  };
};

export type ConnectNetOperation = {
  op: 'connect_net';
  net_name: string;
  pin: string;
};

/// Label a pin with a net name: joins that net and leaves any other. Two pins
/// given the same label end up on the same net, as on a KiCad sheet.
export type SetPinNetOperation = {
  op: 'set_pin_net';
  net_name: string;
  pin: string;
};

/// Add/remove the actual electrical line on a sheet. The backend derives the
/// affected net from this polyline after committing the ChangeSet.
export type AddSchematicWireOperation = {
  op: 'add_schematic_wire';
  module_id: string;
  wire: SchematicWireDto;
};

export type RemoveSchematicWireOperation = {
  op: 'remove_schematic_wire';
  module_id: string;
  wire_id: string;
};

export type UpdateSchematicWireOperation = {
  op: 'update_schematic_wire';
  module_id: string;
  wire_id: string;
  points: SchematicPoint[];
};

/// How a net is drawn: wires between its pins, or a named stub at each pin.
/// Presentation only — the netlist is the same either way.
export type SetNetStyleOperation = {
  op: 'set_net_style';
  net_name: string;
  style: 'label' | 'wire';
  module_id?: string;
};

/// Mark a pin as deliberately unconnected (a no-connect cross), or clear it.
export type SetNoConnectOperation = {
  op: 'set_no_connect';
  pin: string;
  no_connect: boolean;
  module_id?: string;
};

export type RemoveComponentOperation = {
  op: 'remove_component';
  component_id: string;
  occurrence?: number;
};

export type ReplacePartOperation = {
  op: 'replace_part';
  target_component_id: string;
  replacement: {
    value?: string;
    footprint_ref?: string;
    symbol_ref?: string;
  };
};

/// Remove a module placed on a sheet. The module definition itself stays; only
/// this placement of it goes.
export type RemoveModuleInstanceOperation = {
  op: 'remove_module_instance';
  parent_module_id: string;
  instance_id: string;
};

export type ReconnectModuleComponentPinOperation = {
  op: 'reconnect_module_component_pin';
  module_id: string;
  net_name: string;
  old_component_id: string;
  old_pin: string;
  new_component_id: string;
  new_pin: string;
};

export type HierarchicalNetEndpointDraft =
  | { kind: 'component_pin'; component_id: string; pin: string }
  | { kind: 'instance_port'; instance_id: string; port_id: string; selection?: PortSelectionDto }
  | { kind: 'module_port'; port_id: string; selection?: PortSelectionDto };

/// Detach one explicit endpoint from a module-scoped net. A net left with no
/// endpoints is dropped; a port that was wired becomes editable/removable.
export type DisconnectModuleEndpointOperation = {
  op: 'disconnect_module_endpoint';
  module_id: string;
  net_name: string;
  endpoint: HierarchicalNetEndpointDraft;
};

export type ChangeSetDraft = {
  id: string;
  author: string;
  rationale: string;
  created_at: string;
  operations: Array<
    | AddComponentOperation
    | ConnectNetOperation
    | SetPinNetOperation
    | AddSchematicWireOperation
    | RemoveSchematicWireOperation
    | UpdateSchematicWireOperation
    | SetNetStyleOperation
    | SetNoConnectOperation
    | RemoveComponentOperation
    | RemoveModuleInstanceOperation
    | ReplacePartOperation
    | ReconnectModuleComponentPinOperation
    | DisconnectModuleEndpointOperation
  >;
};

export type PartIngestionResult = {
  normalized: {
    part_id: string;
    manufacturer: string | null;
    mpn: string | null;
    supplier: string;
    supplier_part_number: string;
    symbol_ref: string | null;
    footprint_ref: string | null;
  };
  degraded_import: boolean;
};

/// Where a design-check issue is, as resolved by the backend. Every part is
/// optional: a netlist rule may know only which component it fired on.
export type IssueLocationDto = {
  component_id?: string;
  net_name?: string;
  /// "<component_id>:<pin_number>" when the issue is about one pin.
  pin?: string;
  net_line_key?: string;
  x?: number;
  y?: number;
};

export type DesignCheckIssueDto = {
  code: string;
  severity: 'error' | 'warning' | 'info';
  message: string;
  hint: string | null;
  location?: IssueLocationDto;
};

export type SchematicNetLine = {
  key: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  name: string;
  /// A stored polyline is drawn as persisted, except for the live endpoint
  /// preview while its connected symbol is being dragged.
  authored?: boolean;
  /// Pins this line draws a connection between, when it comes from the flat
  /// netlist. Deleting the line detaches `toPin` from the net. Module wires
  /// are drawn from hierarchical endpoints and carry neither.
  fromPin?: string;
  toPin?: string;
};

export type LibraryPart = {
  id: string;
  supplier_part_number: string;
  manufacturer?: string;
  footprint_ref?: string;
  supplier?: 'jlcpcb' | 'lcsc';
  mpn?: string;
  symbol_ref?: string;
  display_name?: string;
  category?: 'resistor' | 'capacitor' | 'switch' | 'buzzer' | 'other';
  properties?: Array<{
    key: string;
    label: string;
    value: string;
    unit?: string;
  }>;
  pins?: Array<{
    pin_number: string;
    pin_name: string;
    pin_type?: string;
  }>;
  footprint_model?: {
    width: number;
    height: number;
    body: {
      x: number;
      y: number;
      width: number;
      height: number;
      round?: number;
    };
    pads: Array<{
      pin: string;
      x: number;
      y: number;
      width: number;
      height: number;
      round?: boolean;
      plated_through?: boolean;
      hole_diameter?: number;
    }>;
  };
};
export type SymbolPlacementDto = {
  x: number;
  y: number;
  rotation?: number;
};

export type SchematicGroupMove = {
  components: Record<string, SymbolPlacementDto>;
  loose_wire_origins: Record<string, SchematicPoint>;
  wire_origins: Record<string, SchematicPoint>;
  labels: Record<string, SchematicPoint>;
};

export type WirePointDto = { x: number; y: number };

/// One authored schematic wire. Connectivity is derived from the polyline;
export type SchematicWireDto = {
  id: string;
  points: WirePointDto[];
};

/// Paper the sheet is drawn on, in millimetres. Absent = endless sheet.
export type SchematicPageDto = {
  name: string;
  width_mm: number;
  height_mm: number;
};

/// A drawing on the sheet that is not part of the circuit: a box around a
/// functional block, a note beside it. Nothing reads these — they are not in
/// the netlist and no design-check rule fires on them.
export type SchematicAnnotationDto =
  | {
      kind: 'rect';
      x: number;
      y: number;
      width: number;
      height: number;
      stroke: 'solid' | 'dashed';
      stroke_width: number;
    }
  | { kind: 'text'; x: number; y: number; text: string; font_size: number }
  /// A run of wire ended in open sheet. It is drawn like a wire but joins
  /// nothing — a net connects two endpoints or it does not exist, and this
  /// one's far end landed on neither a pin nor a terminal. An annotation for
  /// exactly that reason: the netlist, the design check and every export
  /// deliberately do not see it.
  | { kind: 'wire'; points: WirePointDto[]; stroke: 'solid' | 'dashed'; stroke_width: number };

export type SchematicLayoutDto = {
  symbol_units?: Record<string, number[]>;
  components?: Record<string, SymbolPlacementDto>;
  instances?: Record<string, ModuleInstancePlacementDto>;
  labels?: Record<string, WirePointDto>;
  /// Keys of free-standing labels drawn mirrored (text left of the anchor).
  label_mirrors?: string[];
  /// Pins ("<component_id>:<pin>") marked as deliberately unconnected.
  no_connects?: string[];
  page?: SchematicPageDto | null;
  annotations?: Record<string, SchematicAnnotationDto>;
  /// Authored wire geometry. The backend derives the netlist from these
  /// polylines; there is no endpoint-pair or auto-route representation.
  wires?: SchematicWireDto[];
};

export type ModuleInstancePlacementDto = {
  x: number;
  y: number;
  width?: number;
  height?: number;
};

export type ModulePortDto = {
  id: string;
  name: string;
  direction: 'input' | 'output' | 'bidirectional' | 'power_in' | 'power_out' | 'passive';
  signal_type: 'digital' | 'analog' | 'clock' | 'reset' | 'power' | 'ground' | 'unspecified';
  width: number;
  required: boolean;
  description?: string | null;
};

export type ModuleInstanceDto = {
  id: string;
  refdes: string;
  module_id: string;
  expected_interface_version: number;
  parameters: Record<string, string>;
};

export type HierarchicalNetEndpointDto =
  | { kind: 'component_pin'; component_id: string; pin: string }
  | { kind: 'instance_port'; instance_id: string; port_id: string; selection?: PortSelectionDto }
  | { kind: 'module_port'; port_id: string; selection?: PortSelectionDto };

export type PortSelectionDto =
  | { kind: 'whole' }
  | { kind: 'bit'; index: number }
  | { kind: 'range'; start: number; end: number };

export type HierarchicalNetDto = {
  name: string;
  endpoints: HierarchicalNetEndpointDto[];
};

export type SchematicModuleDto = {
  id: string;
  name: string;
  interface_version?: number;
  description?: string | null;
  ports: ModulePortDto[];
  components: ComponentDto[];
  instances: ModuleInstanceDto[];
  nets: HierarchicalNetDto[];
  layout: SchematicLayoutDto;
};

export type HierarchySummaryDto = {
  top_module_id: string;
  modules: Array<{
    id: string;
    name: string;
    interface_version: number;
    description?: string | null;
    port_count: number;
    component_count: number;
    instance_count: number;
  }>;
  instances: Array<{
    parent_module_id: string;
    instance_id: string;
    refdes: string;
    module_id: string;
    expected_interface_version: number;
  }>;
};

export type ModuleExtractionPreviewDto = {
  source_fingerprint: string;
  moved_wires: number;
  split_wires: number;
  moved_labels: number;
  remapped_board_parts: number;
  verified_pin_nets: number;
  connectivity_preserved: boolean;
  board_geometry_preserved: boolean;
  selected_components: string[];
  internal_nets: string[];
  boundary_nets: Array<{ name: string; port: ModulePortDto }>;
  parent_instance: { id: string; refdes: string; module_id: string };
  validation_issues: string[];
};
