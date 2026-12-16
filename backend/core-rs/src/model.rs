use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Project {
    #[serde(default, skip_serializing_if="crate::project_info::ProjectInfo::empty")]
    pub info: crate::project_info::ProjectInfo,
    pub id: String,
    pub name: String,
    pub schematic: Schematic,
    pub board: Board,
    pub constraints: ConstraintSet,
    /// PCB design-rule configuration (clearances, via sizes, track widths).
    /// A derived `Default` gives the JLCPCB 2-layer preset here, because
    /// `DesignRulesConfig::default()` is `jlcpcb_default()` — the same rules a
    /// project loaded from older JSON gets from the serde default below.
    #[serde(default = "DesignRulesConfig::jlcpcb_default")]
    pub design_rules: DesignRulesConfig,
    /// Procurement intent only; never changes electrical identity or board geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sourcing: Option<SourcingPlan>,
    /// Project-owned definitions. Shared library edits never rewrite these.
    /// Legacy projects acquire snapshots as they are opened/edited.
    #[serde(default)]
    pub library: ProjectLibrary,
    /// Evidence and known fidelity gaps of an external CAD import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_report: Option<CadImportReport>,
    /// Schematic circuit-simulation stimulus and analysis. Never affects the
    /// board, BOM or netlist exports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simulation: Option<crate::sim_model::CircuitSimulationSettings>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CadImportReport {
    /// Original board-authored setup and explicit supported mappings; absent in older imports.
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub source_settings: Option<serde_json::Value>,
    pub format: String,
    pub source_version: String,
    pub source_sha256: String,
    pub source_counts: BTreeMap<String, usize>,
    pub findings: Vec<CadImportFinding>,
    /// Original source evidence; retained_on_board records physical retention,
    /// never electrical net assignment or net-tie approval.
    /// Coordinates describe the original import, never a subsequently moved part.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub omitted_footprint_copper: Vec<OmittedFootprintCopper>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OmittedFootprintCopper {
    /// True only when the source line is retained as unassigned physical copper.
    #[serde(default, skip_serializing_if = "is_false")]
    pub retained_on_board: bool,
    pub id: String,
    pub finding_code: String,
    pub component_id: String,
    pub refdes: String,
    pub value: String,
    pub source_layer: String,
    pub source_kind: String,
    /// Normalized S-expressions preserve all source fields, including pad nets,
    /// footprint placement and the unsupported graphic's exact parameters.
    pub source_footprint_sexpr: String,
    pub source_item_sexpr: String,
    /// Only straight lines have an exact world-space geometry projection here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_line_mm: Option<SourceCopperLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceCopperLine {
    pub start: [f64; 2],
    pub end: [f64; 2],
    pub width: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CadImportFinding {
    pub code: String,
    pub count: usize,
    pub message: String,
    /// An actual omitted or approximate manufacturing input, not a generic advisory.
    pub blocks_fabrication: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectLibrary {
    #[serde(default)]
    pub components: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub footprints: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourcingPlan {
    pub board_quantity: u32,
    pub selections: BTreeMap<ComponentInstancePath, SourcingSelection>,
    /// Reviewed zero-angle corrections between a footprint and the supplier's
    /// assembly model of one catalog part. Rotation in the CPL is only as good
    /// as these; an assembled part without one is reported unverified.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotation_reviews: Vec<RotationReview>,
}

/// Supplier rotation correction for one (catalog part, footprint) pair.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RotationReview {
    /// Supplier catalog id (e.g. a JLCPCB C number).
    pub candidate_id: String,
    pub footprint_ref: String,
    /// Degrees added to the exported rotation, counter-clockwise.
    pub rotation_offset_deg: i32,
    /// "verified" once someone has compared the supplier's placement preview;
    /// anything else keeps the part listed as unverified.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AssemblyMethod {
    Jlcpcb,
    /// Bought and fitted by hand: purchased, but not in the assembler's BOM/CPL.
    Hand,
    /// Not a purchased component at all (mounting hole, wire land, test pad).
    /// Excluded from BOM and CPL; the exclusion carries a reason.
    NotAssembled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourcingSelection {
    /// Snapshot guards: invalidate selection when value/footprint changes.
    pub expected_value: String,
    pub expected_footprint: String,
    pub method: AssemblyMethod,
    pub candidate_id: Option<String>,
    pub catalog_revision: String,
    /// Content fingerprint of the chosen catalog entry. A later catalog
    /// revision invalidates this selection only if this entry changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_fingerprint: Option<String>,
    /// Why a `not_assembled` part is left out; required for that method.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusion_reason: Option<String>,
}

impl Project {
    /// An empty project with the given id, used as the base for struct-update
    /// syntax (`Project { schematic, ..Project::new("p") }`). Adding a field to
    /// `Project` then does not break every construction site.
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            ..Self::default()
        }
    }
}

/// Hierarchical storage with a temporary flat compatibility view.
/// Existing callers use the flat fields; serde materializes them from the top
/// module on load and folds them into it on save, without serializing a duplicate.
#[derive(Debug, Clone)]
pub struct Schematic {
    pub top_module_id: String,
    pub modules: BTreeMap<String, SchematicModule>,
    pub components: Vec<Component>,
    pub nets: Vec<Net>,
    pub layout: SchematicLayout,
}

pub const IMPLICIT_TOP_MODULE_ID: &str = "module-top";

/// Stable identity of one concrete component occurrence in the module tree.
/// Its canonical string form is `/top/(i/<instance-id>)*/c/<component-id>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ComponentInstancePath {
    instance_ids: Vec<String>,
    component_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ComponentPathError {
    #[error("component instance path must use canonical /top/.../c/... format")]
    InvalidFormat,
    #[error(
        "component instance path segments must be non-empty and contain no control characters"
    )]
    InvalidSegment,
    #[error("component instance path contains an invalid percent escape")]
    InvalidEscape,
    #[error("component instance path must be canonical")]
    NonCanonical,
}

impl ComponentInstancePath {
    pub fn new(
        instance_ids: impl IntoIterator<Item = String>,
        component_id: impl Into<String>,
    ) -> Result<Self, ComponentPathError> {
        let instance_ids: Vec<String> = instance_ids.into_iter().collect();
        let component_id = component_id.into();
        for segment in instance_ids.iter().chain(std::iter::once(&component_id)) {
            validate_component_path_segment(segment)?;
        }
        Ok(Self {
            instance_ids,
            component_id,
        })
    }

    pub fn instance_ids(&self) -> &[String] {
        &self.instance_ids
    }

    pub fn component_id(&self) -> &str {
        &self.component_id
    }

    pub fn parse(value: &str) -> Result<Self, ComponentPathError> {
        let segments: Vec<&str> = value.split('/').collect();
        if segments.len() < 4 || !segments[0].is_empty() || segments[1] != "top" {
            return Err(ComponentPathError::InvalidFormat);
        }

        let mut instance_ids = Vec::new();
        let mut index = 2;
        while index < segments.len() {
            let kind = segments[index];
            let Some(encoded) = segments.get(index + 1) else {
                return Err(ComponentPathError::InvalidFormat);
            };
            let decoded = percent_decode_segment(encoded)?;
            match kind {
                "i" => instance_ids.push(decoded),
                "c" if index + 2 == segments.len() => {
                    let path = Self::new(instance_ids, decoded)?;
                    if path.to_string() != value {
                        return Err(ComponentPathError::NonCanonical);
                    }
                    return Ok(path);
                }
                _ => return Err(ComponentPathError::InvalidFormat),
            }
            index += 2;
        }
        Err(ComponentPathError::InvalidFormat)
    }
}

impl fmt::Display for ComponentInstancePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "/top")?;
        for instance_id in &self.instance_ids {
            write!(formatter, "/i/{}", percent_encode_segment(instance_id))?;
        }
        write!(
            formatter,
            "/c/{}",
            percent_encode_segment(&self.component_id)
        )
    }
}

impl Serialize for ComponentInstancePath {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for ComponentInstancePath {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(serde::de::Error::custom)
    }
}

fn validate_component_path_segment(segment: &str) -> Result<(), ComponentPathError> {
    if segment.is_empty() || segment.chars().any(char::is_control) {
        return Err(ComponentPathError::InvalidSegment);
    }
    Ok(())
}

pub(crate) fn percent_encode_segment(segment: &str) -> String {
    let mut encoded = String::new();
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push_str(&format!("{byte:02X}"));
        }
    }
    encoded
}

fn percent_decode_segment(segment: &str) -> Result<String, ComponentPathError> {
    let mut bytes = Vec::with_capacity(segment.len());
    let source = segment.as_bytes();
    let mut index = 0;
    while index < source.len() {
        if source[index] == b'%' {
            let Some(hex) = source.get(index + 1..index + 3) else {
                return Err(ComponentPathError::InvalidEscape);
            };
            let hex = std::str::from_utf8(hex).map_err(|_| ComponentPathError::InvalidEscape)?;
            bytes.push(u8::from_str_radix(hex, 16).map_err(|_| ComponentPathError::InvalidEscape)?);
            index += 3;
        } else {
            bytes.push(source[index]);
            index += 1;
        }
    }
    let decoded = String::from_utf8(bytes).map_err(|_| ComponentPathError::InvalidEscape)?;
    validate_component_path_segment(&decoded)?;
    Ok(decoded)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchematicModule {
    pub id: String,
    pub name: String,
    /// Incremented once for each successful ChangeSet that changes this module's port interface.
    #[serde(default = "default_interface_version")]
    pub interface_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<ModulePort>,
    #[serde(default)]
    pub components: Vec<Component>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instances: Vec<ModuleInstance>,
    #[serde(default)]
    pub nets: Vec<HierarchicalNet>,
    #[serde(default)]
    pub layout: ModuleLayout,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleInstance {
    pub id: String,
    pub refdes: String,
    pub module_id: String,
    /// The child interface version this instance was explicitly accepted against.
    #[serde(default = "default_interface_version")]
    pub expected_interface_version: u32,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, String>,
}

fn default_interface_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModulePort {
    pub id: String,
    pub name: String,
    pub direction: PortDirection,
    pub signal_type: SignalType,
    pub width: u32,
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortDirection {
    Input,
    Output,
    Bidirectional,
    PowerIn,
    PowerOut,
    Passive,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalType {
    Digital,
    Analog,
    Clock,
    Reset,
    Power,
    Ground,
    Unspecified,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NetEndpoint {
    ComponentPin {
        component_id: String,
        pin: String,
    },
    InstancePort {
        instance_id: String,
        port_id: String,
        #[serde(default, skip_serializing_if = "PortSelection::is_whole")]
        selection: PortSelection,
    },
    ModulePort {
        port_id: String,
        #[serde(default, skip_serializing_if = "PortSelection::is_whole")]
        selection: PortSelection,
    },
}

/// Inclusive, ascending bus selection. Omitted selections are the complete port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PortSelection {
    #[default]
    Whole,
    Bit {
        index: u32,
    },
    Range {
        start: u32,
        end: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PortSelectionError {
    #[error("port selection range must be ascending")]
    DescendingRange,
    #[error("port selection is outside width {width}")]
    OutOfBounds { width: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PortBitIdentity {
    pub endpoint: String,
    pub index: u32,
}

impl PortSelection {
    pub fn is_whole(&self) -> bool {
        matches!(self, Self::Whole)
    }

    pub fn expand(&self, width: u32) -> Result<Vec<u32>, PortSelectionError> {
        let bits = match self {
            Self::Whole => 0..width,
            Self::Bit { index } => {
                if *index >= width {
                    return Err(PortSelectionError::OutOfBounds { width });
                }
                *index..(*index + 1)
            }
            Self::Range { start, end } => {
                if start > end {
                    return Err(PortSelectionError::DescendingRange);
                }
                if *end >= width {
                    return Err(PortSelectionError::OutOfBounds { width });
                }
                *start..(*end + 1)
            }
        };
        Ok(bits.collect())
    }
}

impl NetEndpoint {
    /// Expand a typed endpoint into stable, ascending bit identities.
    /// Component pins deliberately remain scalar and therefore return no bus bits.
    pub fn expand_port_bits(&self, width: u32) -> Result<Vec<PortBitIdentity>, PortSelectionError> {
        let (endpoint, selection) = match self {
            Self::InstancePort {
                instance_id,
                port_id,
                selection,
            } => (format!("instance:{instance_id}:{port_id}"), selection),
            Self::ModulePort { port_id, selection } => (format!("module:{port_id}"), selection),
            Self::ComponentPin { .. } => return Ok(vec![]),
        };
        selection.expand(width).map(|bits| {
            bits.into_iter()
                .map(|index| PortBitIdentity {
                    endpoint: endpoint.clone(),
                    index,
                })
                .collect()
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HierarchicalNet {
    pub name: String,
    #[serde(default)]
    pub endpoints: Vec<NetEndpoint>,
}

/// Presentation only. Each entry references a definition, never an instance path.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SheetFolder {
    pub name: String,
    pub module_ids: Vec<String>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SheetNavigation {
    pub folders: Vec<SheetFolder>,
    pub unfiled: Vec<String>,
}

impl SheetNavigation {
    fn empty(&self) -> bool {
        self.folders.is_empty() && self.unfiled.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchematicLayout {
    /// Stored on the top sheet. Empty for archives created before virtual folders.
    #[serde(default, skip_serializing_if = "SheetNavigation::empty")]
    pub sheet_navigation: SheetNavigation,
    /// Placed unit numbers from the component's pinned library symbol. Only
    /// placement is stored here: pin partitions, names and geometry live in the library.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub symbol_units: BTreeMap<String, Vec<u32>>,
    /// Component id -> where that symbol sits on the sheet.
    #[serde(default)]
    pub components: BTreeMap<String, SymbolPlacement>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub instances: BTreeMap<String, ModuleInstancePlacement>,
    /// Legacy net name -> operator-adjusted wire route. This is read only to
    /// migrate saved projects created before authored wire polylines existed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub routes: BTreeMap<String, WireRoute>,
    /// Stable label key -> operator-adjusted label position.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, WirePoint>,
    /// Legacy named-stub presentation input. On the next read or edit the API
    /// turns each stub into an ordinary `netlabel:*` object plus an authored
    /// wire, then clears this set. New code must create those geometric figures
    /// directly; a power-port glyph is the only remaining generated label.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub label_nets: BTreeSet<String>,
    /// Keys of free-standing net labels drawn mirrored: text to the left of
    /// the anchor instead of the right. Presentation only — the anchor, and so
    /// the connection, does not move.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub label_mirrors: BTreeSet<String>,
    /// Pins ("<component_id>:<pin>") deliberately left unconnected, drawn
    /// with a no-connect cross. ERC does not report these as unused pins, and
    /// reports one that has something connected after all.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub no_connects: BTreeSet<String>,
    /// Paper the sheet is drawn on. Absent = no border (an endless sheet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<SchematicPage>,
    /// Drawings that annotate the sheet without being part of the circuit:
    /// boxes around a functional block, notes beside it. Keyed by a stable id
    /// so one operator's edit does not renumber another's, and ordered by that
    /// key, which is also the order they are painted in.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub annotations: BTreeMap<String, SheetAnnotation>,
    /// Legacy endpoint-pair wires. This is read only to migrate saved projects
    /// created before authored wire polylines existed.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub wire_links: BTreeSet<(String, String)>,
    /// The lines on the drawing, as the operator drew them.
    ///
    /// These are the connections themselves, not a picture of them: what a wire
    /// touches is what decides the netlist. Legacy `routes` and `wire_links`
    /// are frozen into these polylines before a sheet reaches the editor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wires: Vec<SchematicWire>,
}

/// Library authoring input: every physical pin belongs to exactly one unit.
/// The resolved pin records and geometry are persisted in the library definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolUnitDefinition {
    pub id: String,
    pub name: String,
    pub pins: Vec<String>,
}

pub fn symbol_unit_key(component_id: &str, unit_id: &str) -> String {
    format!("symbol-unit:{component_id}:{unit_id}")
}

/// One line on the drawing: a polyline in sheet coordinates.
///
/// Two points is a straight run; more is a run with corners. The id is stable
/// so an edit names the line it means rather than an index that shifts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SchematicWire {
    pub id: String,
    pub points: Vec<WirePoint>,
}

/// One legacy endpoint-pair connection, with its ends in storage order.
///
/// New code must create `SchematicWire` geometry instead. This helper remains
/// solely for reading and converting older project files.
pub fn wire_link(a: impl Into<String>, b: impl Into<String>) -> (String, String) {
    let (a, b) = (a.into(), b.into());
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

impl Default for SchematicLayout {
    /// A4 is the default sheet size, matching the preset a new sheet opens
    /// to in the editor's page-size picker.
    fn default() -> Self {
        Self {
            sheet_navigation: SheetNavigation::default(),
            symbol_units: BTreeMap::new(),
            components: BTreeMap::new(),
            instances: BTreeMap::new(),
            routes: BTreeMap::new(),
            labels: BTreeMap::new(),
            label_nets: BTreeSet::new(),
            label_mirrors: BTreeSet::new(),
            no_connects: BTreeSet::new(),
            page: Some(SchematicPage {
                name: "A4".to_string(),
                width_mm: 297.0,
                height_mm: 210.0,
            }),
            annotations: BTreeMap::new(),
            wire_links: BTreeSet::new(),
            wires: Vec::new(),
        }
    }
}

/// A drawing on the sheet that carries no connectivity — the schematic
/// equivalent of a pencil note in the margin. Nothing reads these: they are not
/// in the netlist, no design-check rule fires on them, and export ignores them.
/// They exist so the sheet can say what the wires cannot ("USB front end",
/// "populate R7 only for 5 V").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SheetAnnotation {
    /// Axis-aligned box, drawn as an outline so it never hides the circuit it
    /// is drawn around. `x`/`y` is the top-left corner; width and height are
    /// kept positive by the editor, whichever way the box was dragged out.
    Rect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        /// Solid reads as a boundary, dashed as a grouping — the usual
        /// schematic convention for "these parts belong together".
        #[serde(default)]
        stroke: StrokeStyle,
        #[serde(default = "default_annotation_stroke_width")]
        stroke_width: f64,
    },
    /// Free text anchored at its baseline start.
    Text {
        x: f64,
        y: f64,
        text: String,
        #[serde(default = "default_annotation_font_size")]
        font_size: f64,
    },
    /// A run of wire the operator drew and ended in open sheet, kept as the
    /// drawing it is. It joins nothing: a net here connects two endpoints or it
    /// does not exist, and the far end of this one landed on neither a pin nor
    /// a terminal. Filed with the annotations because that is exactly what it
    /// is — something on the sheet that the netlist, the design check and every
    /// export deliberately do not see.
    ///
    /// Points are sheet coordinates, at least two, already orthogonal: the
    /// route as it was drawn. They do not follow the pin the run started from,
    /// so moving that part leaves this line where it was put.
    Wire {
        points: Vec<WirePoint>,
        #[serde(default)]
        stroke: StrokeStyle,
        #[serde(default = "default_annotation_stroke_width")]
        stroke_width: f64,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeStyle {
    #[default]
    Solid,
    Dashed,
}

/// Both defaults exist so a sheet drawn before annotations carried any style
/// still loads, and reads the way it did.
fn default_annotation_stroke_width() -> f64 {
    1.4
}

fn default_annotation_font_size() -> f64 {
    13.0
}

pub type ModuleLayout = SchematicLayout;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleInstancePlacement {
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
}

impl Default for Schematic {
    fn default() -> Self {
        let layout = SchematicLayout::default();
        let module = SchematicModule {
            id: IMPLICIT_TOP_MODULE_ID.to_string(),
            name: "Top".to_string(),
            interface_version: default_interface_version(),
            description: None,
            ports: vec![],
            components: vec![],
            instances: vec![],
            nets: vec![],
            layout: layout.clone(),
        };
        Self {
            top_module_id: IMPLICIT_TOP_MODULE_ID.to_string(),
            modules: BTreeMap::from([(IMPLICIT_TOP_MODULE_ID.to_string(), module)]),
            components: vec![],
            nets: vec![],
            layout,
        }
    }
}

impl Schematic {
    /// Folds edits made through the temporary flat compatibility view into the
    /// top module while retaining hierarchy-only endpoints and nets.
    pub fn synchronize_top_module_from_legacy_view(&mut self) {
        if let Some(top) = self.modules.get_mut(&self.top_module_id) {
            merge_legacy_view_into_module(top, &self.components, &self.nets, &self.layout);
        }
    }

    /// Refreshes the temporary flat compatibility projection from the current
    /// top module after a hierarchy-aware edit.
    pub fn synchronize_legacy_view_from_top(&mut self) {
        if let Some(top) = self.modules.get(&self.top_module_id) {
            let (components, nets, layout) = module_to_legacy_view(top);
            self.components = components;
            self.nets = nets;
            self.layout = layout;
        }
    }
}

impl Serialize for Schematic {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        #[derive(Serialize)]
        struct StoredSchematic {
            top_module_id: String,
            modules: BTreeMap<String, SchematicModule>,
            components: Vec<Component>,
            nets: Vec<Net>,
            layout: SchematicLayout,
        }

        let mut modules = self.modules.clone();
        if let Some(top) = modules.get_mut(&self.top_module_id) {
            merge_legacy_view_into_module(top, &self.components, &self.nets, &self.layout);
        }

        StoredSchematic {
            top_module_id: self.top_module_id.clone(),
            modules,
            components: self.components.clone(),
            nets: self.nets.clone(),
            layout: self.layout.clone(),
        }
        .serialize(serializer)
    }
}

/// Decide the net a wiring gesture lands on, from the flat compatibility view.
/// The backend owns this so the editor and the API/MCP agree on names: joining
/// a pin already on a net joins that net; a free pin takes the requested name
/// if it is unused, otherwise the next free `NET{n}`.
pub fn resolve_net_name_for_pins(
    schematic: &Schematic,
    pin_a: &str,
    pin_b: &str,
    requested_net_name: Option<&str>,
) -> String {
    let existing_names = schematic
        .nets
        .iter()
        .map(|net| net.name.as_str())
        .collect::<std::collections::HashSet<_>>();
    let net_of = |pin: &str| {
        schematic
            .nets
            .iter()
            .find(|net| net.pins.iter().any(|existing| existing == pin))
            .map(|net| net.name.clone())
    };

    let net_a = net_of(pin_a);
    let net_b = net_of(pin_b);

    if let (Some(name_a), Some(_name_b)) = (&net_a, &net_b) {
        return name_a.clone();
    }

    if let Some(name) = net_a.or(net_b) {
        return name;
    }

    if let Some(requested) = requested_net_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        if !existing_names.contains(requested) {
            return requested.to_string();
        }
    }

    let mut index = 1;
    while existing_names.contains(format!("NET{index}").as_str()) {
        index += 1;
    }
    format!("NET{index}")
}

fn merge_legacy_view_into_module(
    top: &mut SchematicModule,
    components: &[Component],
    nets: &[Net],
    layout: &SchematicLayout,
) {
    let preserved_endpoints: BTreeMap<String, Vec<NetEndpoint>> = top
        .nets
        .iter()
        .map(|net| {
            (
                net.name.clone(),
                net.endpoints
                    .iter()
                    .filter(|endpoint| !matches!(endpoint, NetEndpoint::ComponentPin { .. }))
                    .cloned()
                    .collect(),
            )
        })
        .collect();
    top.components = components.to_vec();
    let flat_net_names: HashSet<&str> = nets.iter().map(|net| net.name.as_str()).collect();
    let mut top_nets: Vec<HierarchicalNet> = nets
        .iter()
        .map(|net| HierarchicalNet {
            name: net.name.clone(),
            endpoints: net
                .pins
                .iter()
                .map(|pin| legacy_pin_to_endpoint(pin))
                .chain(
                    preserved_endpoints
                        .get(&net.name)
                        .into_iter()
                        .flatten()
                        .cloned(),
                )
                .collect(),
        })
        .collect();
    top_nets.extend(
        top.nets
            .iter()
            .filter(|net| {
                !flat_net_names.contains(net.name.as_str())
                    && net
                        .endpoints
                        .iter()
                        .any(|endpoint| !matches!(endpoint, NetEndpoint::ComponentPin { .. }))
            })
            .cloned(),
    );
    top.nets = top_nets;
    top.layout = layout.clone();
}

impl<'de> Deserialize<'de> for Schematic {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct StoredSchematic {
            #[serde(default)]
            top_module_id: Option<String>,
            #[serde(default)]
            modules: Option<BTreeMap<String, SchematicModule>>,
            #[serde(default)]
            components: Vec<Component>,
            #[serde(default)]
            nets: Vec<Net>,
            #[serde(default)]
            layout: SchematicLayout,
        }

        let stored = StoredSchematic::deserialize(deserializer)?;
        if stored.top_module_id.is_some() || stored.modules.is_some() {
            let top_module_id = stored.top_module_id.unwrap_or_default();
            let modules = stored.modules.unwrap_or_default();
            let (components, nets, layout) = modules
                .get(&top_module_id)
                .map(module_to_legacy_view)
                .unwrap_or_default();
            return Ok(Self {
                top_module_id,
                modules,
                components,
                nets,
                layout,
            });
        }

        let module = SchematicModule {
            id: IMPLICIT_TOP_MODULE_ID.to_string(),
            name: "Top".to_string(),
            interface_version: default_interface_version(),
            description: None,
            ports: vec![],
            components: stored.components.clone(),
            instances: vec![],
            nets: stored
                .nets
                .iter()
                .map(|net| HierarchicalNet {
                    name: net.name.clone(),
                    endpoints: net
                        .pins
                        .iter()
                        .map(|pin| legacy_pin_to_endpoint(pin))
                        .collect(),
                })
                .collect(),
            layout: stored.layout.clone(),
        };
        Ok(Self {
            top_module_id: IMPLICIT_TOP_MODULE_ID.to_string(),
            modules: BTreeMap::from([(IMPLICIT_TOP_MODULE_ID.to_string(), module)]),
            components: stored.components,
            nets: stored.nets,
            layout: stored.layout,
        })
    }
}

fn legacy_pin_to_endpoint(pin: &str) -> NetEndpoint {
    let (component_id, pin) = pin.split_once(':').unwrap_or((pin, ""));
    NetEndpoint::ComponentPin {
        component_id: component_id.to_string(),
        pin: pin.to_string(),
    }
}

fn module_to_legacy_view(module: &SchematicModule) -> (Vec<Component>, Vec<Net>, SchematicLayout) {
    let nets = module
        .nets
        .iter()
        .filter_map(|net| {
            let pins: Vec<String> = net
                .endpoints
                .iter()
                .filter_map(|endpoint| match endpoint {
                    NetEndpoint::ComponentPin { component_id, pin } if pin.is_empty() => {
                        Some(component_id.clone())
                    }
                    NetEndpoint::ComponentPin { component_id, pin } => {
                        Some(format!("{}:{}", component_id, pin))
                    }
                    NetEndpoint::InstancePort { .. } | NetEndpoint::ModulePort { .. } => None,
                })
                .collect();
            (!pins.is_empty()).then(|| Net {
                name: net.name.clone(),
                pins,
            })
        })
        .collect();
    (module.components.clone(), nets, module.layout.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    /// Annotations were stored without any style before the tool grew one, so
    /// the style fields have to be optional on the way in or every sheet drawn
    /// until now fails to load.
    fn annotations_stored_without_a_style_load_with_the_default_one() {
        let layout: SchematicLayout = serde_json::from_str(
            r#"{"annotations":{"a":{"kind":"rect","x":0,"y":0,"width":10,"height":10},"b":{"kind":"text","x":1,"y":2,"text":"note"}}}"#,
        )
        .unwrap();

        assert_eq!(
            layout.annotations["a"],
            SheetAnnotation::Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
                stroke: StrokeStyle::Solid,
                stroke_width: 1.4,
            }
        );
        assert_eq!(
            layout.annotations["b"],
            SheetAnnotation::Text {
                x: 1.0,
                y: 2.0,
                text: "note".to_string(),
                font_size: 13.0,
            }
        );
    }

    /// A wire ended in open sheet is kept as a drawing and nothing more. The
    /// point of filing it with the annotations is that it stays out of the
    /// netlist — if it ever reached one it would be a connection nobody drew.
    #[test]
    fn a_wire_annotation_round_trips_and_reaches_no_net() {
        let layout: SchematicLayout = serde_json::from_str(
            r#"{"annotations":{"w":{"kind":"wire","points":[{"x":0,"y":0},{"x":40,"y":0},{"x":40,"y":20}]}}}"#,
        )
        .unwrap();

        assert_eq!(
            layout.annotations["w"],
            SheetAnnotation::Wire {
                points: vec![
                    WirePoint { x: 0.0, y: 0.0 },
                    WirePoint { x: 40.0, y: 0.0 },
                    WirePoint { x: 40.0, y: 20.0 },
                ],
                stroke: StrokeStyle::Solid,
                stroke_width: 1.4,
            }
        );

        // It survives a round trip, and it is still only an annotation: the
        // schematic it belongs to has no net, no pin and nothing to export.
        let encoded = serde_json::to_string(&layout).unwrap();
        let decoded: SchematicLayout = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.annotations["w"], layout.annotations["w"]);

        let mut project = Project::default();
        project
            .schematic
            .modules
            .get_mut(IMPLICIT_TOP_MODULE_ID)
            .expect("implicit top exists")
            .layout = decoded;
        assert!(project.schematic.modules[IMPLICIT_TOP_MODULE_ID]
            .nets
            .is_empty());
        assert!(project.schematic.nets.is_empty());
    }

    #[test]
    fn legacy_flat_schematic_migrates_to_implicit_top_module() {
        let schematic: Schematic = serde_json::from_str(
            r#"{"components":[{"id":"cmp-r1","refdes":"R1","value":"10k","footprint_ref":"R_0603"}],"nets":[{"name":"GND","pins":["cmp-r1:1"]}],"layout":{"routes":{"GND":{"mode":"direct"}}}}"#,
        )
        .unwrap();

        assert_eq!(schematic.top_module_id, IMPLICIT_TOP_MODULE_ID);
        assert_eq!(schematic.components.len(), 1);
        assert_eq!(schematic.modules.len(), 1);
        let top = schematic.modules.get(IMPLICIT_TOP_MODULE_ID).unwrap();
        assert_eq!(top.components[0].id, "cmp-r1");
        assert!(matches!(
            top.nets[0].endpoints[0],
            NetEndpoint::ComponentPin { .. }
        ));

        let serialized = serde_json::to_value(&schematic).unwrap();
        assert_eq!(serialized["components"][0]["id"], "cmp-r1");
        assert_eq!(serialized["nets"][0]["pins"][0], "cmp-r1:1");
        assert_eq!(serialized["top_module_id"], IMPLICIT_TOP_MODULE_ID);
    }

    #[test]
    fn resolve_net_name_joins_existing_net_or_picks_next_free_name() {
        let schematic = Schematic {
            nets: vec![
                Net {
                    name: "GND".to_string(),
                    pins: vec!["cmp-r1:1".to_string()],
                },
                Net {
                    name: "NET1".to_string(),
                    pins: vec!["cmp-r2:1".to_string()],
                },
            ],
            ..Schematic::default()
        };

        // Both pins already joined: keep the first net's name.
        assert_eq!(
            resolve_net_name_for_pins(&schematic, "cmp-r1:1", "cmp-r1:2", Some("SIG")),
            "GND"
        );
        // One pin on a net: that net wins over a requested name.
        assert_eq!(
            resolve_net_name_for_pins(&schematic, "cmp-r1:1", "cmp-r3:1", Some("SIG")),
            "GND"
        );
        // Both free: requested name is honoured when unused.
        assert_eq!(
            resolve_net_name_for_pins(&schematic, "cmp-r3:1", "cmp-r4:1", Some("SIG")),
            "SIG"
        );
        // Both free, requested name taken: next free NET{n}.
        assert_eq!(
            resolve_net_name_for_pins(&schematic, "cmp-r3:1", "cmp-r4:1", Some("NET1")),
            "NET2"
        );
        // Both free, no request: next free NET{n}.
        assert_eq!(
            resolve_net_name_for_pins(&schematic, "cmp-r3:1", "cmp-r4:1", None),
            "NET2"
        );
    }

    #[test]
    fn hierarchical_schematic_serialization_round_trips_deterministically() {
        let mut schematic = Schematic::default();
        schematic.modules.insert(
            "module-led".to_string(),
            SchematicModule {
                id: "module-led".to_string(),
                name: "LED".to_string(),
                interface_version: 1,
                description: Some("indicator".to_string()),
                ports: vec![ModulePort {
                    id: "port-anode".to_string(),
                    name: "ANODE".to_string(),
                    direction: PortDirection::Input,
                    signal_type: SignalType::Digital,
                    width: 1,
                    required: true,
                    description: None,
                }],
                components: vec![],
                instances: vec![],
                nets: vec![],
                layout: ModuleLayout::default(),
            },
        );
        let top = schematic.modules.get_mut(IMPLICIT_TOP_MODULE_ID).unwrap();
        top.instances.push(ModuleInstance {
            id: "inst-led-1".to_string(),
            refdes: "M1".to_string(),
            module_id: "module-led".to_string(),
            expected_interface_version: 1,
            parameters: BTreeMap::new(),
        });
        top.nets.push(HierarchicalNet {
            name: "STATUS".to_string(),
            endpoints: vec![NetEndpoint::InstancePort {
                instance_id: "inst-led-1".to_string(),
                port_id: "port-anode".to_string(),
                selection: PortSelection::Whole,
            }],
        });

        let first = serde_json::to_string(&schematic).unwrap();
        let restored: Schematic = serde_json::from_str(&first).unwrap();
        let second = serde_json::to_string(&restored).unwrap();

        assert_eq!(first, second);
        assert!(matches!(
            restored.modules[IMPLICIT_TOP_MODULE_ID].nets[0].endpoints[0],
            NetEndpoint::InstancePort { .. }
        ));
    }

    #[test]
    fn synchronizing_legacy_view_preserves_top_hierarchy_for_serialization() {
        let mut schematic = Schematic::default();
        let top = schematic.modules.get_mut(IMPLICIT_TOP_MODULE_ID).unwrap();
        top.nets.push(HierarchicalNet {
            name: "STATUS".to_string(),
            endpoints: vec![NetEndpoint::ModulePort {
                port_id: "port-status".to_string(),
                selection: PortSelection::Whole,
            }],
        });

        schematic.synchronize_legacy_view_from_top();
        let restored: Schematic =
            serde_json::from_str(&serde_json::to_string(&schematic).unwrap()).unwrap();

        assert!(restored.nets.is_empty());
        assert!(matches!(
            restored.modules[IMPLICIT_TOP_MODULE_ID].nets[0].endpoints[0],
            NetEndpoint::ModulePort { .. }
        ));
    }

    #[test]
    fn legacy_hierarchy_defaults_interface_versions_and_whole_selection() {
        let schematic: Schematic = serde_json::from_str(r#"{"top_module_id":"top","modules":{"top":{"id":"top","name":"Top","instances":[{"id":"i","refdes":"M1","module_id":"child"}],"nets":[{"name":"N","endpoints":[{"kind":"instance_port","instance_id":"i","port_id":"p"}]}]},"child":{"id":"child","name":"Child"}}}"#).unwrap();
        assert_eq!(schematic.modules["top"].interface_version, 1);
        assert_eq!(
            schematic.modules["top"].instances[0].expected_interface_version,
            1
        );
        assert!(matches!(
            schematic.modules["top"].nets[0].endpoints[0],
            NetEndpoint::InstancePort {
                selection: PortSelection::Whole,
                ..
            }
        ));
    }

    #[test]
    fn bus_selection_expands_in_ascending_bit_order() {
        assert_eq!(PortSelection::Whole.expand(1).unwrap(), vec![0]);
        assert_eq!(PortSelection::Bit { index: 2 }.expand(4).unwrap(), vec![2]);
        assert_eq!(
            PortSelection::Range { start: 1, end: 3 }.expand(4).unwrap(),
            vec![1, 2, 3]
        );
        assert!(PortSelection::Range { start: 3, end: 1 }.expand(4).is_err());
        assert!(PortSelection::Bit { index: 4 }.expand(4).is_err());
    }
}

/// Sheet size, in millimetres, so the editor can draw the paper outline the way
/// a CAD tool does.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchematicPage {
    /// Preset name, e.g. "A4".
    pub name: String,
    pub width_mm: f64,
    pub height_mm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolPlacement {
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub rotation: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WirePoint {
    pub x: f64,
    pub y: f64,
}

/// Legacy route display settings. Converted into `SchematicWire` geometry when
/// an older project is opened; no editor operation should write this model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireRoute {
    /// Router shape the operator picked (e.g. "orthogonal", "direct").
    pub mode: String,
    /// Position of the mid bend, as a fraction of the run.
    #[serde(default)]
    pub mid: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<WirePoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<WirePoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waypoints: Vec<WirePoint>,
}

/// PCB board layout. Historically this only held `footprints` (a placeholder that
/// was never really used); the layout now lives here as first-class domain data so
/// it can be edited via ChangeSet and driven from the API / MCP server.
///
/// Coordinates are in canvas units (10 px per mm), matching the frontend PCB editor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Board {
    /// Exact circular/polygonal profile. Legacy Edge.Cuts traces remain readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<crate::board_outline::BoardOutline>,
    /// Per-side mask growth in canvas units (10 = 1 mm). None keeps the legacy
    /// 0.05 mm expansion; zero is a manufacturer-qualified 1:1 opening.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soldermask_expansion: Option<f64>,
    /// Physical stencil thickness in micrometres. Omit for the assembly profile default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stencil_thickness_um: Option<std::num::NonZeroU16>,
    /// Per-side paste inset on ordinary SMD lands, keyed by occurrence path.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub paste_inset_um: BTreeMap<String, u16>,
    /// Opt-in thermal relief on selected component lands in otherwise solid zones.
    /// Keyed by zone ID, then by schematic occurrence (never by reference prefix).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub thermal_relief_parts: BTreeMap<String, std::collections::BTreeSet<String>>,
    /// Overrides indexed by the exact schematic component occurrence path.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub part_soldermask_expansions: BTreeMap<String, PartSoldermaskExpansion>,
    /// Opt-in manufacturing treatment of optional library outlines. Authored
    /// legend is checked against these limits, never clipped or resized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silkscreen_policy: Option<BoardSilkscreenPolicy>,
    /// Legacy field, kept so older saved projects still deserialize. Unused by the layout.
    #[serde(default)]
    pub footprints: Vec<String>,
    /// Placed footprints on the board, one per schematic component instance.
    #[serde(default)]
    pub parts: Vec<BoardPart>,
    /// Copper (or graphic) segments: routed tracks and board drawings.
    #[serde(default)]
    pub traces: Vec<BoardTrace>,
    /// Layer-transition vias.
    #[serde(default)]
    pub vias: Vec<BoardVia>,
    /// Per-net routing overrides (trace width / via size).
    #[serde(default)]
    pub net_settings: Vec<BoardNetSetting>,
    /// Explicit differential-pair constraints. Older boards omit this.
    #[serde(default)]
    pub diff_pair_constraints: Vec<BoardDiffPairConstraint>,
    /// Copper pours (filled planes) tied to a net, e.g. a GND plane.
    #[serde(default)]
    pub zones: Vec<BoardZone>,
    /// Hierarchical schematic placement territories. Older boards omit this
    /// field and deserialize with no persisted territory bounds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub territories: Vec<BoardTerritory>,
    /// Number of copper layers in the stackup (2..20). Defaults to 2 for older
    /// boards. Layer order: F.Cu, In1.Cu … In(n-2).Cu, B.Cu.
    #[serde(default = "default_layer_count")]
    pub layer_count: usize,
    /// Physical stackup (dielectrics, copper weights, finish). Absent on
    /// boards that never declared one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stackup: Option<crate::stackup::BoardStackup>,
    /// Areas that refuse parts, tracks, vias or pours, each chosen separately.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keepouts: Vec<BoardKeepout>,
    /// Parts that belong together (decoupling at one IC, a gate-drive loop),
    /// with how far apart they may spread.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placement_groups: Vec<PlacementGroup>,
    /// High-current paths and the conditions they must meet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub power_paths: Vec<PowerPath>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dc_analysis_cases: Vec<crate::dc_model::DcAnalysisCase>,
    /// Authored/imported text with portable, font-independent vector geometry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<BoardText>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artworks: Vec<BoardArtwork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_silk: Option<ColorSilk>,
    /// Explicit solder-mask openings, independent of pad-derived windows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mask_graphics: Vec<BoardMaskGraphic>,
    /// Part-owned physical copper with no inferred net or net-tie approval.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copper_graphics: Vec<BoardCopperGraphic>,
    /// Saved native KiCad zone copper. Never regenerate these regions with the
    /// sketch pour engine; invalidate them when their physical inputs change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_zone_fills: Option<ImportedZoneFills>,
    /// The last explicit fill of each native zone, KiCad-style: the editor
    /// draws this until the operator refills, instead of reflowing the pour on
    /// every routing edit. Checks and fabrication output still flood afresh.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zone_fills: Vec<ZoneFillSnapshot>,
    /// The outline an operator drew for a zone, which may reach past the board
    /// edge, KiCad-style. The zone's own `outline` is this cut to the board and
    /// is what every copper consumer uses; this is kept to show and edit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zone_drawn_outlines: Vec<ZoneDrawnOutline>,
    /// Zones whose outline is kept but which pour no copper — KiCad's
    /// unfilled zone, for routing under a planned plane or taking a plane out
    /// while a mistake is fixed. They are not in `zones`, so no fill, check or
    /// fabrication output sees them until they are filled again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unfilled_zones: Vec<BoardZone>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZoneDrawnOutline {
    pub zone_id: String,
    pub outline: Vec<[f64; 2]>,
}

/// A saved native-zone fill. `fingerprint` names the copper, zone and rule
/// inputs it was flooded from; when they differ the fill is out of date.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZoneFillSnapshot {
    pub zone_id: String,
    pub fingerprint: String,
    /// The render pour (outline, knock-outs, thermal spokes) as flooded.
    pub geometry: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartSoldermaskExpansion {
    pub expansion: f64,
    pub footprint_ref: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardCopperGraphic {
    pub id: String,
    pub owner_part_id: String,
    /// Template-side copper layer; resolved with the owner just like its pads.
    pub layer: String,
    pub start: [f64; 2],
    pub end: [f64; 2],
    pub width: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CopperShape {
    pub outline: Vec<[f64; 2]>,
    #[serde(default)]
    pub holes: Vec<Vec<[f64; 2]>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportedZoneFill {
    pub zone_id: String,
    pub priority: u32,
    pub min_thickness: f64,
    pub thermal_gap: f64,
    pub spoke_width: f64,
    pub pad_connection: String,
    pub fill_mode: String,
    pub filled: bool,
    pub boundary: Vec<CopperShape>,
    pub regions: Vec<CopperShape>,
    /// Original settings, boundaries and saved polygons for lossless review.
    pub source_definition: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportedZoneFills {
    pub source_sha256: String,
    pub engine: String,
    pub board_fingerprint: String,
    pub geometry_sha256: String,
    pub zones: Vec<ImportedZoneFill>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtworkStroke {
    pub width: f64,
    pub points: Vec<[f64; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardText {
    pub id: String,
    pub text: String,
    pub shown_text: String,
    pub layer: String,
    /// None = world coordinates; Some = coordinates local to the placed part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_part_id: Option<String>,
    pub position: [f64; 2],
    pub rotation: f64,
    pub size: [f64; 2],
    pub thickness: f64,
    pub mirrored: bool,
    pub bold: bool,
    pub italic: bool,
    pub hidden: bool,
    pub horizontal_justify: i32,
    pub vertical_justify: i32,
    pub role: String,
    pub geometry_engine: String,
    pub strokes: Vec<ArtworkStroke>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardMaskGraphic {
    pub id: String,
    /// "front" or "back"; local template side when attached to a part.
    pub side: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_part_id: Option<String>,
    pub points: Vec<[f64; 2]>,
    pub filled: bool,
    pub width: f64,
}

/// A current path the board must carry (supply → bridge → motor → shunt →
/// return) and the conditions it is judged by. Connectivity and DRC say
/// nothing about current; this is where the current lives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PowerPath {
    pub id: String,
    pub name: String,
    /// Nets that carry the full path current.
    pub nets: Vec<String>,
    /// Continuous current, A.
    pub current_a: f64,
    /// Copper weight, oz/ft², outer and inner layers. Absent = not entered:
    /// the path is then reported unevaluated, never assumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outer_copper_oz: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner_copper_oz: Option<f64>,
    /// Allowed temperature rise of the copper, °C.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_temp_rise_c: Option<f64>,
    /// Allowed voltage drop per net at `current_a`, mV.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_drop_mv: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shunt: Option<ShuntSense>,
}

/// A current-sense resistor and its Kelvin sense connections.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShuntSense {
    pub part_id: String,
    /// The two sense nets, which must reach the shunt's pads themselves rather
    /// than tapping the high-current copper somewhere along it.
    pub sense_nets: Vec<String>,
}

fn default_layer_count() -> usize {
    2
}

/// A design-intent keep-out. What it refuses is chosen per kind, so keeping
/// parts away from a magnetic sensor does not also forbid the GND pour the
/// sensor needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardKeepout {
    pub id: String,
    /// Closed polygon, canvas units.
    pub outline: Vec<[f64; 2]>,
    /// Copper layers it applies to ("front_copper", "in1_copper", …). A part's
    /// side is judged by its outer copper layer; a via by any listed layer.
    pub layers: Vec<String>,
    #[serde(default)]
    pub forbid_parts: bool,
    #[serde(default)]
    pub forbid_traces: bool,
    #[serde(default)]
    pub forbid_vias: bool,
    #[serde(default)]
    pub forbid_pours: bool,
    /// Tallest part allowed on the keep-out's side, in mm from that board
    /// face (an enclosure lid, a heatsink, a mating board). Checked against
    /// the parts' 3D models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_component_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Parts kept within `max_span_mm` of each other (body centres, any pair).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacementGroup {
    pub id: String,
    pub name: String,
    pub part_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_span_mm: Option<f64>,
}

impl Board {
    pub fn has_part_relief(&self, zone_id: &str, path: Option<&str>) -> bool {
        self.thermal_relief_parts.get(zone_id)
            .zip(path)
            .is_some_and(|(paths, key)| paths.contains(key))
    }
}

impl Default for Board {
    fn default() -> Self {
        Self {
            outline: None,
            silkscreen_policy: None,
            soldermask_expansion: None,
            part_soldermask_expansions: BTreeMap::new(),
            stencil_thickness_um: None,
            paste_inset_um: BTreeMap::new(),
            thermal_relief_parts: BTreeMap::new(),
            footprints: Vec::new(),
            parts: Vec::new(),
            traces: Vec::new(),
            vias: Vec::new(),
            net_settings: Vec::new(),
            diff_pair_constraints: Vec::new(),
            zones: Vec::new(),
            territories: Vec::new(),
            layer_count: default_layer_count(),
            stackup: None,
            keepouts: Vec::new(),
            placement_groups: Vec::new(),
            power_paths: Vec::new(),
            dc_analysis_cases: Vec::new(),
            texts: Vec::new(),
            artworks: Vec::new(),
            color_silk: None,
            mask_graphics: Vec::new(),
            copper_graphics: Vec::new(),
            imported_zone_fills: None,
            zone_fills: Vec::new(),
            zone_drawn_outlines: Vec::new(),
            unfilled_zones: Vec::new(),
        }
    }
}

/// Canvas units (10 = 1 mm). Absent on legacy boards, preserving their output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardSilkscreenPolicy {
    pub min_line_width: f64,
    pub mask_clearance: f64,
    pub edge_clearance: f64,
}

impl BoardSilkscreenPolicy {
    pub fn is_valid(&self) -> bool {
        [self.min_line_width, self.mask_clearance, self.edge_clearance]
            .iter()
            .all(|v| v.is_finite())
            && self.min_line_width >= 1.5
            && self.mask_clearance >= 1.0
            && self.edge_clearance >= 2.0
    }
}

/// A concrete module-instance territory on the PCB. `/top` represents direct
/// members of the top module; nested instance chains use `/top/i/<id>...`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardTerritory {
    pub path: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refdes_chain: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub member_component_paths: Vec<ComponentInstancePath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoardTerritoryBounds>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct BoardTerritoryBounds {
    /// Bounds enclose BoardPart placement origins, independent of footprint geometry.
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A copper pour: a polygon on a copper layer, filled and tied to a net. Foreign
/// copper inside it is knocked out by `clearance`; same-net pads/vias connect.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardZone {
    pub id: String,
    /// "front_copper" | "in1_copper" … | "back_copper", within the board stackup.
    pub layer: String,
    /// Net the pour is tied to (usually GND).
    pub net_name: String,
    /// Polygon outline vertices (canvas units), implicitly closed.
    pub outline: Vec<[f64; 2]>,
    /// Gap kept to foreign-net copper (canvas units).
    #[serde(default)]
    pub clearance: f64,
    /// Gap kept between the pour and the board outline (KiCad copper-to-edge).
    /// 0 = fall back to `clearance`.
    #[serde(default)]
    pub edge_clearance: f64,
    /// Connect same-net pads/vias with thermal-relief spokes instead of a solid
    /// flood (eases hand-soldering). Default true.
    #[serde(default = "default_true")]
    pub thermal_relief: bool,
    /// Width of each thermal spoke (canvas units). Default 2.5 (0.25 mm).
    #[serde(default)]
    pub spoke_width: f64,
}

fn default_true() -> bool {
    true
}

/// A footprint placed on the board. `layer` is the board side: "front" or "back".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardPart {
    pub id: String,
    /// Legacy top-level schematic component this placement realizes.
    pub component_id: String,
    /// Canonical concrete component occurrence. When absent, `component_id`
    /// resolves only against a top-level component for legacy board compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component_path: Option<ComponentInstancePath>,
    /// `{component_id}@{occurrence}` — the same stable per-part identity the
    /// schematic's board-part candidates use (`schematic_board_parts`), so the
    /// editor can reconcile a placed part back to its schematic source key and
    /// keep the placed position instead of regenerating it from the schematic
    /// layout. Absent for parts placed before this field existed (fall back to
    /// `component_id` / `component_path` on the client).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_key: Option<String>,
    pub refdes: String,
    pub footprint_ref: String,
    pub x: f64,
    pub y: f64,
    /// Board side: "front" | "back".
    #[serde(default = "default_front")]
    pub layer: String,
    /// Orientation in degrees (0/90/180/270).
    #[serde(default)]
    pub rotation: f64,
    /// Mirrored to the opposite side.
    #[serde(default)]
    pub flipped: bool,
    /// A mechanical position (mounting hole, connector, sensor) the design
    /// depends on. While set, no edit may move, flip, replace or remove the
    /// part; unlocking is its own operation, so it shows in the change history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock: Option<BoardPartLock>,
}

/// Why a placed part is pinned where it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardPartLock {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When set, the part may still move up to this far (mm) from `anchor`,
    /// without rotating or changing side. Absent: it may not move at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance_mm: Option<f64>,
    /// Origin the tolerance is measured from; filled in from the part's
    /// position when the lock is set without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<[f64; 2]>,
}

/// A line or circular arc: a copper track (`net_name` set) or a board drawing (graphics).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardTrace {
    /// tan(signed sweep / 4); positive is clockwise in canvas coordinates.
    #[serde(default, skip_serializing_if = "BoardTrace::straight")]
    pub bulge: f64,
    pub id: String,
    /// e.g. "front_copper" | "back_copper" | "board_outline" | "silkscreen".
    pub layer: String,
    pub width: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_name: Option<String>,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardVia {
    pub id: String,
    pub x: f64,
    pub y: f64,
    /// Copper annular ring outer diameter (canvas units).
    #[serde(default)]
    pub diameter: f64,
    /// Drill (hole) diameter (canvas units).
    #[serde(default)]
    pub drill: f64,
    /// Net this via belongs to (shown in the editor, KiCad-style).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_name: Option<String>,
    /// Layer span, per-layer lands and hole treatment. Absent: a plain
    /// through via joining every copper layer, as every board stored before
    /// HDI vias were supported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<ViaStack>,
}

/// KiCad-style via construction class. Only `Through` drills the whole board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViaKind {
    Through,
    Blind,
    Buried,
    Micro,
}

/// How a via is built: which copper layers its plated barrel joins, its land
/// on each of them, and how the hole is finished.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViaStack {
    pub kind: ViaKind,
    /// First and last copper layer the barrel joins (`front_copper`,
    /// `in<N>_copper`, `back_copper`), ordered from the front.
    pub start_layer: String,
    pub end_layer: String,
    /// Land diameter on layers where it differs from `BoardVia::diameter`
    /// (canvas units). Layers outside the span carry no land.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layer_diameters: BTreeMap<String, f64>,
    /// Hole filled (resin or copper) / capped over, as specified by the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filling: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capping: Option<bool>,
}

/// Position of a copper layer from the front: `front_copper` is 0, `inN_copper`
/// is N and `back_copper` is last. Back is ordered after every inner layer
/// without knowing the stackup, so spans compare correctly at any layer count.
pub fn copper_layer_order(layer: &str) -> Option<usize> {
    match layer {
        "front_copper" => Some(0),
        "back_copper" => Some(usize::MAX),
        _ => layer
            .strip_prefix("in")?
            .strip_suffix("_copper")?
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0),
    }
}

impl BoardVia {
    /// Inclusive span of copper layers joined, as `copper_layer_order` values.
    pub fn layer_span(&self) -> (usize, usize) {
        match &self.stack {
            None => (0, usize::MAX),
            Some(stack) => {
                let a = copper_layer_order(&stack.start_layer).unwrap_or(0);
                let b = copper_layer_order(&stack.end_layer).unwrap_or(usize::MAX);
                (a.min(b), a.max(b))
            }
        }
    }

    /// Does the via barrel carry copper on this layer? Non-copper layers never.
    pub fn connects_layer(&self, layer: &str) -> bool {
        let Some(order) = copper_layer_order(layer) else {
            return false;
        };
        let (start, end) = self.layer_span();
        (start..=end).contains(&order)
    }

    /// Drilled from the front copper to the back copper.
    pub fn is_through(&self) -> bool {
        self.layer_span() == (0, usize::MAX)
    }

    /// Land diameter on `layer`; zero where the via does not reach.
    pub fn diameter_on(&self, layer: &str) -> f64 {
        if !self.connects_layer(layer) {
            return 0.0;
        }
        self.stack
            .as_ref()
            .and_then(|s| s.layer_diameters.get(layer).copied())
            .unwrap_or(self.diameter)
    }

    /// Largest land on any layer: the conservative footprint for bounds.
    pub fn max_diameter(&self) -> f64 {
        self.stack
            .as_ref()
            .map(|s| s.layer_diameters.values().copied().fold(self.diameter, f64::max))
            .unwrap_or(self.diameter)
    }

    /// Copper layers both vias reach.
    pub fn shares_layer_with(&self, other: &BoardVia) -> bool {
        let (a0, a1) = self.layer_span();
        let (b0, b1) = other.layer_span();
        a0 <= b1 && b0 <= a1
    }

    /// Do the two drilled barrels pass through a common dielectric? Stacked
    /// microvias that only meet on one shared land layer do not.
    pub fn drill_overlaps(&self, other: &BoardVia) -> bool {
        let (a0, a1) = self.layer_span();
        let (b0, b1) = other.layer_span();
        a0 < b1 && b0 < a1
    }

    /// The copper layers on which both vias carry a land.
    pub fn shared_layers<'a>(&self, other: &BoardVia, layers: &'a [String]) -> Vec<&'a str> {
        layers
            .iter()
            .map(String::as_str)
            .filter(|l| self.connects_layer(l) && other.connects_layer(l))
            .collect()
    }
}

/// Copper layer names of a board, front to back.
pub fn copper_layer_names(layer_count: usize) -> Vec<String> {
    let n = layer_count.max(2);
    let mut layers = vec!["front_copper".to_string()];
    layers.extend((1..n - 1).map(|i| format!("in{i}_copper")));
    layers.push("back_copper".to_string());
    layers
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardNetSetting {
    pub net_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_diameter: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_drill: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardDiffPairConstraint {
    pub id: String,
    pub plus_net: String,
    pub minus_net: String,
    #[serde(default = "default_diff_pair_impedance")]
    pub target_impedance_ohms: f64,
    /// Edge-to-edge pair spacing in canvas units (10 = 1 mm).
    pub spacing: f64,
    #[serde(default = "default_diff_pair_skew")]
    pub max_skew: f64,
    #[serde(default)]
    pub length_tolerance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_layer: Option<String>,
}

fn default_diff_pair_impedance() -> f64 {
    90.0
}
fn default_diff_pair_skew() -> f64 {
    5.0
}

fn default_front() -> String {
    "front".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Component {
    pub id: String,
    pub refdes: String,
    pub value: String,
    pub footprint_ref: Option<String>,
    #[serde(default)]
    pub symbol_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Net {
    pub name: String,
    pub pins: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConstraintSet {
    pub rules: Vec<String>,
}

/// Order intent only. This does not establish manufacturing capability.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViaInPadPlan {
    #[default]
    Unspecified,
    CopperFilledPlanarized,
    EpoxyFilledCapped,
    Both,
}

impl ViaInPadPlan {
    fn unspecified(&self) -> bool {
        *self == Self::Unspecified
    }

    pub fn covers(self, laser: bool) -> bool {
        matches!((self, laser), (Self::Both, _) | (Self::CopperFilledPlanarized, true) | (Self::EpoxyFilledCapped, false))
    }
}

fn via_approval_key(key: &str) -> bool {
    key.starts_with("via-in-pad-v1:") || key.strip_prefix("via-in-pad-process-v1:")
        .is_some_and(|digest| digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A recorded manufacturer process qualification for an exact site or process scope. Never a
/// waiver for clearance, topology, or annular-ring violations.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DfmProcessApproval {
    pub geometry_key: String,
    pub process: DfmViaProcess,
    pub evidence: String,
    pub reviewed_by: String,
}

/// Explicit project-owner acceptance, independent of manufacturer qualification.
/// Limited to the recorded site or process scope and required hole treatment.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DfmOwnerProcessAcceptance {
    pub geometry_key: String,
    pub process: DfmViaProcess,
    pub reason: String,
    pub accepted_by: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DfmViaProcess {
    EpoxyFilledCapped,
    CopperFilledPlanarized,
}

/// PCB design-rule configuration (clearances, via sizes, track widths). All
/// values are in canvas units (10 units = 1 mm). The JLCPCB defaults reflect
/// their standard 2-layer capability (JLCPCB Capability Class 6).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesignRulesConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fabrication_profile: Option<crate::fabrication::FabricationProfile>,
    /// Manufacturing/assembly checks calibrated against JLCDFM in October 2026.
    /// Legacy false remains readable, but fabrication requires enabled checks.
    /// Independent of electrical clearance and of the ordered via-fill process.
    #[serde(default)]
    pub jlcdfm_assembly_checks: bool,
    // Keep canonical legacy archives and project revisions byte-identical.
    #[serde(default, skip_serializing_if = "ViaInPadPlan::unspecified")]
    pub via_in_pad_plan: ViaInPadPlan,
    /// Submit an ENIG build-up specification derived from the HDI profile.
    /// This does not populate or override the physical stackup.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hdi_enig_requirements: bool,
    /// Worst-case radial drill registration and radius error relative to the SMD land.
    /// Millimetres. None preserves legacy nominal-only checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_in_pad_tolerance_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dfm_process_approvals: Vec<DfmProcessApproval>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dfm_owner_process_acceptances: Vec<DfmOwnerProcessAcceptance>,
    /// Preset name, e.g. "JLCPCB 2-layer" or "Custom".
    #[serde(default = "default_preset_name")]
    pub preset: String,
    /// Sequential build-up steps per face. Kept when copper values are customized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdi_steps: Option<usize>,
    // ── Clearances (canvas units) ──
    /// Minimum copper-to-copper clearance between different nets (track-track, track-pad).
    #[serde(default = "default_clearance")]
    pub min_clearance: f64,
    /// Minimum copper-to-board-edge clearance.
    #[serde(default = "default_edge_clearance")]
    pub min_edge_clearance: f64,
    /// Minimum via-to-via clearance (edge-to-edge between barrels).
    #[serde(default = "default_via_clearance")]
    pub min_via_clearance: f64,
    /// Minimum drilled-hole edge spacing between vias, including the same net.
    /// Separate from copper clearance; JLCPCB specifies 0.20 mm.
    #[serde(default = "default_via_clearance")]
    pub min_via_hole_clearance: f64,
    /// Minimum via-to-track clearance (barrel edge to track edge).
    #[serde(default = "default_via_clearance")]
    pub min_via_track_clearance: f64,
    /// Minimum via-to-pad clearance (barrel edge to pad edge).
    #[serde(default = "default_via_clearance")]
    pub min_via_pad_clearance: f64,
    /// Minimum track-to-pad clearance (track edge to SMD pad edge). Fabs allow
    /// this tighter than track-to-track on some stackups (JLCPCB multilayer:
    /// 0.1 mm). Absent means `min_clearance`, so older projects are judged
    /// exactly as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_pad_track_clearance: Option<f64>,
    /// Minimum track-to-plated-through-hole-pad clearance. Fabs ask more room
    /// here than for SMD pads (JLCPCB: 0.28 mm). Absent means the SMD
    /// pad-to-track clearance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_pth_track_clearance: Option<f64>,
    // ── Via geometry ──
    /// Default via annular ring diameter (canvas units).
    #[serde(default = "default_via_diameter")]
    pub default_via_diameter: f64,
    /// Default via drill diameter (canvas units).
    #[serde(default = "default_via_drill")]
    pub default_via_drill: f64,
    /// Minimum via annular ring diameter (canvas units).
    #[serde(default = "default_via_diameter")]
    pub min_via_diameter: f64,
    /// Minimum via drill diameter (canvas units).
    #[serde(default = "default_via_drill")]
    pub min_via_drill: f64,
    // ── Track geometry ──
    /// Minimum track width (canvas units).
    #[serde(default = "default_min_track_width")]
    pub min_track_width: f64,
    /// Default track width (canvas units).
    #[serde(default = "default_track_width")]
    pub default_track_width: f64,
    // ── Pour defaults ──
    /// Default pour clearance to foreign copper (canvas units).
    #[serde(default = "default_pour_clearance")]
    pub default_pour_clearance: f64,
    // ── Source-CAD rules (empty for native projects) ──
    /// Drilled-hole edge to different-net copper on every layer the hole
    /// passes through (KiCad `min_hole_clearance`). Absent: not checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_hole_clearance: Option<f64>,
    /// Component plated-hole land: (land − hole) / 2. Absent: not checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_pth_annular_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub net_classes: Vec<crate::net_classes::NetClass>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub net_class_assignments: Vec<crate::net_classes::NetClassAssignment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub via_size_rules: Vec<crate::net_classes::ViaSizeRule>,
}

/// A field-level explanation of why a design-rule configuration is unsafe to
/// use.  This is deliberately structured so API clients can associate an
/// error with the control that needs correcting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesignRulesViolation {
    pub field: &'static str,
    pub code: &'static str,
    pub message: String,
}

/// Validation failures for a [`DesignRulesConfig`].  A configuration is only
/// usable when this collection is empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesignRulesValidationError {
    pub violations: Vec<DesignRulesViolation>,
}

impl std::fmt::Display for DesignRulesValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid design rules configuration")
    }
}

impl std::error::Error for DesignRulesValidationError {}

impl Default for DesignRulesConfig {
    fn default() -> Self {
        Self::jlcpcb_default()
    }
}

impl DesignRulesConfig {
    /// The clearance a track must keep from a pad of another net: the
    /// plated-through-hole rule for a PTH pad, the pad rule for an SMD pad,
    /// each falling back to the next more general rule when unset.
    pub fn pad_track_clearance(&self, plated: bool) -> f64 {
        let smd = self.min_pad_track_clearance.unwrap_or(self.min_clearance);
        if plated {
            self.min_pth_track_clearance.unwrap_or(smd)
        } else {
            smd
        }
    }

    /// JLCPCB 4-layer capability (multilayer, 1 oz outer copper): track and
    /// space 0.09 mm, track to pad 0.1 mm, track to plated through-hole
    /// 0.28 mm, via 0.45 / 0.25 mm without surcharge.
    pub fn jlcpcb_four_layer() -> Self {
        Self {
            preset: "JLCPCB 4-layer".to_string(),
            min_track_width: 0.9,
            min_clearance: 0.9,                 // 0.09 mm track to track
            min_pad_track_clearance: Some(1.0), // 0.10 mm
            min_pth_track_clearance: Some(2.8), // 0.28 mm
            min_via_diameter: 4.5,
            min_via_drill: 2.5,
            ..Self::jlcpcb_default()
        }
    }

    /// Mechanical through vias retain their own size floor. Laser diameters
    /// are selected only for the adjacent build-up pairs below.
    pub fn jlcpcb_hdi(steps: usize) -> Self {
        Self {
            preset: format!("JLCPCB HDI {steps}-step"),
            hdi_steps: Some(steps),
            min_via_pad_clearance: 1.5,
            min_via_clearance: 1.5,
            min_via_track_clearance: 0.9,
            min_via_hole_clearance: 2.4,
            default_track_width: 0.9,
            jlcdfm_assembly_checks: true,
            ..Self::jlcpcb_four_layer()
        }
    }

    pub fn hdi_core(&self, layers: usize) -> Option<(usize, usize)> {
        let n = self.hdi_steps?;
        ((1..=3).contains(&n) && (2 * n + 2..=20).contains(&layers) && layers % 2 == 0)
            .then(|| (n, layers - 1 - n))
    }

    pub fn via_hole_gap(&self, same: bool) -> f64 {
        if self.hdi_steps.is_some() && same {
            1.3
        } else {
            self.min_via_hole_clearance
        }
    }

    pub fn via_trace_gap(&self, diameter: f64, drill: f64) -> f64 {
        if self.hdi_steps.is_some() {
            self.min_via_track_clearance
                .max(1.5 - (diameter - drill) * 0.5)
        } else {
            self.min_via_track_clearance
        }
    }

    /// JLCPCB 2-layer standard capability (Class 6):
    /// - Min track/clearance: 3.5 mil ≈ 0.089 mm → 0.9 canvas units (round to 1.5 for safety)
    /// - Min via: 0.45 mm outer / 0.3 mm drill → 4.5 / 3.0 canvas units
    /// - Edge clearance: 0.2 mm → 2.0 canvas units
    pub fn jlcpcb_default() -> Self {
        Self {
            jlcdfm_assembly_checks: false,
            fabrication_profile: None,
            via_in_pad_plan: ViaInPadPlan::Unspecified,
            hdi_enig_requirements: false,
            via_in_pad_tolerance_mm: None,
            dfm_process_approvals: Vec::new(),
            dfm_owner_process_acceptances: Vec::new(),
            preset: "JLCPCB 2-layer".to_string(),
            hdi_steps: None,
            min_clearance: 1.5,      // 0.15 mm
            min_edge_clearance: 2.0, // 0.2 mm
            min_via_clearance: 2.0,  // 0.2 mm
            min_via_hole_clearance: 2.0,
            min_via_track_clearance: 2.0,
            min_via_pad_clearance: 2.0,
            min_pad_track_clearance: None,
            min_pth_track_clearance: None,
            default_via_diameter: 6.0,   // 0.6 mm
            default_via_drill: 3.0,      // 0.3 mm
            min_via_diameter: 5.0,       // 0.5 mm
            min_via_drill: 3.0,          // 0.3 mm
            min_track_width: 1.5,        // 0.15 mm
            default_track_width: 2.0,    // 0.2 mm
            default_pour_clearance: 2.5, // 0.25 mm
            min_hole_clearance: None,
            min_pth_annular_width: None,
            net_classes: Vec::new(),
            net_class_assignments: Vec::new(),
            via_size_rules: Vec::new(),
        }
    }

    /// Verify that the rules are numerically meaningful and internally
    /// consistent before a board, router, or persistent project consumes them.
    pub fn validate(&self) -> Result<(), DesignRulesValidationError> {
        let mut violations = Vec::new();
        if self.via_in_pad_tolerance_mm.is_some_and(|v| !v.is_finite() || v < 0.) {
            violations.push(DesignRulesViolation {
                field: "via_in_pad_tolerance_mm",
                code: "invalid_tolerance",
                message: "Via-in-pad radial tolerance must be finite and nonnegative (mm)".into(),
            });
        }
        if self.hdi_enig_requirements && self.hdi_steps.is_none() {
            violations.push(DesignRulesViolation {
                field: "hdi_enig_requirements", code: "missing_hdi_profile",
                message: "Select an HDI build-up profile first".into(),
            });
        }
        if self.hdi_steps.is_some_and(|n| !(1..=3).contains(&n)) {
            violations.push(DesignRulesViolation {
                field: "hdi_steps",
                code: "invalid_hdi_steps",
                message: "JLCPCB HDI requires 1 to 3 build-up steps per face".into(),
            });
        }

        let mut keys = std::collections::HashSet::new();
        for approval in &self.dfm_process_approvals {
            if !via_approval_key(&approval.geometry_key)
                || approval.evidence.trim().is_empty() || approval.reviewed_by.trim().is_empty()
                || !keys.insert(&approval.geometry_key)
            {
                violations.push(DesignRulesViolation {
                    field: "dfm_process_approvals", code: "invalid_process_approval",
                    message: "Process approval needs a unique current geometry key, evidence and reviewer".into(),
                });
            }
        }
        let mut owner_keys = std::collections::HashSet::new();
        for acceptance in &self.dfm_owner_process_acceptances {
            if !via_approval_key(&acceptance.geometry_key)
                || acceptance.reason.trim().is_empty()
                || acceptance.accepted_by.trim().is_empty()
                || !owner_keys.insert(&acceptance.geometry_key)
            {
                violations.push(DesignRulesViolation {
                    field: "dfm_owner_process_acceptances", code: "invalid_owner_process_acceptance",
                    message: "Designer acceptance needs a unique geometry key, reason and accepting person".into(),
                });
            }
        }
        if self.preset.trim().is_empty() {
            violations.push(DesignRulesViolation {
                field: "preset",
                code: "must_not_be_blank",
                message: "preset must not be blank".to_string(),
            });
        }

        for (field, value) in [
            ("min_clearance", self.min_clearance),
            ("min_edge_clearance", self.min_edge_clearance),
            ("min_via_clearance", self.min_via_clearance),
            ("min_via_hole_clearance", self.min_via_hole_clearance),
            ("min_via_track_clearance", self.min_via_track_clearance),
            ("min_via_pad_clearance", self.min_via_pad_clearance),
            ("default_via_diameter", self.default_via_diameter),
            ("default_via_drill", self.default_via_drill),
            ("min_via_diameter", self.min_via_diameter),
            ("min_via_drill", self.min_via_drill),
            ("min_track_width", self.min_track_width),
            ("default_track_width", self.default_track_width),
            ("default_pour_clearance", self.default_pour_clearance),
        ] {
            if !value.is_finite() {
                violations.push(DesignRulesViolation {
                    field,
                    code: "must_be_finite",
                    message: format!("{field} must be finite"),
                });
            } else if value <= 0.0 {
                violations.push(DesignRulesViolation {
                    field,
                    code: "must_be_positive",
                    message: format!("{field} must be greater than zero"),
                });
            }
        }

        validate_at_least(
            &mut violations,
            "default_via_diameter",
            self.default_via_diameter,
            "min_via_diameter",
            self.min_via_diameter,
        );
        validate_at_least(
            &mut violations,
            "default_via_drill",
            self.default_via_drill,
            "min_via_drill",
            self.min_via_drill,
        );
        validate_at_least(
            &mut violations,
            "default_track_width",
            self.default_track_width,
            "min_track_width",
            self.min_track_width,
        );
        // A pour is copper too, so its default isolation must never undercut
        // the project's general copper clearance.
        validate_at_least(
            &mut violations,
            "default_pour_clearance",
            self.default_pour_clearance,
            "min_clearance",
            self.min_clearance,
        );
        validate_strictly_less_than(
            &mut violations,
            "default_via_drill",
            self.default_via_drill,
            "default_via_diameter",
            self.default_via_diameter,
        );
        validate_strictly_less_than(
            &mut violations,
            "min_via_drill",
            self.min_via_drill,
            "min_via_diameter",
            self.min_via_diameter,
        );

        let mut optional: Vec<(&'static str, Option<f64>)> = vec![
            ("min_pad_track_clearance", self.min_pad_track_clearance),
            ("min_pth_track_clearance", self.min_pth_track_clearance),
            ("min_hole_clearance", self.min_hole_clearance),
            ("min_pth_annular_width", self.min_pth_annular_width),
        ];
        let mut class_names = std::collections::HashSet::new();
        for class in &self.net_classes {
            if class.name.trim().is_empty() || !class_names.insert(class.name.as_str()) {
                violations.push(DesignRulesViolation {
                    field: "net_classes",
                    code: "invalid_net_class",
                    message: "Net classes need unique, non-blank names".into(),
                });
            }
            optional.extend([
                ("net_classes.clearance", class.clearance),
                ("net_classes.track_width", class.track_width),
                ("net_classes.via_diameter", class.via_diameter),
                ("net_classes.via_drill", class.via_drill),
                ("net_classes.microvia_diameter", class.microvia_diameter),
                ("net_classes.microvia_drill", class.microvia_drill),
                ("net_classes.diff_pair_width", class.diff_pair_width),
                ("net_classes.diff_pair_gap", class.diff_pair_gap),
                ("net_classes.diff_pair_via_gap", class.diff_pair_via_gap),
            ]);
        }
        for assignment in &self.net_class_assignments {
            if assignment.pattern.is_empty() || !class_names.contains(assignment.net_class.as_str()) {
                violations.push(DesignRulesViolation {
                    field: "net_class_assignments",
                    code: "unknown_net_class",
                    message: format!(
                        "Pattern '{}' must name a defined net class (got '{}')",
                        assignment.pattern, assignment.net_class
                    ),
                });
            }
        }
        for rule in &self.via_size_rules {
            optional.extend([
                ("via_size_rules.min_diameter", rule.min_diameter),
                ("via_size_rules.min_drill", rule.min_drill),
                ("via_size_rules.max_drill", rule.max_drill),
                ("via_size_rules.min_annular_width", rule.min_annular_width),
            ]);
        }
        for (field, value) in optional {
            match value {
                Some(value) if !value.is_finite() => violations.push(DesignRulesViolation {
                    field,
                    code: "must_be_finite",
                    message: format!("{field} must be finite"),
                }),
                Some(value) if value <= 0.0 => violations.push(DesignRulesViolation {
                    field,
                    code: "must_be_positive",
                    message: format!("{field} must be greater than zero"),
                }),
                _ => {}
            }
        }

        if violations.is_empty() {
            Ok(())
        } else {
            Err(DesignRulesValidationError { violations })
        }
    }
}

fn validate_at_least(
    violations: &mut Vec<DesignRulesViolation>,
    field: &'static str,
    value: f64,
    minimum_field: &'static str,
    minimum: f64,
) {
    if value.is_finite() && minimum.is_finite() && value < minimum {
        violations.push(DesignRulesViolation {
            field,
            code: "must_be_at_least_minimum",
            message: format!("{field} must be greater than or equal to {minimum_field}"),
        });
    }
}

fn validate_strictly_less_than(
    violations: &mut Vec<DesignRulesViolation>,
    field: &'static str,
    value: f64,
    upper_bound_field: &'static str,
    upper_bound: f64,
) {
    if value.is_finite() && upper_bound.is_finite() && value >= upper_bound {
        violations.push(DesignRulesViolation {
            field,
            code: "must_be_less_than_diameter",
            message: format!("{field} must be less than {upper_bound_field}"),
        });
    }
}

fn default_preset_name() -> String {
    "JLCPCB 2-layer".to_string()
}
fn default_clearance() -> f64 {
    1.5
}
fn default_edge_clearance() -> f64 {
    2.0
}
fn default_via_clearance() -> f64 {
    2.0
}
fn default_via_diameter() -> f64 {
    6.0
}
fn default_via_drill() -> f64 {
    3.0
}
fn default_min_track_width() -> f64 {
    1.5
}
fn default_track_width() -> f64 {
    2.0
}
fn default_pour_clearance() -> f64 {
    2.5
}

#[cfg(test)]
mod design_rules_config_tests {
    use super::*;

    #[test]
    fn designer_acceptance_requires_identity_reason_and_unique_geometry() {
        let acceptance = serde_json::json!({"geometry_key":"via-in-pad-v1:test",
                "process":"epoxy_filled_capped", "reason":"Owner accepts the required POFV process", "accepted_by":"test owner"});
        let mut rules = DesignRulesConfig {
            dfm_owner_process_acceptances: vec![serde_json::from_value(acceptance.clone()).unwrap()],
            ..Default::default()
        };
        assert!(rules.validate().is_ok());
        assert!(rules.dfm_process_approvals.is_empty());
        for (field, value) in [
            ("geometry_key", "wrong"),
            ("reason", " "),
            ("accepted_by", ""),
        ] {
            let mut bad = acceptance.clone();
            bad[field] = serde_json::json!(value);
            rules.dfm_owner_process_acceptances = vec![serde_json::from_value(bad).unwrap()];
            assert!(rules
                .validate()
                .unwrap_err()
                .violations
                .iter()
                .any(|v| v.field == "dfm_owner_process_acceptances"));
        }
        rules.dfm_owner_process_acceptances =
            vec![serde_json::from_value(acceptance.clone()).unwrap(); 2];
        assert!(rules.validate().is_err());
        let mut misleading = acceptance;
        misleading["manufacturer_confirmed"] = serde_json::json!(true);
        assert!(serde_json::from_value::<DfmOwnerProcessAcceptance>(misleading).is_err());
    }

    #[test]
    fn manufacturing_presets_are_valid() {
        let two_layer = DesignRulesConfig::jlcpcb_default();
        assert!(two_layer.validate().is_ok());

        let four_layer = DesignRulesConfig::jlcpcb_four_layer();
        assert!(four_layer.validate().is_ok());
        assert_eq!(four_layer.pad_track_clearance(false), 1.0);
        assert_eq!(four_layer.pad_track_clearance(true), 2.8);
        // Unset pad rules fall back to the general clearance.
        assert_eq!(two_layer.pad_track_clearance(false), two_layer.min_clearance);
        assert_eq!(two_layer.pad_track_clearance(true), two_layer.min_clearance);
    }

    #[test]
    fn validation_reports_non_finite_non_positive_and_relational_errors() {
        let invalid = DesignRulesConfig {
            preset: "  ".to_string(),
            min_clearance: 2.0,
            min_edge_clearance: 0.0,
            min_via_clearance: f64::NAN,
            default_via_diameter: 4.0,
            default_via_drill: 4.0,
            min_via_diameter: 5.0,
            min_via_drill: 5.0,
            min_track_width: 2.0,
            default_track_width: 1.0,
            default_pour_clearance: 1.0,
            ..DesignRulesConfig::default()
        };

        let error = invalid.validate().expect_err("invalid rules must fail");
        let codes: Vec<(&str, &str)> = error
            .violations
            .iter()
            .map(|violation| (violation.field, violation.code))
            .collect();
        assert!(codes.contains(&("preset", "must_not_be_blank")));
        assert!(codes.contains(&("min_via_clearance", "must_be_finite")));
        assert!(codes.contains(&("min_edge_clearance", "must_be_positive")));
        assert!(codes.contains(&("default_via_diameter", "must_be_at_least_minimum")));
        assert!(codes.contains(&("default_via_drill", "must_be_less_than_diameter")));
        assert!(codes.contains(&("min_via_drill", "must_be_less_than_diameter")));
        assert!(codes.contains(&("default_track_width", "must_be_at_least_minimum")));
        assert!(codes.contains(&("default_pour_clearance", "must_be_at_least_minimum")));
    }
}

fn is_false(value: &bool) -> bool { !*value }


/// Source in original orientation. Regions are final board-space polygons
/// (10 units/mm, top view), each an outer contour followed by its holes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardArtwork {
 #[serde(default, skip_serializing_if = "std::ops::Not::not")]
 pub original_color: bool,
 pub id:String, pub name:String, pub side:String, pub source:String,
 pub x:f64,pub y:f64,pub width:f64,pub height:f64,pub rotation:f64,
 pub threshold:u8, pub invert:bool, pub smooth:f64, pub correct:bool,
 pub locked:bool, pub regions:Vec<Vec<Vec<[f64;2]>>>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InkFace {
    pub base: String,
    pub ink: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorSilk {
    pub front: InkFace,
    pub back: InkFace,
    pub overrides: std::collections::BTreeMap<String, String>,
    pub mask: String,
    pub finish: String,
    pub outer_oz: f64,
}
impl ColorSilk {
    pub fn valid(&self) -> bool {
        let rgb = |v: &String| v.len() == 7 && v.starts_with('#') && v.bytes().skip(1).all(|c| c.is_ascii_hexdigit());
        [&self.front.base, &self.front.ink, &self.back.base, &self.back.ink].into_iter().all(rgb)
            && self.overrides.len() <= 20000
            && self.overrides.iter().all(|(id,c)| !id.is_empty() && id.len() <= 1024 && rgb(c))
            && matches!(self.mask.as_str(), "white" | "other" | "unknown")
            && matches!(self.finish.as_str(), "enig" | "other" | "unknown")
            && (0.0..=20.).contains(&self.outer_oz)
    }
    pub fn problems(&self, layers: usize) -> Vec<&'static str> {
        let mut errors = vec![];
        if !self.valid() { errors.push("invalid"); }
        if !matches!(layers, 2 | 4) { errors.push("layers"); }
        if self.mask != "white" { errors.push("mask"); }
        if self.finish != "enig" { errors.push("finish"); }
        if self.outer_oz != 1. { errors.push("copper"); }
        errors
    }
}
impl Board {
    pub fn needs_color_print(&self) -> bool {
        self.color_silk.is_some() || self.artworks.iter().any(|a| a.original_color)
    }
}
impl BoardArtwork {
 pub fn valid(&self)->bool {
  !self.id.trim().is_empty() && self.id.len()<=128 && self.name.len()<=512 &&
  matches!(self.side.as_str(),"front"|"back") && self.source.len()<=4_200_000 &&
  self.source.starts_with("data:image/") && [self.x,self.y,self.rotation].iter().all(|v|v.is_finite()&&v.abs()<1e6) &&
  [self.width,self.height].iter().all(|v|(1.0..=10000.0).contains(v)) &&
  (0.0..=1.0).contains(&self.smooth) && !self.regions.is_empty() &&
  self.regions.iter().flatten().map(Vec::len).sum::<usize>()<=100_000 &&
  self.regions.iter().all(|s|!s.is_empty()&&s.iter().all(|c|c.len()>=3&&c.iter().flatten().all(|v|v.is_finite()&&v.abs()<1e6)))
 }
}
