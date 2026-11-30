//! Server-owned schematic wire and label commands.
use crate::auth::State;
use crate::kicad_symbol::SymbolGraphic;
use crate::sheet::{
    annotation_contacts, build_module_hierarchy_sheet, build_module_sheet, migrate,
    router::{canonicalize_authored_wire, route_net_line, NetLine, Point},
    sheet_response_dto, SCHEMATIC_WIDTH,
};
use crate::{AppState, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use super::connectivity::{
    apply_sheet_connection_metadata, label_reads_leftward, near_wire_endpoint, next_free_label_key,
    refresh_geometric_nets, refresh_geometric_nets_for_project,
};
use super::symbols::project_symbol_graphics;
use super::ChangeSetApplyResponse;

#[derive(Debug, Deserialize)]
pub(crate) struct ResolveNetNameRequest {
    /// The two pins a wiring gesture joins, as "<component_id>:<pin>".
    pub(crate) pins: Vec<String>,
    /// Optional name the user asked for; honoured when both pins are free.
    #[serde(default)]
    pub(crate) requested_net_name: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ResolveNetNameResponse {
    pub(crate) net_name: String,
}

/// Decide the net a wiring gesture lands on, over the project's stored
/// schematic. The backend owns naming so the editor and the API/MCP agree:
/// joining a pin already on a net joins that net; a free pin takes the
/// requested name if unused, otherwise the next free `NET{n}`.
pub(crate) async fn resolve_net_name(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<ResolveNetNameRequest>,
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
    let mut schematic = project.schematic.clone();
    schematic.synchronize_top_module_from_legacy_view();
    let (pin_a, pin_b) = match (request.pins.first(), request.pins.get(1)) {
        (Some(a), Some(b)) => (a.clone(), b.clone()),
        (Some(a), None) => (a.clone(), a.clone()),
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(ErrorResponse {
                    error: "pins must contain one or two pin tokens".to_string(),
                }),
            )
                .into_response();
        }
    };
    let net_name = core_rs::resolve_net_name_for_pins(
        &schematic,
        &pin_a,
        &pin_b,
        request.requested_net_name.as_deref(),
    );
    (StatusCode::OK, Json(ResolveNetNameResponse { net_name })).into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct CanonicalizeWireRequest {
    /// Candidate vertices from a pointer gesture. These are intent only: the
    /// server returns the canonical grid-aligned, orthogonal stored geometry.
    pub(crate) points: Vec<WirePoint>,
    /// The sheet the wire is drawn on, so the elbow can be chosen to clear the
    /// pins and wires already there. Defaults to the top module.
    #[serde(default)]
    pub(crate) module_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct CanonicalizeWireResponse {
    pub(crate) points: Vec<WirePoint>,
}

/// Canonicalize an authored schematic wire before it becomes a ChangeSet.
/// This keeps the browser from being a second implementation of the wire
/// router: UI gestures submit candidate points, while the server decides the
/// stored geometry used by rendering, connectivity and ERC.
pub(crate) async fn canonicalize_schematic_wire(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<CanonicalizeWireRequest>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    if request.points.len() < 2 {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "at least two wire points are required".to_string(),
            }),
        )
            .into_response();
    }
    let draft = request
        .points
        .iter()
        .map(|point| Point {
            x: point.x,
            y: point.y,
        })
        .collect::<Vec<_>>();
    // The preview must be the geometry the commit will store, so it is chosen
    // against the same sheet the Add command resolves.
    let module_id = request
        .module_id
        .clone()
        .unwrap_or_else(|| project.schematic.top_module_id.clone());
    let graphics = project_symbol_graphics(&state, project);
    let points = match (
        project.schematic.modules.get(&module_id),
        build_module_sheet(project, &module_id, &graphics),
    ) {
        (Some(module), Some(sheet)) => {
            canonicalize_wire_clear_of_sheet(&draft, &sheet.pins, &module.layout)
        }
        _ => canonicalize_authored_wire(&draft),
    }
    .into_iter()
    .map(|point| WirePoint {
        x: point.x,
        y: point.y,
    })
    .collect();
    (StatusCode::OK, Json(CanonicalizeWireResponse { points })).into_response()
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WireEditIntent {
    MoveSegment {
        segment_index: usize,
        coordinate: f64,
    },
    InsertDetour {
        x: f64,
        y: f64,
    },
    RemoveSegment {
        segment_index: usize,
    },
}

/// Atomic authored-wire command used by the interactive editor. It is the
/// authority boundary: browser points are gesture intent, never a persisted
/// route or client-generated id.
#[derive(Debug, Deserialize)]
pub(crate) struct WireCommitRequest {
    pub(crate) module_id: Option<String>,
    pub(crate) command: WireCommitCommand,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WireCommitCommand {
    Add {
        points: Vec<WirePoint>,
    },
    Edit {
        wire_id: String,
        intent: WireEditIntent,
    },
    /// Place an ordinary net label. The server resolves any pin attachment and
    /// creates its authored lead in the same atomic ChangeSet.
    PlaceLabel {
        name: String,
        at: Option<WirePoint>,
        pin: Option<String>,
    },
    /// Expose a module terminal at a pointer location. If the drop targets a
    /// pin, the terminal and its authored attachment wire are saved together.
    PlaceHierLabel {
        name: String,
        at: Option<WirePoint>,
        pin: Option<String>,
    },
}

#[derive(Debug, Serialize)]
pub(crate) struct WireCommitResponse {
    pub(crate) project: Project,
    pub(crate) applied_changeset_id: String,
    /// The resolved drawing after the atomic command, so clients can replace
    /// their display without deriving routes from the returned project.
    pub(crate) sheet: crate::sheet::SheetResponseDto,
}

pub(crate) async fn commit_schematic_wire(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<WireCommitRequest>,
) -> impl IntoResponse {
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    let original = project.clone();
    let graphics = project_symbol_graphics(&state, project);
    migrate::freeze_wires(project, &graphics);
    let before = project.clone();
    let module_id = request
        .module_id
        .unwrap_or_else(|| project.schematic.top_module_id.clone());
    let operations = match request.command {
        WireCommitCommand::Add { points } => {
            if points.len() < 2 {
                *project = original;
                return (
                    StatusCode::BAD_REQUEST,
                    Json(ErrorResponse {
                        error: "at least two wire points are required".to_string(),
                    }),
                )
                    .into_response();
            }
            let Some(module) = project.schematic.modules.get(&module_id) else {
                *project = original;
                return (
                    StatusCode::NOT_FOUND,
                    Json(ErrorResponse {
                        error: format!("module not found: {module_id}"),
                    }),
                )
                    .into_response();
            };
            let Some(sheet) = build_module_sheet(project, &module_id, &graphics) else {
                *project = original;
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse {
                        error: "could not resolve sheet for wire command".to_string(),
                    }),
                )
                    .into_response();
            };
            // Resolve both endpoints again at commit time. A hover target is
            // advisory only: placements, labels and existing wires may have
            // changed before this command acquired the project write lock.
            let canonical = canonicalize_wire_add_intent(&points, &sheet.pins, &module.layout);
            let mut ids = module
                .layout
                .wires
                .iter()
                .map(|wire| wire.id.clone())
                .collect();
            let wire_id = next_authored_wire_id(&mut ids, "wire");
            vec![ChangeSetOperation::AddSchematicWire {
                module_id: module_id.clone(),
                wire: SchematicWire {
                    id: wire_id,
                    points: canonical
                        .into_iter()
                        .map(|point| WirePoint {
                            x: point.x,
                            y: point.y,
                        })
                        .collect(),
                },
            }]
        }
        WireCommitCommand::Edit { wire_id, intent } => {
            let Some(module) = project.schematic.modules.get(&module_id) else {
                *project = original;
                return (
                    StatusCode::NOT_FOUND,
                    Json(ErrorResponse {
                        error: format!("module not found: {module_id}"),
                    }),
                )
                    .into_response();
            };
            let Some(wire) = module.layout.wires.iter().find(|wire| wire.id == wire_id) else {
                *project = original;
                return (
                    StatusCode::NOT_FOUND,
                    Json(ErrorResponse {
                        error: format!("wire not found: {wire_id}"),
                    }),
                )
                    .into_response();
            };
            let source = wire
                .points
                .iter()
                .map(|point| Point {
                    x: point.x,
                    y: point.y,
                })
                .collect::<Vec<_>>();
            let edited = match intent {
                WireEditIntent::MoveSegment {
                    segment_index,
                    coordinate,
                } => move_wire_segment(&source, segment_index, coordinate),
                WireEditIntent::InsertDetour { x, y } => {
                    nearest_wire_segment(&source, Point { x, y })
                        .and_then(|index| insert_wire_detour(&source, index, Point { x, y }))
                }
                WireEditIntent::RemoveSegment { segment_index } => {
                    remove_wire_segment(&source, segment_index)
                }
            };
            let Some(edited) = edited else {
                *project = original;
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse {
                        error: "wire edit cannot be applied to this route".to_string(),
                    }),
                )
                    .into_response();
            };
            vec![ChangeSetOperation::UpdateSchematicWire {
                module_id: module_id.clone(),
                wire_id,
                points: canonicalize_authored_wire(&edited)
                    .into_iter()
                    .map(|point| WirePoint {
                        x: point.x,
                        y: point.y,
                    })
                    .collect(),
            }]
        }
        WireCommitCommand::PlaceLabel { name, at, pin } => {
            match place_net_label_command(project, &module_id, &graphics, &name, at, pin.as_deref())
            {
                Ok(operations) => operations,
                Err((status, error)) => {
                    *project = original;
                    return (status, Json(ErrorResponse { error })).into_response();
                }
            }
        }
        WireCommitCommand::PlaceHierLabel { name, at, pin } => match place_hier_label_command(
            project,
            &module_id,
            &graphics,
            &name,
            at,
            pin.as_deref(),
        ) {
            Ok(operations) => operations,
            Err((status, error)) => {
                *project = original;
                return (status, Json(ErrorResponse { error })).into_response();
            }
        },
    };
    let changeset = ChangeSet {
        id: format!("wire-command-{module_id}"),
        author: "web-wire".to_string(),
        operations,
        rationale: Some("interactive authored wire command".to_string()),
        created_at: String::new(),
    };
    if let Err(error) = apply_changeset(project, &changeset) {
        *project = original;
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response();
    }
    refresh_geometric_nets_for_project(&state, project);
    state
        .project_history
        .write()
        .await
        .entry(id.clone())
        .or_default()
        .record(before, project.clone(), changeset.clone());
    let sheet = build_module_sheet(project, &module_id, &graphics)
        .map(|sheet| {
            let hierarchy =
                build_module_hierarchy_sheet(project, &module_id, &graphics, SCHEMATIC_WIDTH);
            let mut response = sheet_response_dto(&sheet, hierarchy);
            if let Some(module) = project.schematic.modules.get(&module_id) {
                response.annotation_contacts = annotation_contacts(&sheet, &module.layout);
                apply_sheet_connection_metadata(&mut response, module);
            }
            response
        })
        .expect("module was validated before wire command");
    let revision = state.persist_project(project);
    (
        StatusCode::OK,
        crate::revision_header(revision),
        Json(WireCommitResponse {
            project: project.clone(),
            applied_changeset_id: changeset.id,
            sheet,
        }),
    )
        .into_response()
}

type WireCommandResult = Result<Vec<ChangeSetOperation>, (StatusCode, String)>;

fn command_placement(at: Option<WirePoint>, pin: Option<&crate::sheet::SheetPin>) -> Option<Point> {
    at.map(|point| {
        canonicalize_authored_wire(&[Point {
            x: point.x,
            y: point.y,
        }])[0]
    })
    .or_else(|| pin.map(|pin| Point { x: pin.x, y: pin.y }))
}

fn command_target_pin<'a>(
    pins: &'a [crate::sheet::SheetPin],
    layout: &SchematicLayout,
    at: Option<&WirePoint>,
    pin_hint: Option<&str>,
    purpose: WireTargetPurpose,
) -> Option<&'a crate::sheet::SheetPin> {
    let resolved = at.and_then(|point| {
        let target = nearest_wire_target(pins, layout, point.x, point.y, None, purpose);
        (target.kind == "pin").then_some(target.pin).flatten()
    });
    resolved
        .as_deref()
        .or(pin_hint)
        .and_then(|token| pins.iter().find(|pin| pin.token == token))
}

fn next_wire_operation(
    module_id: &str,
    layout: &SchematicLayout,
    points: Vec<Point>,
) -> Option<ChangeSetOperation> {
    let points = canonicalize_authored_wire(&points);
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return None;
    };
    if near_wire_endpoint(*first, *last) {
        return None;
    }
    let mut ids = layout.wires.iter().map(|wire| wire.id.clone()).collect();
    Some(ChangeSetOperation::AddSchematicWire {
        module_id: module_id.to_string(),
        wire: SchematicWire {
            id: next_authored_wire_id(&mut ids, "wire"),
            points: points
                .into_iter()
                .map(|point| WirePoint {
                    x: point.x,
                    y: point.y,
                })
                .collect(),
        },
    })
}

fn label_mirrors_patch(
    module_id: &str,
    label_mirrors: std::collections::BTreeSet<String>,
) -> ChangeSetOperation {
    ChangeSetOperation::PatchModuleLayout {
        module_id: module_id.to_string(),
        components: None,
        instances: None,
        routes: None,
        labels: None,
        label_nets: None,
        label_mirrors: Some(label_mirrors),
        page: None,
        annotations: None,
        wire_links: None,
        wires: None,
    }
}

fn labels_patch(
    module_id: &str,
    labels: std::collections::BTreeMap<String, WirePoint>,
) -> ChangeSetOperation {
    ChangeSetOperation::PatchModuleLayout {
        module_id: module_id.to_string(),
        components: None,
        instances: None,
        routes: None,
        labels: Some(labels),
        label_nets: None,
        label_mirrors: None,
        page: None,
        annotations: None,
        wire_links: None,
        wires: None,
    }
}

fn annotations_patch(
    module_id: &str,
    annotations: std::collections::BTreeMap<String, SheetAnnotation>,
) -> ChangeSetOperation {
    ChangeSetOperation::PatchModuleLayout {
        module_id: module_id.to_string(),
        components: None,
        instances: None,
        routes: None,
        labels: None,
        label_nets: None,
        label_mirrors: None,
        page: None,
        annotations: Some(annotations),
        wire_links: None,
        wires: None,
    }
}

fn point_on_points(point: Point, points: &[WirePoint]) -> bool {
    points.windows(2).any(|pair| {
        let a = Point {
            x: pair[0].x,
            y: pair[0].y,
        };
        let b = Point {
            x: pair[1].x,
            y: pair[1].y,
        };
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let length_squared = dx * dx + dy * dy;
        if length_squared <= f64::EPSILON {
            return near_wire_endpoint(point, a);
        }
        let t = ((point.x - a.x) * dx + (point.y - a.y) * dy) / length_squared;
        if !(-0.0001..=1.0001).contains(&t) {
            return false;
        }
        near_wire_endpoint(
            point,
            Point {
                x: a.x + t * dx,
                y: a.y + t * dy,
            },
        )
    })
}

fn closest_annotation_segment(points: &[WirePoint], point: Point) -> Option<(f64, usize)> {
    points
        .windows(2)
        .enumerate()
        .filter_map(|(index, pair)| {
            let a = Point {
                x: pair[0].x,
                y: pair[0].y,
            };
            let b = Point {
                x: pair[1].x,
                y: pair[1].y,
            };
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let length_squared = dx * dx + dy * dy;
            (length_squared > f64::EPSILON).then(|| {
                let t = ((point.x - a.x) * dx + (point.y - a.y) * dy) / length_squared;
                let t = t.clamp(0.0, 1.0);
                let closest = Point {
                    x: a.x + t * dx,
                    y: a.y + t * dy,
                };
                ((point.x - closest.x).hypot(point.y - closest.y), index)
            })
        })
        .min_by(|left, right| {
            left.0
                .partial_cmp(&right.0)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

fn annotation_points_through_label(points: &[WirePoint], label_at: Point) -> Option<Vec<Point>> {
    // This is the old half-grid label affordance, now evaluated only on the
    // server. The inserted vertex makes the subsequently canonicalized route
    // pass through the actual saved label point rather than the raw diagonal.
    const LOOSE_LABEL_ATTACH_DISTANCE: f64 = 10.0;
    let (distance, segment) = closest_annotation_segment(points, label_at)?;
    if distance > LOOSE_LABEL_ATTACH_DISTANCE {
        return None;
    }
    let mut through = points[..=segment]
        .iter()
        .map(|point| Point {
            x: point.x,
            y: point.y,
        })
        .collect::<Vec<_>>();
    if through
        .last()
        .is_none_or(|last| !near_wire_endpoint(*last, label_at))
    {
        through.push(label_at);
    }
    through.extend(points[segment + 1..].iter().map(|point| Point {
        x: point.x,
        y: point.y,
    }));
    Some(through)
}

/// A loose drawing becomes an electrical wire only once a server-recognised
/// label and component pin both touch it. This is intentionally evaluated in
/// the label command; annotation hit testing never creates connectivity.
pub(super) fn realize_annotation_wires(
    annotations: &mut std::collections::BTreeMap<String, SheetAnnotation>,
    pins: &[crate::sheet::SheetPin],
    label_at: Point,
) -> Vec<Vec<Point>> {
    let realized_keys: Vec<(String, Vec<Point>)> = annotations
        .iter()
        .filter_map(|(key, annotation)| {
            let SheetAnnotation::Wire { points, .. } = annotation else {
                return None;
            };
            let has_pin = pins
                .iter()
                .any(|pin| point_on_points(Point { x: pin.x, y: pin.y }, points));
            has_pin
                .then(|| annotation_points_through_label(points, label_at))
                .flatten()
                .map(|points| (key.clone(), points))
        })
        .collect();
    let mut realized = Vec::new();
    for (key, points) in realized_keys {
        annotations.remove(&key);
        realized.push(points);
    }
    realized
}

/// Place a label and (where it hits a pin) create its visible electrical lead
/// as one server-owned command. The pointer is intent; pin attachment and the
/// stored route are recomputed from the current sheet under the project lock.
fn place_net_label_command(
    project: &Project,
    module_id: &str,
    graphics: &HashMap<String, SymbolGraphic>,
    name: &str,
    at: Option<WirePoint>,
    pin_hint: Option<&str>,
) -> WireCommandResult {
    let name = name.trim();
    if name.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "label name is required".to_string(),
        ));
    }
    let module = project.schematic.modules.get(module_id).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            format!("module not found: {module_id}"),
        )
    })?;
    let sheet = build_module_sheet(project, module_id, graphics).ok_or_else(|| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            "could not resolve sheet for label command".to_string(),
        )
    })?;
    let pin = command_target_pin(
        &sheet.pins,
        &module.layout,
        at.as_ref(),
        pin_hint,
        WireTargetPurpose::NetLabel,
    );
    let placement = command_placement(at, pin).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            "label placement or pin is required".to_string(),
        )
    })?;
    let mut labels = module.layout.labels.clone();
    let key = next_free_label_key(&labels, name);
    let leftward = pin.is_some_and(|pin| {
        label_reads_leftward(&sheet, &pin.token, Point { x: pin.x, y: pin.y }, placement)
    });
    labels.insert(
        key.clone(),
        WirePoint {
            x: placement.x,
            y: placement.y,
        },
    );
    let mut operations = vec![labels_patch(module_id, labels)];
    if leftward {
        let mut mirrors = module.layout.label_mirrors.clone();
        mirrors.insert(key);
        operations.push(label_mirrors_patch(module_id, mirrors));
    }
    let mut annotations = module.layout.annotations.clone();
    let realized = realize_annotation_wires(&mut annotations, &sheet.pins, placement);
    if !realized.is_empty() {
        operations.push(annotations_patch(module_id, annotations));
    }
    if let Some(pin) = pin {
        if let Some(operation) = next_wire_operation(
            module_id,
            &module.layout,
            vec![Point { x: pin.x, y: pin.y }, placement],
        ) {
            operations.push(operation);
        }
    }
    let mut ids = module
        .layout
        .wires
        .iter()
        .map(|wire| wire.id.clone())
        .collect();
    for points in realized {
        let points = canonicalize_authored_wire(&points);
        if points.len() >= 2 {
            operations.push(ChangeSetOperation::AddSchematicWire {
                module_id: module_id.to_string(),
                wire: SchematicWire {
                    id: next_authored_wire_id(&mut ids, "wire"),
                    points: points
                        .into_iter()
                        .map(|point| WirePoint {
                            x: point.x,
                            y: point.y,
                        })
                        .collect(),
                },
            });
        }
    }
    Ok(operations)
}

fn server_module_port_id(name: &str) -> String {
    let stripped: String = name
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
        .skip_while(|ch| !ch.is_ascii_alphabetic())
        .collect();
    if !stripped.is_empty() {
        return stripped;
    }
    let hash = name.encode_utf16().fold(0_u32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(unit as u32)
    });
    format!("port-{:x}", hash)
}

/// Server-owned hierarchical-label placement. The port, terminal location and
/// any pin attachment wire are one ChangeSet so a client cannot manufacture a
/// terminal-to-pin route or leave a half-applied connection behind.
fn place_hier_label_command(
    project: &Project,
    module_id: &str,
    graphics: &HashMap<String, SymbolGraphic>,
    name: &str,
    at: Option<WirePoint>,
    pin_hint: Option<&str>,
) -> WireCommandResult {
    let name = name.trim();
    if name.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "hierarchical label name is required".to_string(),
        ));
    }
    let module = project.schematic.modules.get(module_id).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            format!("module not found: {module_id}"),
        )
    })?;
    let sheet = build_module_sheet(project, module_id, graphics).ok_or_else(|| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            "could not resolve sheet for hierarchical label command".to_string(),
        )
    })?;
    let pin = command_target_pin(
        &sheet.pins,
        &module.layout,
        at.as_ref(),
        pin_hint,
        WireTargetPurpose::HierLabel,
    );
    let placement = command_placement(at, pin).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            "hierarchical label placement or pin is required".to_string(),
        )
    })?;
    let port = module.ports.iter().find(|port| port.name == name);
    let port_id = port
        .map(|port| port.id.clone())
        .unwrap_or_else(|| server_module_port_id(name));
    let mut labels = module.layout.labels.clone();
    labels.insert(
        format!("module-port:{port_id}"),
        WirePoint {
            x: placement.x,
            y: placement.y,
        },
    );
    let mut operations = Vec::new();
    if port.is_none() {
        operations.push(ChangeSetOperation::AddModulePort {
            module_id: module_id.to_string(),
            port: ModulePort {
                id: port_id,
                name: name.to_string(),
                direction: PortDirection::Input,
                signal_type: SignalType::Digital,
                width: 1,
                required: false,
                description: None,
            },
        });
    }
    operations.push(labels_patch(module_id, labels));
    if let Some(pin) = pin {
        // Leave a placed terminal vertically before running toward the pin.
        // Its text and horizontal terminal lead otherwise cover the entire
        // first stretch, making a real authored wire impossible to select.
        let pin_point = Point { x: pin.x, y: pin.y };
        let points = vec![
            placement,
            Point {
                x: placement.x,
                y: pin_point.y,
            },
            pin_point,
        ];
        if let Some(operation) = next_wire_operation(module_id, &module.layout, points) {
            operations.push(operation);
        }
    }
    Ok(operations)
}

pub(super) fn canonicalize_wire_add_intent(
    points: &[WirePoint],
    pins: &[crate::sheet::SheetPin],
    layout: &SchematicLayout,
) -> Vec<Point> {
    let mut intent = points
        .iter()
        .map(|point| Point {
            x: point.x,
            y: point.y,
        })
        .collect::<Vec<_>>();
    if let Some(first) = intent.first_mut() {
        let target = nearest_wire_target(
            pins,
            layout,
            first.x,
            first.y,
            None,
            WireTargetPurpose::Wire,
        );
        first.x = target.x;
        first.y = target.y;
    }
    if let Some(last) = intent.last_mut() {
        let target =
            nearest_wire_target(pins, layout, last.x, last.y, None, WireTargetPurpose::Wire);
        last.x = target.x;
        last.y = target.y;
    }
    canonicalize_wire_clear_of_sheet(&intent, pins, layout)
}

/// Canonicalize a two-point wire draft, choosing which way its single elbow
/// turns so the run does not cross a pin it does not end on (which would
/// silently join that pin to the net) and does not lie along a wire already on
/// the sheet (which hides the T junction a branch should show). Longer drafts
/// carry the operator's own corners and are canonicalized as drawn.
pub(super) fn canonicalize_wire_clear_of_sheet(
    draft: &[Point],
    pins: &[crate::sheet::SheetPin],
    layout: &SchematicLayout,
) -> Vec<Point> {
    let preferred = canonicalize_authored_wire(draft);
    if draft.len() != 2 || preferred.len() != 3 {
        return preferred;
    }
    let (start, corner, end) = (preferred[0], preferred[1], preferred[2]);
    let other_corner = if (corner.x - end.x).abs() <= f64::EPSILON {
        Point {
            x: start.x,
            y: end.y,
        }
    } else {
        Point {
            x: end.x,
            y: start.y,
        }
    };
    let alternative = vec![start, other_corner, end];
    if wire_route_cost(&alternative, pins, layout) < wire_route_cost(&preferred, pins, layout) {
        alternative
    } else {
        preferred
    }
}

/// How badly a candidate route sits on the sheet: every foreign pin it runs
/// over outweighs any amount of overlap with existing wires.
fn wire_route_cost(
    points: &[Point],
    pins: &[crate::sheet::SheetPin],
    layout: &SchematicLayout,
) -> f64 {
    const TOUCH: f64 = 0.5;
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 0.0;
    };
    let is_end = |x: f64, y: f64| {
        ((x - first.x).abs() <= TOUCH && (y - first.y).abs() <= TOUCH)
            || ((x - last.x).abs() <= TOUCH && (y - last.y).abs() <= TOUCH)
    };
    let on_segment = |a: Point, b: Point, x: f64, y: f64| {
        x >= a.x.min(b.x) - TOUCH
            && x <= a.x.max(b.x) + TOUCH
            && y >= a.y.min(b.y) - TOUCH
            && y <= a.y.max(b.y) + TOUCH
            && ((a.x - b.x).abs() <= TOUCH || (a.y - b.y).abs() <= TOUCH)
    };
    let foreign_pins = pins
        .iter()
        .filter(|pin| !is_end(pin.x, pin.y))
        .filter(|pin| {
            points
                .windows(2)
                .any(|pair| on_segment(pair[0], pair[1], pin.x, pin.y))
        })
        .count();

    let mut overlap = 0.0;
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        for wire in &layout.wires {
            for existing in wire.points.windows(2) {
                let (c, d) = (existing[0], existing[1]);
                let both_horizontal = (a.y - b.y).abs() <= TOUCH
                    && (c.y - d.y).abs() <= TOUCH
                    && (a.y - c.y).abs() <= TOUCH;
                let both_vertical = (a.x - b.x).abs() <= TOUCH
                    && (c.x - d.x).abs() <= TOUCH
                    && (a.x - c.x).abs() <= TOUCH;
                let shared = if both_horizontal {
                    a.x.max(b.x).min(c.x.max(d.x)) - a.x.min(b.x).max(c.x.min(d.x))
                } else if both_vertical {
                    a.y.max(b.y).min(c.y.max(d.y)) - a.y.min(b.y).max(c.y.min(d.y))
                } else {
                    0.0
                };
                overlap += shared.max(0.0);
            }
        }
    }
    foreign_pins as f64 * 1.0e6 + overlap
}

fn wire_axis(points: &[Point], segment_index: usize) -> Option<bool> {
    let (a, b) = (*points.get(segment_index)?, *points.get(segment_index + 1)?);
    if (a.y - b.y).abs() <= f64::EPSILON {
        Some(true)
    } else if (a.x - b.x).abs() <= f64::EPSILON {
        Some(false)
    } else {
        None
    }
}

pub(super) fn nearest_wire_segment(points: &[Point], at: Point) -> Option<usize> {
    points
        .windows(2)
        .enumerate()
        .filter_map(|(index, pair)| {
            let a = pair[0];
            let b = pair[1];
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let length_squared = dx * dx + dy * dy;
            (length_squared > f64::EPSILON).then(|| {
                let t = (((at.x - a.x) * dx + (at.y - a.y) * dy) / length_squared).clamp(0.0, 1.0);
                let x = a.x + t * dx;
                let y = a.y + t * dy;
                ((at.x - x).hypot(at.y - y), index)
            })
        })
        .min_by(|left, right| {
            left.0
                .partial_cmp(&right.0)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(_, index)| index)
}

pub(super) fn move_wire_segment(
    points: &[Point],
    segment_index: usize,
    coordinate: f64,
) -> Option<Vec<Point>> {
    // An L-shaped three-point route has no interior *run*, but its final run
    // is the bend handle the UI exposes. Expand it into a four-point dogleg
    // before moving the parallel middle run; both original endpoints survive.
    if points.len() == 3 && segment_index == 1 {
        let horizontal = wire_axis(points, segment_index)?;
        let start = points[0];
        let end = points[2];
        return Some(if horizontal {
            vec![
                start,
                Point {
                    x: start.x,
                    y: coordinate,
                },
                Point {
                    x: end.x,
                    y: coordinate,
                },
                end,
            ]
        } else {
            vec![
                start,
                Point {
                    x: coordinate,
                    y: start.y,
                },
                Point {
                    x: coordinate,
                    y: end.y,
                },
                end,
            ]
        });
    }
    if segment_index == 0 || segment_index + 2 >= points.len() {
        return None;
    }
    let horizontal = wire_axis(points, segment_index)?;
    let mut next = points.to_vec();
    if horizontal {
        next[segment_index].y = coordinate;
        next[segment_index + 1].y = coordinate;
    } else {
        next[segment_index].x = coordinate;
        next[segment_index + 1].x = coordinate;
    }
    Some(next)
}

pub(super) fn insert_wire_detour(
    points: &[Point],
    segment_index: usize,
    at: Point,
) -> Option<Vec<Point>> {
    let horizontal = wire_axis(points, segment_index)?;
    let start = points[segment_index];
    let end = points[segment_index + 1];
    let (axis_start, axis_end, requested) = if horizontal {
        (start.x, end.x, at.x)
    } else {
        (start.y, end.y, at.y)
    };
    let span = (axis_end - axis_start).abs();
    if span <= 2.0 {
        return None;
    }
    let half = 20.0_f64.min(span / 4.0);
    let direction = (axis_end - axis_start).signum();
    let centre = requested.clamp(
        axis_start.min(axis_end) + half,
        axis_start.max(axis_end) - half,
    );
    let first = centre - direction * half;
    let second = centre + direction * half;
    let detour = if horizontal {
        vec![
            Point {
                x: first,
                y: start.y,
            },
            Point {
                x: first,
                y: start.y + 20.0,
            },
            Point {
                x: second,
                y: start.y + 20.0,
            },
            Point {
                x: second,
                y: start.y,
            },
        ]
    } else {
        vec![
            Point {
                x: start.x,
                y: first,
            },
            Point {
                x: start.x + 20.0,
                y: first,
            },
            Point {
                x: start.x + 20.0,
                y: second,
            },
            Point {
                x: start.x,
                y: second,
            },
        ]
    };
    let mut next = points[..=segment_index].to_vec();
    next.extend(detour);
    next.extend_from_slice(&points[segment_index + 1..]);
    Some(next)
}

fn remove_wire_segment(points: &[Point], segment_index: usize) -> Option<Vec<Point>> {
    if segment_index == 0 || segment_index + 2 >= points.len() {
        return None;
    }
    let before = points[segment_index - 1];
    let after = points[segment_index + 2];
    let mut next = points[..segment_index].to_vec();
    if (before.x - after.x).abs() > f64::EPSILON && (before.y - after.y).abs() > f64::EPSILON {
        next.push(Point {
            x: after.x,
            y: before.y,
        });
    }
    next.extend_from_slice(&points[segment_index + 2..]);
    Some(next)
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum WireTargetPurpose {
    #[default]
    Wire,
    NetLabel,
    HierLabel,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WireTargetRequest {
    pub(crate) x: f64,
    pub(crate) y: f64,
    /// Omitted selects the project top sheet.
    pub(crate) module_id: Option<String>,
    pub(crate) exclude_pin: Option<String>,
    /// Different server-owned tools may retain different attachment reaches.
    /// The browser names a purpose but never supplies a distance.
    #[serde(default)]
    purpose: WireTargetPurpose,
}

#[derive(Debug, Serialize)]
pub(crate) struct WireTargetResponse {
    /// `pin`, `label`, `wire`, or `none`. The target is resolved from the
    /// persisted sheet; clients only use it for hover and gesture intent.
    pub(crate) kind: &'static str,
    pub(crate) pin: Option<String>,
    pub(crate) label_key: Option<String>,
    pub(crate) wire_id: Option<String>,
    pub(crate) x: f64,
    pub(crate) y: f64,
}

/// Resolve what a wire gesture is aimed at against the authoritative sheet.
/// The browser supplies only a pointer coordinate; hit-test geometry and the
/// snap decision remain server-owned alongside the pins and connectivity.
pub(crate) async fn resolve_schematic_wire_target(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<WireTargetRequest>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    let module_id = request
        .module_id
        .as_deref()
        .unwrap_or(project.schematic.top_module_id.as_str());
    let graphics = project_symbol_graphics(&state, project);
    let Some(sheet) = build_module_sheet(project, module_id, &graphics) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("module not found: {module_id}"),
            }),
        )
            .into_response();
    };
    let target = nearest_wire_target(
        &sheet.pins,
        project
            .schematic
            .modules
            .get(module_id)
            .map(|module| &module.layout)
            .expect("module matched sheet"),
        request.x,
        request.y,
        request.exclude_pin.as_deref(),
        request.purpose,
    );
    (StatusCode::OK, Json(target)).into_response()
}

pub(super) fn nearest_wire_target(
    pins: &[crate::sheet::SheetPin],
    layout: &SchematicLayout,
    x: f64,
    y: f64,
    exclude_pin: Option<&str>,
    purpose: WireTargetPurpose,
) -> WireTargetResponse {
    let snap_distance = match purpose {
        WireTargetPurpose::Wire => 16.0,
        // Hierarchical labels intentionally attach from their text/terminal
        // offset. This preserves the established 60×40 px drop affordance,
        // with the decision still made against the authoritative sheet.
        WireTargetPurpose::NetLabel | WireTargetPurpose::HierLabel => 96.0,
    };
    let pin = pins
        .iter()
        .filter(|pin| exclude_pin != Some(pin.token.as_str()))
        .filter_map(|pin| {
            let distance = (pin.x - x).hypot(pin.y - y);
            (distance <= snap_distance).then_some((distance, pin))
        })
        .min_by(|(left, _), (right, _)| {
            left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal)
        });
    if let Some((_, pin)) = pin {
        return WireTargetResponse {
            kind: "pin",
            pin: Some(pin.token.clone()),
            label_key: None,
            wire_id: None,
            x: pin.x,
            y: pin.y,
        };
    }
    let label = layout
        .labels
        .iter()
        .filter_map(|(key, point)| {
            let distance = (point.x - x).hypot(point.y - y);
            (distance <= snap_distance).then_some((distance, key, point))
        })
        .min_by(|(left, _, _), (right, _, _)| {
            left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal)
        });
    if let Some((_, key, point)) = label {
        return WireTargetResponse {
            kind: "label",
            pin: None,
            label_key: Some(key.clone()),
            wire_id: None,
            x: point.x,
            y: point.y,
        };
    }
    let wire = layout
        .wires
        .iter()
        .filter_map(|wire| {
            closest_point_on_wire(&wire.points, x, y).map(|(distance, x, y)| (distance, wire, x, y))
        })
        .filter(|(distance, _, _, _)| *distance <= snap_distance)
        .min_by(|(left, _, _, _), (right, _, _, _)| {
            left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal)
        });
    if let Some((_, wire, x, y)) = wire {
        return WireTargetResponse {
            kind: "wire",
            pin: None,
            label_key: None,
            wire_id: Some(wire.id.clone()),
            x,
            y,
        };
    }
    WireTargetResponse {
        kind: "none",
        pin: None,
        label_key: None,
        wire_id: None,
        x,
        y,
    }
}

fn closest_point_on_wire(points: &[WirePoint], x: f64, y: f64) -> Option<(f64, f64, f64)> {
    points
        .windows(2)
        .filter_map(|pair| {
            let a = &pair[0];
            let b = &pair[1];
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let length_squared = dx * dx + dy * dy;
            (length_squared > f64::EPSILON).then(|| {
                let t = (((x - a.x) * dx + (y - a.y) * dy) / length_squared).clamp(0.0, 1.0);
                let px = a.x + t * dx;
                let py = a.y + t * dy;
                ((x - px).hypot(y - py), px, py)
            })
        })
        .min_by(|left, right| {
            left.0
                .partial_cmp(&right.0)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

/// How an intent-level pin connection appears on the sheet.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub(crate) enum ConnectPinsStyle {
    #[default]
    Wire,
    /// One ordinary named label at each pin. Labels with the same name connect
    /// as they do in KiCad; this is not the old non-selectable stub rendering.
    Label,
}

/// MCP (and future non-pointer clients) describe intent as pins and a name.
/// The server resolves the pin coordinates, chooses an obstacle-aware initial
/// route, and persists the resulting polylines just like the interactive wire
/// tool does.
#[derive(Debug, Deserialize)]
pub(crate) struct ConnectPinsAsWireRequest {
    pub(crate) pins: Vec<String>,
    pub(crate) net_name: String,
    #[serde(default)]
    pub(crate) style: ConnectPinsStyle,
    /// Omitted means the top-level sheet.
    #[serde(default)]
    pub(crate) module_id: Option<String>,
}

pub(crate) async fn connect_pins_as_wire(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<ConnectPinsAsWireRequest>,
) -> impl IntoResponse {
    connect_pin_batch(id, state, vec![request]).await
}

#[derive(Debug, Deserialize)]
pub(crate) struct ConnectNetsRequest {
    pub(crate) nets: Vec<ConnectPinsAsWireRequest>,
}

/// One transaction and undo entry; no partial netlist survives a bad pin.
pub(crate) async fn connect_nets(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<ConnectNetsRequest>,
) -> impl IntoResponse {
    connect_pin_batch(id, state, request.nets).await
}

async fn connect_pin_batch(
    id: String,
    state: AppState,
    requests: Vec<ConnectPinsAsWireRequest>,
) -> axum::response::Response {
    let failure =
        |status, message: String| (status, Json(ErrorResponse { error: message })).into_response();
    if requests.is_empty() || requests.len() > 256 {
        return failure(
            StatusCode::BAD_REQUEST,
            "nets must contain 1..256 connections".into(),
        );
    }
    if requests
        .iter()
        .any(|r| r.net_name.trim().is_empty() || r.pins.is_empty())
    {
        return failure(
            StatusCode::BAD_REQUEST,
            "net_name and at least one pin are required".into(),
        );
    }
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return failure(StatusCode::NOT_FOUND, format!("project not found: {id}"));
    };
    let before = project.clone();
    let mut candidate = before.clone();
    let graphics = project_symbol_graphics(&state, &candidate);
    migrate::freeze_wires(&mut candidate, &graphics);
    let mut operations = Vec::new();
    for request in &requests {
        match author_pin_connection(&mut candidate, &graphics, request) {
            Ok(ops) => operations.extend(ops),
            Err(message) => return failure(StatusCode::UNPROCESSABLE_ENTITY, message),
        }
    }
    // Check the requested physical pin membership, not just successful writes.
    // Crossed wires or conflicting labels must never silently rename a net.
    for request in &requests {
        let module_id = request
            .module_id
            .as_ref()
            .unwrap_or(&candidate.schematic.top_module_id);
        let module = &candidate.schematic.modules[module_id];
        let net = module
            .nets
            .iter()
            .find(|net| net.name == request.net_name.trim());
        for token in &request.pins {
            let present = net.is_some_and(|net| {
                net.endpoints.iter().any(|ep| {
                    matches!(ep, NetEndpoint::ComponentPin { component_id, pin }
                    if format!("{component_id}:{pin}") == *token)
                })
            });
            if !present {
                return failure(StatusCode::UNPROCESSABLE_ENTITY,
                    format!("connection postcondition failed: {} must contain {token}; inspect conflicting labels/wires", request.net_name));
            }
        }
    }
    let changeset = ChangeSet {
        id: format!("connect-nets-{}", candidate.schematic.top_module_id),
        author: "mcp-wire".into(),
        operations,
        rationale: Some(format!("connect {} nets atomically", requests.len())),
        created_at: String::new(),
    };
    *project = candidate;
    state
        .project_history
        .write()
        .await
        .entry(id)
        .or_default()
        .record(before, project.clone(), changeset.clone());
    let revision = state.persist_project(project);
    (
        StatusCode::OK,
        crate::revision_header(revision),
        Json(ChangeSetApplyResponse {
            project: project.clone(),
            applied_changeset_id: changeset.id,
        }),
    )
        .into_response()
}

fn author_pin_connection(
    project: &mut Project,
    graphics: &HashMap<String, SymbolGraphic>,
    request: &ConnectPinsAsWireRequest,
) -> Result<Vec<ChangeSetOperation>, String> {
    let net_name = request.net_name.trim();
    let module_id = request
        .module_id
        .clone()
        .unwrap_or_else(|| project.schematic.top_module_id.clone());
    let sheet = build_module_sheet(project, &module_id, graphics)
        .ok_or_else(|| format!("could not resolve sheet for module {module_id}"))?;
    let mut resolved = Vec::with_capacity(request.pins.len());
    for token in &request.pins {
        let pin = sheet
            .pins
            .iter()
            .find(|pin| pin.token == *token)
            .ok_or_else(|| format!("pin is not placed on this sheet: {token}"))?;
        if !resolved.iter().any(|(existing, _)| existing == token) {
            resolved.push((token.clone(), Point { x: pin.x, y: pin.y }));
        }
    }
    let (mut labels, mut label_nets, mut label_mirrors, existing_wires) = {
        let module = project
            .schematic
            .modules
            .get(&module_id)
            .expect("module checked above");
        (
            module.layout.labels.clone(),
            module.layout.label_nets.clone(),
            module.layout.label_mirrors.clone(),
            module.layout.wires.clone(),
        )
    };
    let mut taken_wire_ids: std::collections::BTreeSet<String> =
        existing_wires.into_iter().map(|wire| wire.id).collect();
    let mut operations = Vec::new();

    match request.style {
        ConnectPinsStyle::Wire => {
            for pair in resolved.windows(2) {
                let wire_id = next_authored_wire_id(&mut taken_wire_ids, "mcp-wire");
                let line = NetLine {
                    key: wire_id.clone(),
                    name: net_name.to_string(),
                    from_pin: pair[0].0.clone(),
                    to_pin: pair[1].0.clone(),
                    start: pair[0].1,
                    end: pair[1].1,
                };
                operations.push(ChangeSetOperation::AddSchematicWire {
                    module_id: module_id.clone(),
                    wire: SchematicWire {
                        id: wire_id,
                        points: route_net_line(&line, &sheet.boxes, None)
                            .into_iter()
                            .map(|point| WirePoint {
                                x: point.x,
                                y: point.y,
                            })
                            .collect(),
                    },
                });
            }
            // A local label at the first pin names the geometric component.
            // It is an ordinary KiCad-style label object, not presentation
            // metadata attached to the pin or to the route.
            let first = &resolved[0];
            let key = next_free_label_key(&labels, net_name);
            if label_reads_leftward(&sheet, &first.0, first.1, first.1) {
                label_mirrors.insert(key.clone());
            }
            labels.insert(
                key,
                WirePoint {
                    x: first.1.x,
                    y: first.1.y,
                },
            );
        }
        ConnectPinsStyle::Label => {
            // Global/long nets are expressed as labels directly on their
            // pins. There is no generated "stub wire": each label is a
            // selectable object at its electrical anchor and equal names join
            // through the geometric net solver.
            label_nets.remove(net_name);
            for (token, point) in &resolved {
                let key = next_free_label_key(&labels, net_name);
                if label_reads_leftward(&sheet, token, *point, *point) {
                    label_mirrors.insert(key.clone());
                }
                labels.insert(
                    key,
                    WirePoint {
                        x: point.x,
                        y: point.y,
                    },
                );
            }
        }
    }
    operations.push(ChangeSetOperation::PatchModuleLayout {
        module_id: module_id.clone(),
        components: None,
        instances: None,
        routes: None,
        labels: Some(labels),
        label_nets: Some(label_nets),
        label_mirrors: Some(label_mirrors),
        page: None,
        annotations: None,
        wire_links: None,
        wires: None,
    });
    let changeset = ChangeSet {
        id: "author-pin-connection".into(),
        author: "mcp-wire".into(),
        operations: operations.clone(),
        rationale: None,
        created_at: String::new(),
    };
    apply_changeset(project, &changeset).map_err(|error| error.to_string())?;
    refresh_geometric_nets(project, graphics);
    Ok(operations)
}

fn next_authored_wire_id(taken: &mut std::collections::BTreeSet<String>, prefix: &str) -> String {
    for index in 1_u64.. {
        let candidate = format!("{prefix}-{index}");
        if taken.insert(candidate.clone()) {
            return candidate;
        }
    }
    unreachable!("an unbounded integer range always finds a free wire id")
}
