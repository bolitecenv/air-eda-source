// House design rules: the single place an AI agent (or a human) looks up how a
// schematic and board are expected to be drawn in AIR-eda.
//
// The rules live here rather than in a doc file so the API can serve them
// without depending on the working directory, and so every client — MCP
// server, web UI, tests — sees the same text. Project-specific additions come
// from `project.constraints.rules` and are merged in by the project endpoint.
use crate::auth::State;
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::{DesignRulesConfig, DesignRulesViolation};
use serde::{Deserialize, Serialize};

use crate::{AppState, ErrorResponse};

#[derive(Debug, Clone, Serialize)]
pub(crate) struct DesignRule {
    /// Stable id, so an agent (or a review) can cite a rule.
    pub id: &'static str,
    pub category: &'static str,
    /// `must` rules are checked by ERC/DRC or break fabrication; `should` rules
    /// are readability conventions that an agent may trade off deliberately.
    pub level: &'static str,
    pub rule: &'static str,
    pub why: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub example: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct DesignRulesResponse {
    pub version: u32,
    /// One-paragraph brief: read this first, then the rules.
    pub summary: &'static str,
    pub rules: Vec<DesignRule>,
    /// Rules added to this project via the `UpdateConstraint` changeset op.
    /// Empty for the global endpoint.
    pub project_rules: Vec<String>,
}

const RULES_VERSION: u32 = 2;

const SUMMARY: &str = "Draw a schematic the way a person reads one: split the circuit into territories \
(power entry, MCU core, each peripheral, connectors), lay each territory out as its own block, and \
wire inside a territory with real wires. Use net labels only to cross between territories or when a \
wire would have to travel far enough to become noise. Everything-by-label is as unreadable as \
everything-by-wire; the point of the split is that a reader can follow one block without scanning \
the whole sheet. Plan functional module pages before adding parts to a large design; connect pages \
through typed ports and explicit parent wiring, never by matching labels alone.";

const RULES: &[DesignRule] = &[
    DesignRule {
        id: "SCH-FUNCTIONAL-PAGES",
        category: "layout",
        level: "should",
        rule: "Plan pages before adding parts or wiring. A simple circuit can use one sheet; for a \
larger design, use a top-level overview and child module pages for power, control and each interface. \
Keep an IC with its local decoupling, clock, reset and termination parts. Supply named functional \
blocks to arrange_schematic/arrange_module_schematic within each page. Review a sheet above 40 \
components or 200 pins, or one extending outside its paper; split by function, not arbitrary counts. \
A coherent single-block exception may be documented. Do not hide complexity with labels or bigger paper.",
        why: "Pages should make a circuit reviewable one function at a time. Existing module extraction \
previews drawing migration and preserves physical-pin connectivity and PCB geometry; apply only the exact fingerprinted preview. Cross-page nets require \
typed ports and explicit instance/module endpoints, including supplies and ground.",
        example: Some("Overview → Power, MCU core, USB interface, sensor interface; validate each module sheet and the whole project"),
    },
    // ── territory / layout ──
    DesignRule {
        id: "SCH-TERRITORY",
        category: "layout",
        level: "should",
        rule: "Group components into territories — power entry/regulation, MCU core (decoupling, \
crystal, reset, boot), each peripheral, and connectors — and place each territory in its own \
region of the sheet.",
        why: "A reader (and an autorouter's placement seed) follows one functional block at a time. \
Territories also map onto PCB placement, so a good schematic layout is a head start on the board.",
        example: Some("power entry top-left, MCU centre, connectors along the right edge"),
    },
    DesignRule {
        id: "SCH-SIGNAL-FLOW",
        category: "layout",
        level: "should",
        rule: "Inside a territory, run signal flow left to right and power top to bottom.",
        why: "Consistent direction lets a reader tell inputs from outputs without tracing every wire.",
        example: None,
    },
    DesignRule {
        id: "SCH-NO-OVERLAP",
        category: "layout",
        level: "must",
        rule: "Symbols must not overlap, and wires must not run through a symbol body.",
        why: "Overlapping graphics hide pins and make the connectivity ambiguous on paper.",
        example: None,
    },

    // ── wires vs labels ──
    DesignRule {
        id: "SCH-WIRE-IN-TERRITORY",
        category: "connectivity",
        level: "should",
        rule: "Connect pins inside one territory with drawn wires, not net labels.",
        why: "Within a block the connection is the point of the drawing; a label there forces the \
reader to search the sheet for the other end of a connection that is two centimetres away.",
        example: Some("MCU VDD to its decoupling cap: draw the wire, do not label both pins +3V3"),
    },
    DesignRule {
        id: "SCH-LABEL-ACROSS-TERRITORY",
        category: "connectivity",
        level: "should",
        rule: "Use a net label when a connection leaves its territory, and name it after the signal \
(LED_CTL, SWIO, UART_TX) rather than after the pins it joins.",
        why: "A long wire across the sheet is harder to follow than a name, and signal names survive \
re-placement.",
        example: None,
    },
    DesignRule {
        id: "SCH-POWER-WIRED-LOCALLY",
        category: "power",
        level: "should",
        rule: "Power and ground inside a territory are wired: run a local rail (or a short stub to \
each pin) and connect the decoupling caps to it with wires. Labels alone carry a rail between \
territories, not within one.",
        why: "Decoupling is a loop, and the loop has to be visible to be reviewed. A schematic where \
every VDD and GND pin is only a floating label hides whether a cap is actually next to the pin.",
        example: Some("U1.VDD — C1 — U1.VSS drawn as a loop, with +3V3/GND labels only where the \
rail enters the block"),
    },
    DesignRule {
        id: "SCH-GLOBAL-RAILS",
        category: "power",
        level: "should",
        rule: "Reserve label-only connection for the true global rails (+3V3, +5V, GND, VBUS) and \
keep their names identical everywhere.",
        why: "Rails reach every territory, so drawing them all would bury the signal wiring. \
Consistent names are what makes the label safe.",
        example: None,
    },
    DesignRule {
        id: "SCH-JUNCTION-DOTS",
        category: "connectivity",
        level: "must",
        rule: "Put a junction dot where wires of the same net meet or where a wire ends on another \
wire. Wires of different nets may cross, and must never carry a dot.",
        why: "The dot is the only thing distinguishing a connection from a crossing.",
        example: None,
    },
    DesignRule {
        id: "SCH-NO-STUBS",
        category: "connectivity",
        level: "must",
        rule: "Every wire ends on a pin, a label, or another wire — no wire that stops in empty space.",
        why: "A dangling wire reads as a connection that was meant to exist; ERC cannot tell it from \
an oversight.",
        example: None,
    },
    DesignRule {
        id: "SCH-NO-SINGLE-PIN-NET",
        category: "connectivity",
        level: "must",
        rule: "A net has at least two pins. Deliberately unconnected pins are left unconnected, not \
given a net of their own.",
        why: "A one-pin net is almost always a typo in a label, and it silently drops the connection.",
        example: None,
    },

    // ── parts ──
    DesignRule {
        id: "SCH-REFDES",
        category: "parts",
        level: "must",
        rule: "Every component has a unique refdes with the conventional prefix (R, C, L, D, Q, U, \
J, Y) and a value or MPN.",
        why: "BOM, netlist and board placement all key off the refdes.",
        example: None,
    },
    DesignRule {
        id: "SCH-FOOTPRINT",
        category: "parts",
        level: "must",
        rule: "Assign a footprint to every component before touching the board.",
        why: "A part with no footprint cannot be placed, routed, or ordered; auto-place silently \
skips it.",
        example: None,
    },
    DesignRule {
        id: "SCH-DECOUPLING",
        category: "power",
        level: "should",
        rule: "Give every IC power pin a decoupling capacitor (100 nF is the default) drawn beside \
that pin, and add a bulk cap per rail.",
        why: "It is the most common omission, and on the board the cap has to sit next to the pin — \
which only happens if the schematic already shows it there.",
        example: None,
    },

    // ── board ──
    DesignRule {
        id: "PCB-TERRITORY-PLACEMENT",
        category: "board",
        level: "should",
        rule: "Place the board into contiguous functional zones matching the schematic territories: \
never split one power rail's regulators/switches across opposite corners, and keep each IC's \
satellites clustered around that IC rather than lined up in detached rows by part type.",
        why: "Placement decides routing quality, EMI, and power integrity far more than the router does.",
        example: Some("Power island on one side, MCU core centered, high-speed ESD/series-R inline to connector, per-IC mini-clusters for level shifters"),
    },
    DesignRule {
        id: "PCB-DECOUPLING-PROXIMITY",
        category: "board",
        level: "should",
        rule: "Place every IC decoupling capacitor within 2.5 mm pad-to-pad of its target supply pin \
(<= 2.0 mm for core/internal LDO pins) and register critical clusters with set_placement_group.",
        why: "A decoupling capacitor 5–10 mm away adds nanohenries of loop inductance and ceases to decouple fast edges.",
        example: Some("Audit with analyze_board_placement before routing until decoupling_caps_far == 0"),
    },
    DesignRule {
        id: "PCB-CRITICAL-INLINE",
        category: "board",
        level: "should",
        rule: "Keep crystal loops compact beside XIN/XOUT (<= 3.5 mm, separated from power/switching ICs) \
and place ESD arrays and differential series resistors strictly inline between connector and IC with no U-turns.",
        why: "Detours, stubs, and noisy power proximity degrade clock margin and differential impedance.",
        example: Some("J1 USB-C -> U1 ESD -> R21/R22 27 ohm -> U6 D+/D- in one unobstructed corridor"),
    },
    DesignRule {
        id: "PCB-ROUTE-ANGLES",
        category: "board",
        level: "must",
        rule: "Route with horizontal, vertical, or 45° segments only, and no sub-0.3 mm fragments.",
        why: "Arbitrary angles are hard to inspect and to manufacture consistently; stray fragments \
are router artefacts, not connections.",
        example: None,
    },
    DesignRule {
        id: "PCB-VIA-SPACING",
        category: "board",
        level: "must",
        rule: "Vias must not overlap each other, and must keep clearance from foreign copper.",
        why: "Overlapping vias are a short and a drilling defect.",
        example: None,
    },
    DesignRule {
        id: "PCB-GROUND-POUR",
        category: "board",
        level: "should",
        rule: "Pour ground on at least one layer, stitch it with vias, and connect pads to it \
through thermal reliefs rather than solid copper.",
        why: "The return path is what keeps the design quiet, and thermals keep the pad solderable.",
        example: None,
    },
    DesignRule {
        id: "PCB-EDGE-CLEARANCE",
        category: "board",
        level: "must",
        rule: "Keep copper at least 0.25 mm inside the board outline.",
        why: "Copper at the edge is exposed by routing/V-scoring and can short on the panel.",
        example: None,
    },
];

fn base_response() -> DesignRulesResponse {
    DesignRulesResponse {
        version: RULES_VERSION,
        summary: SUMMARY,
        rules: RULES.to_vec(),
        project_rules: Vec::new(),
    }
}

/// House rules, independent of any project.
pub(crate) async fn get_design_rules() -> impl IntoResponse {
    Json(base_response())
}

/// House rules plus the rules this project has accumulated through
/// `UpdateConstraint`. Project rules are additive: they never drop a house rule,
/// so an agent should read both lists.
pub(crate) async fn get_project_design_rules(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project {id} not found"),
            }),
        )
            .into_response();
    };

    let mut response = base_response();
    response.project_rules = project.constraints.rules.clone();
    Json(response).into_response()
}

// ── Design Rules Configuration (JLCPCB preset) ──────────────────────

/// Available manufacturing presets.
#[derive(Debug, Clone, Serialize)]
struct PresetInfo {
    name: &'static str,
    description: &'static str,
}

const PRESETS: &[PresetInfo] = &[
    PresetInfo {
        name: "JLCPCB 2-layer",
        description:
            "JLCPCB standard 2-layer capability (3.5/3.5 mil track/space, 0.3 mm min drill)",
    },
    PresetInfo {
        name: "JLCPCB 4-layer",
        description:
            "JLCPCB 4-layer capability (0.09 mm track/space, 0.1 mm track-pad, 0.28 mm track-PTH)",
    },
    PresetInfo { name: "JLCPCB Standard Multilayer", description: "Standard multilayer, 0.09 mm track/space" },
    PresetInfo { name: "JLCPCB HDI 1-step", description: "Sequential build-up per face, filled 0.10 mm laser drills, verify stackup before ordering" },
    PresetInfo { name: "JLCPCB HDI 2-step", description: "Sequential build-up per face, filled 0.10 mm laser drills, verify stackup before ordering" },
    PresetInfo { name: "JLCPCB HDI 3-step", description: "Sequential build-up per face, filled 0.10 mm laser drills, verify stackup before ordering" },
    PresetInfo {
        name: "Custom",
        description: "User-defined design rules",
    },
];

/// List available design-rule presets.
pub(crate) async fn get_design_rule_presets() -> impl IntoResponse {
    Json(PRESETS)
}

// Expose the plan even when unset so clients can detect support without
// inserting a default field into older signed project archives.
fn config_response(project: &core_rs::Project) -> axum::response::Response {
    let rules = &project.design_rules;
    let mut config = serde_json::json!(rules);
    config["layer_count"] = serde_json::json!(project.board.layer_count);
    config["physical_stackup"] = serde_json::json!(project.board.stackup);
    config["hdi_enig_requirements"] = serde_json::json!(rules.hdi_enig_requirements);
    config["via_in_pad_plan"] = serde_json::json!(rules.via_in_pad_plan);
    Json(config).into_response()
}

/// Get the current design-rule configuration for a project.
pub(crate) async fn get_project_design_rules_config(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response();
    };
    config_response(project)
}

/// A partial design-rules update.  Omitted fields retain the project's current
/// value, which lets clients safely edit one control at a time.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct DesignRulesConfigPatch {
    pub fabrication_profile: Option<core_rs::fabrication::FabricationProfile>,
    pub jlcdfm_assembly_checks: Option<bool>,
    pub via_in_pad_plan: Option<core_rs::model::ViaInPadPlan>,
    pub via_in_pad_tolerance_mm: Option<f64>,
    pub hdi_enig_requirements: Option<bool>,
    /// Optional physical construction from the supplier, stored on the board.
    pub physical_stackup: Option<core_rs::BoardStackup>,
    pub dfm_process_approvals: Option<Vec<core_rs::DfmProcessApproval>>,
    pub dfm_owner_process_acceptances: Option<Vec<core_rs::DfmOwnerProcessAcceptance>>,
    pub preset: Option<String>,
    pub min_clearance: Option<f64>,
    pub min_edge_clearance: Option<f64>,
    pub min_via_clearance: Option<f64>,
    pub min_via_hole_clearance: Option<f64>,
    pub min_via_track_clearance: Option<f64>,
    pub min_via_pad_clearance: Option<f64>,
    pub min_pad_track_clearance: Option<f64>,
    pub min_pth_track_clearance: Option<f64>,
    pub default_via_diameter: Option<f64>,
    pub default_via_drill: Option<f64>,
    pub min_via_diameter: Option<f64>,
    pub min_via_drill: Option<f64>,
    pub min_track_width: Option<f64>,
    pub default_track_width: Option<f64>,
    pub default_pour_clearance: Option<f64>,
}

impl DesignRulesConfigPatch {
    fn apply_to(self, rules: &mut DesignRulesConfig) {
        if let Some(value) = self.hdi_enig_requirements {
            rules.hdi_enig_requirements = value;
        }
        if let Some(mm) = self.via_in_pad_tolerance_mm {
            rules.via_in_pad_tolerance_mm = Some(mm);
        }
        if let Some(value) = self.via_in_pad_plan {
            rules.via_in_pad_plan = value;
        }
        if let Some(value) = self.dfm_owner_process_acceptances {
            rules.dfm_owner_process_acceptances = value;
        }
        if let Some(value) = self.dfm_process_approvals {
            rules.dfm_process_approvals = value;
        }
        if let Some(value) = self.jlcdfm_assembly_checks {
            rules.jlcdfm_assembly_checks = value;
        }
        if let Some(value) = self.preset {
            rules.preset = value;
        }
        if let Some(value) = self.min_clearance {
            rules.min_clearance = value;
        }
        if let Some(value) = self.min_edge_clearance {
            rules.min_edge_clearance = value;
        }
        if let Some(value) = self.min_via_clearance {
            rules.min_via_clearance = value;
        }
        if let Some(value) = self.min_via_hole_clearance {
            rules.min_via_hole_clearance = value;
        }
        if let Some(value) = self.min_via_track_clearance {
            rules.min_via_track_clearance = value;
        }
        if let Some(value) = self.min_via_pad_clearance {
            rules.min_via_pad_clearance = value;
        }
        if let Some(value) = self.min_pad_track_clearance {
            rules.min_pad_track_clearance = Some(value);
        }
        if let Some(value) = self.min_pth_track_clearance {
            rules.min_pth_track_clearance = Some(value);
        }
        if let Some(value) = self.default_via_diameter {
            rules.default_via_diameter = value;
        }
        if let Some(value) = self.default_via_drill {
            rules.default_via_drill = value;
        }
        if let Some(value) = self.min_via_diameter {
            rules.min_via_diameter = value;
        }
        if let Some(value) = self.min_via_drill {
            rules.min_via_drill = value;
        }
        if let Some(value) = self.min_track_width {
            rules.min_track_width = value;
        }
        if let Some(value) = self.default_track_width {
            rules.default_track_width = value;
        }
        if let Some(value) = self.default_pour_clearance {
            rules.default_pour_clearance = value;
        }
    }
}

#[derive(Debug, Serialize)]
struct DesignRulesValidationResponse {
    error: &'static str,
    violations: Vec<DesignRulesViolation>,
}

fn invalid_design_rules_response(
    violations: Vec<DesignRulesViolation>,
) -> axum::response::Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(DesignRulesValidationResponse {
            error: "invalid design rules configuration",
            violations,
        }),
    )
        .into_response()
}

/// Update the design-rule configuration for a project.  The submitted fields
/// are merged into the current configuration, then the entire result is
/// validated before either memory or durable storage is changed.
pub(crate) async fn update_project_design_rules_config(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(mut body): Json<DesignRulesConfigPatch>,
) -> impl IntoResponse {
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response();
    };
    let stackup = body.physical_stackup.take();
    if let Some(stack) = &stackup {
        let problems = stack.problems(project.board.layer_count);
        if !problems.is_empty() {
            return invalid_design_rules_response(vec![DesignRulesViolation {
                field: "physical_stackup", code: "invalid_stackup", message: problems.join("; "),
            }]);
        }
    }
    let invalid_profile = |message: String| invalid_design_rules_response(vec![DesignRulesViolation {
        field: "fabrication_profile", code: "invalid_profile", message,
    }]);
    let mut candidate = if let Some(profile) = body.fabrication_profile {
        match profile.rules(&project.design_rules) {
            Ok(r) => r,
            Err(e) => return invalid_profile(e),
        }
    } else { project.design_rules.clone() };
    body.apply_to(&mut candidate);
    if let Some(profile) = candidate.fabrication_profile {
        if let Err(e) = profile.check(project.board.layer_count, &candidate, stackup.as_ref().or(project.board.stackup.as_ref())) {
            return invalid_profile(e);
        }
    }
    if let Err(error) = candidate.validate() {
        return invalid_design_rules_response(error.violations);
    }

    if let Some(stack) = stackup {
        project.board.stackup = Some(stack);
    }
    project.design_rules = candidate;
    state.persist_project(project);
    config_response(project)
}

/// Apply a named preset to a project's design rules.
#[derive(Debug, Deserialize)]
pub(crate) struct ApplyPresetRequest {
    pub preset: String,
}

pub(crate) async fn apply_design_rules_preset(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(body): Json<ApplyPresetRequest>,
) -> impl IntoResponse {
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response();
    };

    let mut new_rules = match body.preset.as_str() {
        "Custom" => DesignRulesConfig {
            preset: "Custom".into(),
            ..project.design_rules.clone()
        },
        "JLCPCB Standard Multilayer" => DesignRulesConfig {
            preset: body.preset.clone(),
            ..DesignRulesConfig::jlcpcb_four_layer()
        },
        "JLCPCB HDI 1-step" => DesignRulesConfig::jlcpcb_hdi(1),
        "JLCPCB HDI 2-step" => DesignRulesConfig::jlcpcb_hdi(2),
        "JLCPCB HDI 3-step" => DesignRulesConfig::jlcpcb_hdi(3),
        "JLCPCB 2-layer" => DesignRulesConfig::jlcpcb_default(),
        "JLCPCB 4-layer" => DesignRulesConfig::jlcpcb_four_layer(),
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(ErrorResponse {
                    error: format!("unknown preset: {}", body.preset),
                }),
            )
                .into_response();
        }
    };

    // Assembly qualification is independent of the copper capability preset.
    if new_rules.hdi_steps.is_some() && new_rules.hdi_core(project.board.layer_count).is_none() {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error:
                    "Choose an even layer count with at least two core layers before applying HDI"
                        .into(),
            }),
        )
            .into_response();
    }
    new_rules.hdi_enig_requirements = new_rules.hdi_steps == project.design_rules.hdi_steps
        && project.design_rules.hdi_enig_requirements;
    new_rules.preserve_design_intent(&project.design_rules);
    if body.preset != "Custom" && project.design_rules.fabrication_profile.is_some() {
        return crate::project_versions::failure(StatusCode::BAD_REQUEST, "Use the fabrication profile editor to change a profiled board");
    }
    if let Err(error) = new_rules.validate() {
        return invalid_design_rules_response(error.violations);
    }

    project.design_rules = new_rules;
    state.persist_project(project);
    config_response(project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::ProjectDb, LibraryPaths};
    use axum::{
        body::Body,
        http::{Request, StatusCode},
        routing::{get, post},
        Router,
    };
    use core_rs::Project;
    use std::{
        sync::Arc,
        time::{SystemTime, UNIX_EPOCH},
    };
    use tower::ServiceExt;

    fn test_state() -> AppState {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("air-eda-design-rules-api-{suffix}"));
        let paths = LibraryPaths::new(root.join("library"));
        paths.ensure_dirs().unwrap();
        AppState::new(
            paths,
            String::new(),
            Arc::new(ProjectDb::open(&root.join("projects.sqlite")).unwrap()),
        )
    }

    async fn insert_project(state: &AppState, id: &str) -> Project {
        let mut project = Project {
            id: id.to_string(),
            name: "Design rules test".to_string(),
            ..Project::default()
        };
        project.design_rules.min_clearance = 1.75;
        state.persist_project(&mut project);
        state
            .projects
            .write()
            .await
            .insert(project.id.clone(), project.clone());
        project
    }

    fn config_app(state: AppState) -> Router {
        Router::new()
            .route(
                "/api/v1/projects/:id/design-rules-config",
                get(get_project_design_rules_config).put(update_project_design_rules_config),
            )
            .route(
                "/api/v1/projects/:id/design-rules-config/preset",
                post(apply_design_rules_preset),
            )
            .with_state(state)
    }

    #[tokio::test]
    async fn invalid_config_update_returns_422_and_is_not_persisted() {
        let state = test_state();
        let original = insert_project(&state, "rules-invalid").await;
        let app = config_app(state.clone());

        let response = app
            .oneshot(
                Request::put("/api/v1/projects/rules-invalid/design-rules-config")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"default_via_drill":6.0}"#))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["error"], "invalid design rules configuration");
        assert!(json["violations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|violation| {
                violation["field"] == "default_via_drill"
                    && violation["code"] == "must_be_less_than_diameter"
            }));

        assert_eq!(
            state.projects.read().await["rules-invalid"]
                .design_rules
                .default_via_drill,
            original.design_rules.default_via_drill,
            "the in-memory project must remain unchanged"
        );
        let stored = state.project_db.get("rules-invalid").unwrap().unwrap();
        assert_eq!(
            stored.design_rules.default_via_drill, original.design_rules.default_via_drill,
            "the durable project must remain unchanged"
        );
    }

    #[tokio::test]
    async fn valid_partial_config_update_preserves_unspecified_user_values() {
        let state = test_state();
        let original = insert_project(&state, "rules-valid").await;
        let app = config_app(state.clone());

        let response = app
            .oneshot(
                Request::put("/api/v1/projects/rules-valid/design-rules-config")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"default_track_width":3.0}"#))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let updated: DesignRulesConfig = serde_json::from_slice(&body).unwrap();
        assert_eq!(updated.default_track_width, 3.0);
        assert_eq!(updated.min_clearance, original.design_rules.min_clearance);
        let stored = state.project_db.get("rules-valid").unwrap().unwrap();
        assert_eq!(
            stored.design_rules.default_track_width,
            updated.default_track_width
        );
        assert_eq!(stored.design_rules.min_clearance, updated.min_clearance);
    }

    #[tokio::test]
    async fn hdi_preset_validates_layers_and_keeps_process_on_custom_edits() {
        let state = test_state();
        insert_project(&state, "hdi").await;
        let app = config_app(state.clone());
        let apply = || {
            Request::post("/api/v1/projects/hdi/design-rules-config/preset")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"preset":"JLCPCB HDI 2-step"}"#))
                .unwrap()
        };
        assert_eq!(
            app.clone().oneshot(apply()).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
        state
            .projects
            .write()
            .await
            .get_mut("hdi")
            .unwrap()
            .board
            .layer_count = 10;
        assert_eq!(
            app.clone().oneshot(apply()).await.unwrap().status(),
            StatusCode::OK
        );
        let edit = Request::put("/api/v1/projects/hdi/design-rules-config")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"preset":"Custom","default_track_width":1.1}"#,
            ))
            .unwrap();
        assert_eq!(app.oneshot(edit).await.unwrap().status(), StatusCode::OK);
        let projects = state.projects.read().await;
        let rules = &projects["hdi"].design_rules;
        assert_eq!(rules.hdi_core(10), Some((2, 7)));
        assert!(rules.jlcdfm_assembly_checks);
        assert_eq!(rules.min_track_width, 0.9);
        assert_eq!(rules.min_via_drill, 2.5);
    }

    #[tokio::test]
    async fn profile_rejects_wrong_stack_without_mutating_saved_rules() {
        let state = test_state();
        insert_project(&state, "profile").await;
        state.projects.write().await.get_mut("profile").unwrap().board.layer_count = 12;
        let app = config_app(state.clone());
        let apply = |layers| {
            Request::put("/api/v1/projects/profile/design-rules-config")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::json!({
                    "fabrication_profile": {"layer_count":layers,"hdi_steps":2,"finish":"ENIG"},
                    "via_in_pad_plan":"copper_filled_planarized"
                }).to_string())).unwrap()
        };
        assert_eq!(app.clone().oneshot(apply(12)).await.unwrap().status(), StatusCode::OK);
        assert_eq!(app.oneshot(apply(8)).await.unwrap().status(), StatusCode::UNPROCESSABLE_ENTITY);
        let projects = state.projects.read().await;
        let r = &projects["profile"].design_rules;
        assert_eq!(r.fabrication_profile.unwrap().layer_count,12);
        assert!(r.via_in_pad_plan.covers(true));
        assert_eq!(r.hdi_core(12),Some((2,9)));
    }

    #[tokio::test]
    async fn manufacturing_preset_path_remains_valid() {
        let state = test_state();
        insert_project(&state, "rules-preset").await;
        let app = config_app(state);

        let response = app
            .oneshot(
                Request::post("/api/v1/projects/rules-preset/design-rules-config/preset")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"preset":"JLCPCB 4-layer"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let preset: DesignRulesConfig = serde_json::from_slice(&body).unwrap();
        assert_eq!(preset.preset, "JLCPCB 4-layer");
        assert!(preset.validate().is_ok());
    }
    #[tokio::test]
    async fn a_preset_keeps_imported_net_classes_and_source_rules() {
        let state = test_state();
        insert_project(&state, "rules-classes").await;
        {
            let mut projects = state.projects.write().await;
            let rules = &mut projects.get_mut("rules-classes").unwrap().design_rules;
            rules.net_classes = vec![core_rs::NetClass {
                name: core_rs::DEFAULT_NET_CLASS.into(),
                clearance: Some(2.0),
                ..Default::default()
            }];
            rules.net_class_assignments = vec![core_rs::NetClassAssignment {
                pattern: "USB*".into(),
                net_class: core_rs::DEFAULT_NET_CLASS.into(),
            }];
            rules.min_hole_clearance = Some(2.0);
        }
        let response = config_app(state)
            .oneshot(
                Request::post("/api/v1/projects/rules-classes/design-rules-config/preset")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"preset":"JLCPCB 4-layer"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let rules: DesignRulesConfig = serde_json::from_slice(&body).unwrap();
        assert_eq!(rules.min_clearance, 0.9);
        assert_eq!(rules.net_classes.len(), 1);
        assert_eq!(rules.net_class_assignments.len(), 1);
        assert_eq!(rules.min_hole_clearance, Some(2.0));
    }

    #[tokio::test]
    async fn process_qualification_is_validated_persisted_and_preserved_by_preset() {
        let state = test_state();
        insert_project(&state, "process-rules").await;
        let app = config_app(state.clone());
        let url = "/api/v1/projects/process-rules/design-rules-config";
        let approval = serde_json::json!({"geometry_key":"via-in-pad-v1:test-fixture-only",
            "process":"epoxy_filled_capped", "evidence":"TEST ONLY", "reviewed_by":"test"});
        let request = |body: serde_json::Value| {
            Request::put(url)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let response = app
            .clone()
            .oneshot(request(serde_json::json!({
            "jlcdfm_assembly_checks":true, "via_in_pad_plan":"copper_filled_planarized", "dfm_process_approvals":[approval.clone()]})))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let stored = state.project_db.get("process-rules").unwrap().unwrap();
        assert!(stored.design_rules.jlcdfm_assembly_checks);
        assert_eq!(stored.design_rules.via_in_pad_plan, core_rs::model::ViaInPadPlan::CopperFilledPlanarized);
        assert_eq!(stored.design_rules.dfm_process_approvals.len(), 1);
        let invalid_stack = app.clone().oneshot(request(serde_json::json!({
            "via_in_pad_plan": "unspecified", "physical_stackup": {"layers": []}
        }))).await.unwrap();
        assert_eq!(invalid_stack.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let mut invalid = approval.clone();
        invalid["evidence"] = serde_json::json!(" ");
        for approvals in [vec![invalid], vec![approval.clone(), approval.clone()]] {
            let response = app
                .clone()
                .oneshot(request(
                    serde_json::json!({"dfm_process_approvals":approvals}),
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(
                state
                    .project_db
                    .get("process-rules")
                    .unwrap()
                    .unwrap()
                    .design_rules
                    .dfm_process_approvals
                    .len(),
                1
            );
        }
        let response = app
            .oneshot(
                Request::post(format!("{url}/preset"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"preset":"JLCPCB 4-layer"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let stored = state.project_db.get("process-rules").unwrap().unwrap();
        assert!(stored.design_rules.jlcdfm_assembly_checks);
        assert_eq!(stored.design_rules.via_in_pad_plan, core_rs::model::ViaInPadPlan::CopperFilledPlanarized);
        assert_eq!(
            stored.design_rules.dfm_process_approvals[0].geometry_key,
            approval["geometry_key"]
        );
    }

    #[tokio::test]
    async fn designer_acceptance_is_independent_persistent_and_revocable() {
        let state = test_state();
        insert_project(&state, "owner-rules").await;
        let app = config_app(state.clone());
        let url = "/api/v1/projects/owner-rules/design-rules-config";
        let acceptance = serde_json::json!({"geometry_key":"via-in-pad-v1:test-owner-only",
            "process":"epoxy_filled_capped","reason":"TEST ONLY: owner decision","accepted_by":"test owner"});
        let request = |body: serde_json::Value| {
            Request::put(url)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let response=app.clone().oneshot(request(serde_json::json!({"jlcdfm_assembly_checks":true,"dfm_owner_process_acceptances":[acceptance.clone()]}))).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let stored = state.project_db.get("owner-rules").unwrap().unwrap();
        assert_eq!(stored.design_rules.dfm_owner_process_acceptances.len(), 1);
        assert!(stored.design_rules.dfm_process_approvals.is_empty());
        for field in ["reason", "accepted_by"] {
            let mut bad = acceptance.clone();
            bad[field] = serde_json::json!(" ");
            let response = app
                .clone()
                .oneshot(request(
                    serde_json::json!({"dfm_owner_process_acceptances":[bad]}),
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(
                state
                    .project_db
                    .get("owner-rules")
                    .unwrap()
                    .unwrap()
                    .design_rules
                    .dfm_owner_process_acceptances
                    .len(),
                1
            );
        }
        let response = app
            .clone()
            .oneshot(
                Request::post(format!("{url}/preset"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"preset":"JLCPCB 4-layer"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            state
                .project_db
                .get("owner-rules")
                .unwrap()
                .unwrap()
                .design_rules
                .dfm_owner_process_acceptances
                .len(),
            1
        );
        let response = app
            .oneshot(request(
                serde_json::json!({"dfm_owner_process_acceptances":[]}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let stored = state.project_db.get("owner-rules").unwrap().unwrap();
        assert!(stored.design_rules.dfm_owner_process_acceptances.is_empty());
        assert!(stored.design_rules.dfm_process_approvals.is_empty());
    }
}
