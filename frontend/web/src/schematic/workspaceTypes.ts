import type { SymbolIndexEntry } from '../common/libraryCatalog';
import type { LayoutHistoryAdapter } from './schematicLayoutHistory';
export type { LayoutHistorySnapshot } from './schematicLayoutHistory';
import type { StaleValueFix } from './StaleValuesModal';
import type { SymbolGraphic } from './symbolGraphics';
import type {
  SchematicProjectDto, SchematicNetLine, SchematicPoint, SchematicGroupMove, HierarchySummaryDto,
  ModuleInstancePlacementDto, ModulePortDto,
  SchematicLayoutDto, SchematicModuleDto,
} from './types';
import type { SchematicWireEditIntent } from './useSchematicController';
import type { SheetPinAnchor, SheetSymbol, SheetWire } from './useSchematicSheet';

type ComponentDto = {
  id: string;
  refdes: string;
  value: string;
  footprint_ref: string | null;
  symbol_ref?: string | null;
};

type ProjectDto = {
  id?: string;
  schematic: {
    components: ComponentDto[];
    nets: Array<{
      name: string;
      pins: string[];
    }>;
    layout?: SchematicLayoutDto;
  };
};

export type SchematicSelectionFilter = {
  components: boolean;
  instances: boolean;
  labels: boolean;
  annotations: boolean;
  wires: boolean;
  pins: boolean;
};

/// A not-yet-created module and instance, held by the caller (the "New
/// module" dialog lives above this component) until it is dropped on the
/// sheet — nothing is created on the backend until then.
export type ModulePlacementDraft = {
  moduleId: string;
  moduleName: string;
  description: string | null;
  instanceId: string;
  refdes: string;
};

export type SchematicWorkspaceProps = {
  /// Cross-probe from the PCB: select this component, bring it into view and
  /// pulse it so the eye finds it. Given only once its sheet is the one shown.
  focusRequest?: { moduleId: string; componentId: string; nonce: number } | null;
  onFocusHandled?: () => void;
  /// Jump to a component occurrence by canonical path (navigates into the
  /// module that draws it). Used by simulation diagnostics.
  onShowComponentPath?: (componentPath: string, refdes: string) => void;
  projectId: string;
  hierarchy: HierarchySummaryDto | null;
  activeModuleId: string | null;
  activeModule: SchematicModuleDto | null;
  moduleCache: Record<string, SchematicModuleDto>;
  onSelectModule: (moduleId: string) => void;
  onCreateModule: () => void;
  /// A module create request waiting for a spot on the sheet — the drop point
  /// decides where the instance lands, the same as a part taken from the
  /// library. Null when nothing is being placed.
  placingModule: ModulePlacementDraft | null;
  /// The drop: creates the module definition and the instance in one
  /// changeset, at the point the operator clicked.
  onPlaceModuleInstance: (draft: ModulePlacementDraft, at: SchematicPoint) => void;
  /// Escape, or the drop itself, clears the pending placement.
  onCancelPlacingModule: () => void;
  onRemoveModule: (moduleId: string) => void;
  moduleError: string | null;
  onDismissModuleError: () => void;
  onRenameModule: (moduleId: string, name: string) => void;
  onAddModulePort: (moduleId: string, port: ModulePortDto) => void;
  onUpdateModulePort: (moduleId: string, portId: string, port: ModulePortDto) => void;
  onRemoveModulePort: (moduleId: string, portId: string) => void;
  onConnectModulePort: (moduleId: string, portId: string, netName: string) => void;
  onDisconnectModulePort: (moduleId: string, portId: string, netName: string) => void;
  /// Server-owned label commands resolve attachment targets and persistent
  /// geometry atomically from pointer/pin intent.
  onPlaceSchematicLabel: (name: string, at: SchematicPoint | null, pin: string | null) => Promise<boolean>;
  onPlaceHierarchicalLabel: (name: string, at: SchematicPoint | null, pin: string | null) => Promise<boolean>;
  onAcceptInstanceVersion: (parentModuleId: string, instanceId: string, version: number) => void;
  onAddDesignRule: (rule: string) => void;
  onUndo: () => void;
  onRedo: () => void;
  /// Lets the sheet claim the Delete key for what only it knows is selected
  /// (net labels). Returns true when it handled the press.
  onRegisterDeleteHandler: (handler: () => boolean) => void;
  canEditLayout: boolean;
  canEditCircuit: boolean;
  layoutEndpoint: string | null;
  busy: boolean;
  loadingLibrary: boolean;
  status: string;
  project: ProjectDto | null;
  componentPositions: Record<string, SchematicPoint>;
  componentRotations: Record<string, number>;
  instancePositions: Record<string, ModuleInstancePlacementDto>;
  selectedComponentId: string | null;
  selectedComponentIds: string[];
  selectedPins: string[];
  selectedNetLineKey: string | null;
  schematicNetLines: SchematicNetLine[];
  /// Cell geometry per component, resolved by the backend.
  symbolOf: (componentId: string) => SheetSymbol;
  /// Wire paths as the backend routed them.
  sheetWires: SheetWire[];
  sheetJunctions: import('./useSchematicSheet').SheetJunction[];
  sheetAnnotationContacts: import('./useSchematicSheet').AnnotationContact[];
  /// Net names the backend drew instead of wires: rails and anything marked as
  /// a label net. The geometry is the backend's, so the design check is judging
  /// what is on screen.
  sheetLabels: import('./useSchematicSheet').SheetLabel[];
  sheetPinAnchors: SheetPinAnchor[];
  /// Hierarchy layout (instances, terminals, routes, boxes) resolved by the
  /// backend; the editor overlays net labels on top.
  hierarchySheet: import('./useSchematicSheet').HierarchySheet | null;
  showAddPartsOverlay: boolean;
  availableFootprints: string[];
  availableSymbols: string[];
  symbolGraphics: Record<string, SymbolGraphic>;
  symbolGraphicsVersion: number;
  symbolIndex: SymbolIndexEntry[];
  symbolIndexState: 'loading' | 'ready' | 'error';
  onNudgeSelected: (dx: number, dy: number) => void;
  onMoveGroup: (move: SchematicGroupMove) => Promise<void>;
  onMoveComponent: (id: string, x: number, y: number) => void;
  onMoveModuleInstance: (id: string, x: number, y: number, size?: { width: number; height: number }) => void;
  onBeginComponentDrag: () => void;
  /// The drag is over: post the pending layout now rather than waiting out the
  /// debounce that was throttling it.
  onEndComponentDrag: () => void;
  /// A route or label placement was written back, so the sheet the backend
  /// resolves from the layout is now different from the one on screen.
  onLayoutPersisted: () => void;
  onBeginLayoutChange: () => void;
  onRegisterLayoutHistoryAdapter: (adapter: LayoutHistoryAdapter) => () => void;
  onSymbolUnitsApplied: (project: SchematicProjectDto) => Promise<void>;
  onFlushForSymbolUnits: () => Promise<void>;
  onTogglePinSelection: (pin: string) => void;
  onClearSelectedPins: () => void;
  /// Persist the exact polyline the wire tool drew. Its connectivity comes
  /// from geometry; the workspace never edits a pin net for this gesture.
  onAddSchematicWire: (points: SchematicPoint[]) => Promise<boolean> | boolean;
  /// Replace vertices of an existing authored polyline. This keeps its stable
  /// identity so selection, deletion, and Undo continue to refer to one wire.
  onEditSchematicWire: (wireId: string, intent: SchematicWireEditIntent) => Promise<boolean> | boolean;
  /// Legacy pin-bound labels still use this to clear their old logical name.
  /// New labels are ordinary label objects and, when offset from a pin,
  /// authored wires; their connectivity is derived from that geometry.
  onLabelPin: (pin: string, netName: string) => Promise<void>;
  onReconnectLabel: (oldPin: string, newPin: string, netName: string) => Promise<boolean>;
  /// Current net name of a pin, so the label prompt starts from it.
  netNameOfPin: (pin: string) => string | null;
  onDeleteComponent: (id: string) => void;
  onDeleteNetLine: (key: string) => void;
  onSelectComponent: (id: string | null) => void;
  onSelectComponents: (ids: string[]) => void;
  onExtractionConfirmed: (project: ProjectDto, moduleId: string) => void;
  onSelectNetLine: (key: string | null) => void;
  onOpenAddParts: () => void;
  onSearchSymbols: (query: string, limit?: number) => Promise<SymbolIndexEntry[]>;
  onCloseAddParts: () => void;
  /// Add a library symbol to the sheet at the point it was dropped.
  onPlaceSymbolGraphic: (symbolKey: string, at: SchematicPoint) => void;
  /// Load a symbol's geometry without placing it, for the in-hand ghost.
  onEnsureSymbolGraphic: (symbolKey: string) => Promise<void>;
  onSearchKicadFootprints: (query: string) => void;
  onAssignFootprint: (componentId: string, footprintRef: string) => void;
  onAssignFootprintToComponents: (componentIds: string[], footprintRef: string) => void;
  onAssignSymbol: (componentId: string, symbolRef: string) => void;
  onUpdateComponentProperties: (
    componentId: string,
    changes: { value?: string; footprint_ref?: string },
  ) => Promise<boolean>;
  /// Put a no-connect cross on a pin, or take it off.
  onToggleNoConnect: (pin: string) => Promise<void>;
  /// Parts whose Value is still their library id, with what each would become.
  staleValueFixes: StaleValueFix[];
  onApplyStaleValueFixes: () => Promise<boolean>;
};
