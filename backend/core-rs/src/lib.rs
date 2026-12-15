mod trace_arc;
pub mod board_outline;
pub use board_outline::{BoardOutline, OutlineVertex, OutlineCorner, OutlineEdge};
pub mod ai;
pub mod changeset;
pub mod dc_model;
pub use dc_model::{DcAnalysisCase, DcLayer, DcLoad, DcSource};
pub mod expansion;
pub mod extraction;
pub mod model;
pub mod net_classes;
pub mod fabrication;
pub mod stackup;
pub use stackup::{BoardStackup, StackupLayer, StackupLayerKind};
pub use net_classes::{
    same_net, wildcard_match, ClearancePolicy, NetClass, NetClassAssignment, NetClassClearances,
    ViaSizeLimits, ViaSizeRule, DEFAULT_NET_CLASS,
};
pub mod parts;
pub mod sim_model;
pub mod validation;
pub use sim_model::{
    validate_circuit_simulation, CircuitSimulationSettings, ComponentSimSettings, SimAnalysis,
    SimSource, SimSourceKind, SourceWaveform,
};

pub use ai::{AiDesignContext, AiSuggestion, AiSuggestionRequest, AiSuggestionResponse};
pub use changeset::{
    apply_changeset, apply_changeset_with_previous, invert_change_set, ChangeSet, ChangeSetError,
    ChangeSetOperation, ReplacePartPayload,
};
pub use expansion::{
    board_part_component_path, expand_components, project_pcb_territories, schematic_board_parts,
    symbol_footprint_map, territory_path, validate_pcb_territories, BoardPartCandidate,
    ExpandedComponent, ExpandedInstance, HierarchyExpansion, HierarchyExpansionIssue,
    PcbTerritoryError,
};
pub use extraction::{
    apply_module_extraction, preview_module_extraction, BoundaryNetPreview, ModuleExtractionError,
    ModuleExtractionPreview, ModuleExtractionRequest, ParentInstancePreview,
};
pub use model::{
    CopperShape, ImportedZoneFill, ImportedZoneFills, ZoneFillSnapshot, ZoneDrawnOutline, BoardCopperGraphic,
    BoardText, BoardMaskGraphic, ArtworkStroke, CadImportReport, CadImportFinding, OmittedFootprintCopper, SourceCopperLine, BoardSilkscreenPolicy, DfmProcessApproval, DfmOwnerProcessAcceptance, DfmViaProcess,
    resolve_net_name_for_pins, wire_link, Board, BoardDiffPairConstraint, BoardNetSetting,
    BoardKeepout, BoardPart, BoardPartLock, BoardTerritory, PlacementGroup, PowerPath, ShuntSense, BoardTerritoryBounds, BoardTrace, BoardVia, ViaKind, ViaStack, copper_layer_order, copper_layer_names, BoardZone, Component,
    ComponentInstancePath, ComponentPathError, ConstraintSet, DesignRulesConfig,
    DesignRulesValidationError, DesignRulesViolation, HierarchicalNet, ModuleInstance,
    ModuleInstancePlacement, ModuleLayout, ModulePort, Net, NetEndpoint, PortBitIdentity,
    PortDirection, PortSelection, PortSelectionError, Project, ProjectLibrary, Schematic, SchematicLayout,
    SymbolUnitDefinition, symbol_unit_key, SchematicModule, SchematicPage, SchematicWire, SheetAnnotation, SignalType, StrokeStyle,
    SymbolPlacement, WirePoint, WireRoute, IMPLICIT_TOP_MODULE_ID,
};
pub use parts::NormalizedPart;
pub use validation::{
    run_board_drc, run_drc, run_erc, run_erc_with_context, run_hierarchy_validation,
    run_module_hierarchy_validation, run_validation, run_validation_with_context, IssueCollision,
    IssueDetail, IssueLocation, IssueObject, IssueRequirement, ValidationContext, ValidationIssue, ValidationReport, ValidationSeverity,
};
pub mod project_info;
