//! `POST /api/v1/projects/:id/board/mechanical-constraints/preview`: bring
//! what the enclosure decided back to the board. The constraints are written
//! in the frame of a board-3d export (mm, Y up, Z = 0 on the bottom face) and
//! quote that export's mechanical fingerprint. They become one ordinary
//! ChangeSet of board operations — outline, part moves and locks, and
//! design-intent keep-outs — previewed on a clone and registered as a
//! candidate, so `apply_board_candidate` applies exactly what was reviewed.
use crate::auth::State;
use crate::projects::board_preview::preview_board_changeset_for_project;
use crate::{AppState, ComponentFootprint};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use board_engine_rs::board::mechanical::{self, ModelLibrary, Options};
use board_engine_rs::common::footprint::{collect_part_pad_flashes, resolve_part_geometry};
use board_engine_rs::common::geometry::transform_footprint_point;
use core_rs::{
    BoardKeepout, BoardOutline, BoardPartLock, ChangeSet, ChangeSetOperation, OutlineCorner,
    OutlineVertex, Project,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

pub(crate) const SCHEMA: &str = "air-eda.mechanical-constraints/1";
/// Keep-outs this import owns carry this prefix; the constraints file is the
/// whole truth about them, so ones it no longer lists are removed.
const OWNED: &str = "mech-";
/// Positions closer than this (canvas units, 0.01 µm) are the same.
const SAME: f64 = 1e-4;
/// New issues of these kinds are what a new constraint is meant to reveal;
/// they do not block applying it.
const INTENT_CODES: [&str; 3] = [
    "BOARD_COMPONENT_HEIGHT",
    "BOARD_COMPONENT_HEIGHT_UNVERIFIED",
    "BOARD_KEEPOUT_VIOLATION",
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Constraints {
    schema: String,
    /// `mechanical_fingerprint` of the export these numbers were taken from.
    based_on: String,
    #[serde(default)]
    outline: Option<OutlineSpec>,
    #[serde(default)]
    parts: Vec<PartSpec>,
    #[serde(default)]
    height_limits: Vec<ZoneSpec>,
    #[serde(default)]
    keepouts: Vec<ZoneSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum OutlineSpec {
    Polygon { vertices: Vec<VertexSpec> },
    Circle { center: [f64; 2], radius_mm: f64 },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct VertexSpec {
    point: [f64; 2],
    #[serde(default)]
    corner: Option<CornerSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum CornerSpec {
    Sharp,
    Chamfer { size_mm: f64 },
    Fillet { radius_mm: f64 },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartSpec {
    #[serde(default)]
    part_id: Option<String>,
    #[serde(default)]
    refdes: Option<String>,
    /// Where the footprint origin goes (as `parts[].origin` in mech.json).
    #[serde(default)]
    origin: Option<[f64; 2]>,
    /// Where the part's single drilled hole goes (mounting holes).
    #[serde(default)]
    hole_center: Option<[f64; 2]>,
    /// The editor's rotation value, as `parts[].rotation_deg`.
    #[serde(default)]
    rotation_deg: Option<f64>,
    /// Lock the part where the enclosure needs it (default true).
    #[serde(default)]
    lock: Option<bool>,
    /// Allowed play from the locked position, mm.
    #[serde(default)]
    tolerance_mm: Option<f64>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ZoneSpec {
    polygon: Vec<[f64; 2]>,
    /// "top" | "bottom" | "both"
    side: String,
    #[serde(default)]
    max_height_mm: Option<f64>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct PreviewRequest {
    constraints: Constraints,
    /// Accept constraints written against an older export.
    #[serde(default)]
    allow_drift: bool,
    /// Allow moving or unlocking parts that are locked.
    #[serde(default)]
    unlock_locked: bool,
}

struct Frame {
    origin: [f64; 2],
}

impl Frame {
    fn canvas(&self, p: [f64; 2]) -> [f64; 2] {
        [self.origin[0] + 10.0 * p[0], self.origin[1] - 10.0 * p[1]]
    }
}

fn finite(p: [f64; 2]) -> bool {
    p.iter().all(|v| v.is_finite())
}

/// The ChangeSet the constraints call for, against the board as it is.
pub(crate) fn plan(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    models: Option<&dyn ModelLibrary>,
    request: &PreviewRequest,
) -> Result<(Vec<ChangeSetOperation>, Value), (StatusCode, Value)> {
    let bad = |message: String| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({ "error": message }),
        )
    };
    let c = &request.constraints;
    if c.schema != SCHEMA {
        return Err(bad(format!("schema must be {SCHEMA}")));
    }
    let export = mechanical::export(project, library, models, Options::default()).map_err(bad)?;
    let current = export.json.mechanical_fingerprint.clone();
    let drifted = current != c.based_on;
    if drifted && !request.allow_drift {
        return Err((
            StatusCode::CONFLICT,
            json!({
                "error": "the board changed since the export these constraints were written against; export again, or pass allow_drift to apply them in the current frame",
                "based_on": c.based_on,
                "current_fingerprint": current,
            }),
        ));
    }
    let frame = Frame {
        origin: export.json.frame.origin_canvas,
    };
    let board = &project.board;
    let mut ops = Vec::new();
    let mut notes = Vec::new();

    // ── Outline ────────────────────────────────────────────────────────────
    if let Some(spec) = &c.outline {
        let outline = match spec {
            OutlineSpec::Circle { center, radius_mm } => {
                if !(finite(*center) && radius_mm.is_finite() && *radius_mm > 0.0) {
                    return Err(bad(
                        "outline circle needs a finite centre and a positive radius".into(),
                    ));
                }
                BoardOutline::Circle {
                    center: frame.canvas(*center),
                    radius: radius_mm * 10.0,
                }
            }
            OutlineSpec::Polygon { vertices } => {
                let mut out = Vec::new();
                for v in vertices {
                    if !finite(v.point) {
                        return Err(bad("outline vertices must be finite".into()));
                    }
                    let corner = match v.corner {
                        None | Some(CornerSpec::Sharp) => OutlineCorner::Sharp,
                        Some(CornerSpec::Chamfer { size_mm }) => OutlineCorner::Chamfer {
                            size: size_mm * 10.0,
                        },
                        Some(CornerSpec::Fillet { radius_mm }) => OutlineCorner::Fillet {
                            size: radius_mm * 10.0,
                        },
                    };
                    out.push(OutlineVertex {
                        point: frame.canvas(v.point),
                        corner,
                    });
                }
                BoardOutline::Polygon { vertices: out }
            }
        };
        outline
            .validate()
            .map_err(|e| bad(format!("outline: {e}")))?;
        let same = board.outline.as_ref().is_some_and(|current| {
            serde_json::to_value(current).ok().map(|v| round_value(&v))
                == serde_json::to_value(&outline).ok().map(|v| round_value(&v))
        });
        if !same {
            // A drawn legacy outline would otherwise stay on Edge.Cuts too.
            for trace in board.traces.iter().filter(|t| t.layer == "board_outline") {
                ops.push(ChangeSetOperation::RemoveTrace {
                    trace_id: trace.id.clone(),
                });
            }
            ops.push(ChangeSetOperation::SetBoardOutline {
                outline: Some(outline),
            });
        }
    }

    // ── Parts ──────────────────────────────────────────────────────────────
    let holes = collect_part_pad_flashes(project, library);
    let mut seen = BTreeMap::new();
    for spec in &c.parts {
        let matches: Vec<_> = board
            .parts
            .iter()
            .filter(|p| match (&spec.part_id, &spec.refdes) {
                (Some(id), _) => &p.id == id,
                (None, Some(refdes)) => &p.refdes == refdes,
                (None, None) => false,
            })
            .collect();
        let name = spec
            .part_id
            .clone()
            .or(spec.refdes.clone())
            .unwrap_or_default();
        let part = match matches[..] {
            [one] => one,
            [] => return Err(bad(format!("parts: no part {name}"))),
            _ => {
                return Err(bad(format!(
                    "parts: designator {name} is not unique; name it by part_id"
                )))
            }
        };
        if seen.insert(part.id.clone(), ()).is_some() {
            return Err(bad(format!("parts: {} is listed twice", part.id)));
        }
        let geometry = resolve_part_geometry(&part.footprint_ref, library)
            .ok_or_else(|| bad(format!("parts: {} has no footprint geometry", part.refdes)))?;
        let rotation = spec.rotation_deg.unwrap_or(part.rotation);
        if !rotation.is_finite() {
            return Err(bad(format!(
                "parts: {} rotation must be finite",
                part.refdes
            )));
        }
        // The footprint-local point that must land on the target.
        let (local, target) = match (spec.origin, spec.hole_center) {
            (Some(_), Some(_)) => {
                return Err(bad(format!(
                    "parts: {} gives both origin and hole_center",
                    part.refdes
                )))
            }
            (Some(origin), None) => {
                let o = library
                    .get(part.footprint_ref.trim())
                    .and_then(|e| e.origin)
                    .unwrap_or([geometry.width / 2.0, geometry.height / 2.0]);
                (Some(o), Some(origin))
            }
            (None, Some(center)) => {
                let drilled: Vec<_> = geometry.pads.iter().filter(|p| p.plated).collect();
                let [pad] = drilled[..] else {
                    return Err(bad(format!(
                        "parts: {} has {} drilled holes; hole_center needs exactly one",
                        part.refdes,
                        drilled.len()
                    )));
                };
                (Some([pad.cx, pad.cy]), Some(center))
            }
            (None, None) => (None, None),
        };
        let mut moved = None;
        if let (Some(local), Some(target)) = (local, target) {
            if !finite(target) {
                return Err(bad(format!("parts: {} target must be finite", part.refdes)));
            }
            let t = frame.canvas(target);
            let (lx, ly) = transform_footprint_point(
                geometry.width,
                geometry.height,
                rotation,
                part.flipped,
                local[0],
                local[1],
            );
            let (x, y) = (t[0] - lx, t[1] - ly);
            if (x - part.x).abs() > SAME
                || (y - part.y).abs() > SAME
                || (rotation - part.rotation).abs() > 1e-9
            {
                moved = Some((x, y));
            }
        } else if (rotation - part.rotation).abs() > 1e-9 {
            moved = Some((part.x, part.y));
        }
        let want_lock = spec.lock.unwrap_or(true);
        let lock = want_lock.then(|| BoardPartLock {
            reason: Some(match &spec.reason {
                Some(r) => format!("enclosure: {r}"),
                None => "enclosure".to_string(),
            }),
            tolerance_mm: spec.tolerance_mm,
            anchor: None,
        });
        let locked = part.lock.is_some();
        if locked && (moved.is_some() || (!want_lock)) && !request.unlock_locked {
            return Err((
                StatusCode::CONFLICT,
                json!({
                    "error": format!("{} is locked ({}); pass unlock_locked to move or unlock it", part.refdes,
                        part.lock.as_ref().and_then(|l| l.reason.clone()).unwrap_or_default()),
                    "part_id": part.id,
                }),
            ));
        }
        if let Some((x, y)) = moved {
            if locked {
                ops.push(ChangeSetOperation::SetPartLock {
                    part_id: part.id.clone(),
                    lock: None,
                });
            }
            ops.push(ChangeSetOperation::MovePart {
                part_id: part.id.clone(),
                x: Some(x),
                y: Some(y),
                rotation: Some(rotation),
                flipped: None,
                layer: None,
            });
        }
        let lock_now = if moved.is_some() {
            None
        } else {
            part.lock.clone()
        };
        let same_lock = match (&lock_now, &lock) {
            (Some(a), Some(b)) => a.reason == b.reason && a.tolerance_mm == b.tolerance_mm,
            (None, None) => true,
            _ => false,
        };
        if !same_lock {
            ops.push(ChangeSetOperation::SetPartLock {
                part_id: part.id.clone(),
                lock,
            });
        }
        if spec.hole_center.is_some() && !holes.iter().any(|(f, _)| f.refdes == part.refdes) {
            notes.push(format!(
                "{}: no drilled hole found on the placed board",
                part.refdes
            ));
        }
    }

    // ── Keep-outs ──────────────────────────────────────────────────────────
    let mut wanted = BTreeMap::new();
    for (kind, zones) in [("height", &c.height_limits), ("parts", &c.keepouts)] {
        for zone in zones {
            if zone.polygon.len() < 3 || !zone.polygon.iter().all(|p| finite(*p)) {
                return Err(bad(format!(
                    "{kind} zone needs three or more finite points"
                )));
            }
            let layers: Vec<String> = match zone.side.as_str() {
                "top" => vec!["front_copper".into()],
                "bottom" => vec!["back_copper".into()],
                "both" => vec!["front_copper".into(), "back_copper".into()],
                other => {
                    return Err(bad(format!(
                        "{kind} zone side must be top, bottom or both, not {other}"
                    )))
                }
            };
            let max = match (kind, zone.max_height_mm) {
                ("height", Some(h)) if h.is_finite() && h >= 0.0 => Some(h),
                ("height", _) => {
                    return Err(bad(
                        "height_limits need a finite max_height_mm of zero or more".into(),
                    ))
                }
                (_, None) => None,
                (_, Some(_)) => {
                    return Err(bad(
                        "keepouts take no max_height_mm; use height_limits".into()
                    ))
                }
            };
            let outline: Vec<[f64; 2]> = zone.polygon.iter().map(|p| frame.canvas(*p)).collect();
            let identity = json!([kind, zone.polygon, zone.side, max, zone.reason]);
            let id = format!(
                "{OWNED}{}",
                &Sha256::digest(identity.to_string().as_bytes())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()[..12]
            );
            wanted.insert(
                id.clone(),
                BoardKeepout {
                    id,
                    outline,
                    layers,
                    forbid_parts: kind == "parts",
                    forbid_traces: false,
                    forbid_vias: false,
                    forbid_pours: false,
                    max_component_height_mm: max,
                    reason: Some(match &zone.reason {
                        Some(r) => format!("enclosure: {r}"),
                        None => "enclosure".to_string(),
                    }),
                },
            );
        }
    }
    for keepout in board.keepouts.iter().filter(|k| k.id.starts_with(OWNED)) {
        if !wanted.contains_key(&keepout.id) {
            ops.push(ChangeSetOperation::RemoveBoardKeepout {
                keepout_id: keepout.id.clone(),
            });
        }
    }
    for (id, keepout) in wanted {
        if !board.keepouts.iter().any(|k| k.id == id) {
            ops.push(ChangeSetOperation::AddBoardKeepout { keepout });
        }
    }
    Ok((
        ops,
        json!({
            "based_on": c.based_on,
            "current_fingerprint": current,
            "drifted": drifted,
            "notes": notes,
        }),
    ))
}

/// JSON with numbers rounded to 1e-6, for comparing geometry.
fn round_value(v: &Value) -> Value {
    match v {
        Value::Number(n) => n
            .as_f64()
            .map(|f| json!((f * 1e6).round() / 1e6))
            .unwrap_or_else(|| v.clone()),
        Value::Array(a) => Value::Array(a.iter().map(round_value).collect()),
        Value::Object(o) => {
            Value::Object(o.iter().map(|(k, v)| (k.clone(), round_value(v))).collect())
        }
        _ => v.clone(),
    }
}

fn describe(op: &ChangeSetOperation) -> Value {
    match op {
        ChangeSetOperation::SetBoardOutline { .. } => json!({"op": "set_board_outline"}),
        ChangeSetOperation::RemoveTrace { trace_id } => {
            json!({"op": "remove_trace", "trace_id": trace_id})
        }
        ChangeSetOperation::MovePart {
            part_id,
            x,
            y,
            rotation,
            ..
        } => {
            json!({"op": "move_part", "part_id": part_id, "x": x, "y": y, "rotation": rotation})
        }
        ChangeSetOperation::SetPartLock { part_id, lock } => {
            json!({"op": "set_part_lock", "part_id": part_id, "locked": lock.is_some()})
        }
        ChangeSetOperation::AddBoardKeepout { keepout } => json!({
            "op": "add_board_keepout", "keepout_id": keepout.id, "layers": keepout.layers,
            "forbid_parts": keepout.forbid_parts, "max_component_height_mm": keepout.max_component_height_mm,
        }),
        ChangeSetOperation::RemoveBoardKeepout { keepout_id } => {
            json!({"op": "remove_board_keepout", "keepout_id": keepout_id})
        }
        other => {
            json!({"op": format!("{other:?}").split([' ', '{']).next().unwrap_or("").to_string()})
        }
    }
}

pub(crate) async fn preview_mechanical_constraints(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<PreviewRequest>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": format!("project not found: {id}")})),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    let models = mechanical::shared_model_library();
    let (ops, mut out) = match plan(project, &library, models, &request) {
        Ok(v) => v,
        Err((status, body)) => return (status, Json(body)).into_response(),
    };
    out["operation_count"] = json!(ops.len());
    out["operations"] = Value::Array(ops.iter().map(describe).collect());
    if ops.is_empty() {
        out["next_action"] =
            json!("The board already matches these constraints; nothing to apply.");
        return Json(out).into_response();
    }
    let changeset = ChangeSet {
        id: format!(
            "mechanical-constraints-{}",
            request
                .constraints
                .based_on
                .chars()
                .take(12)
                .collect::<String>()
        ),
        author: "mechanical-constraints".into(),
        created_at: String::new(),
        rationale: Some("Apply enclosure constraints from mechanical CAD".into()),
        operations: ops,
    };
    let result =
        match preview_board_changeset_for_project(project, &library, &state.paths.root, &changeset)
        {
            Ok(r) => r,
            Err(e) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({"error": e, "operations": out["operations"]})),
                )
                    .into_response()
            }
        };
    // A height limit or keep-out exists to reveal the parts that break it.
    let intent: Vec<_> = result
        .regression_issues
        .iter()
        .filter(|i| INTENT_CODES.contains(&i.code.as_str()))
        .collect();
    let only_intent = !result.would_apply || result.regression_issues.len() == intent.len();
    let safe = result.would_apply && (result.safe_to_apply || only_intent);
    let (candidate_id, base_revision) =
        crate::preview_candidates::register(&state, project, &changeset, safe);
    out["candidate_id"] = json!(candidate_id);
    out["base_revision"] = json!(base_revision.to_string());
    out["safe_to_apply"] = json!(safe);
    out["revealed_intent_issues"] = json!(intent);
    out["preview"] = json!({
        "would_apply": result.would_apply,
        "board_safe_to_apply": result.safe_to_apply,
        "regression_issue_count": result.regression_issue_count,
        "regression_issues": result.regression_issues.iter().take(20).collect::<Vec<_>>(),
        "new_issue_count": result.new_issue_count,
        "before_issue_counts": result.before_issue_counts,
        "after_issue_counts": result.after_issue_counts,
        "moved_parts": result.moved_parts,
    });
    out["next_action"] = json!(if safe {
        if intent.is_empty() {
            "Show the user the operations, then apply with apply_board_candidate(candidate_id)."
                .to_string()
        } else {
            format!("Applying keeps {} new height/keep-out issue(s) on the board for placement to fix (revealed_intent_issues). Show them to the user, then apply with apply_board_candidate(candidate_id).", intent.len())
        }
    } else {
        "Not safe: the change regresses copper, outline or manufacturing checks (preview.regression_issues). Fix the constraints or the board first.".to_string()
    });
    Json(out).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 6 x 4 mm footprint, origin 2 mm from its left, with one Ø1 mm NPTH.
    fn footprint() -> Value {
        json!({
            "ref": "T:MH", "units": "canvas", "width": 60.0, "height": 40.0, "origin": [20.0, 20.0],
            "body": {"x": 0.0, "y": 0.0, "width": 60.0, "height": 40.0},
            "pads": [{"pin": "1", "x": 0.0, "y": 10.0, "width": 20.0, "height": 20.0, "shape": "circle",
                      "hole_width": 10.0, "hole_height": 10.0}]
        })
    }

    fn board() -> (Project, HashMap<String, ComponentFootprint>) {
        let mut p = Project::new("mech-c");
        p.board.outline = Some(
            serde_json::from_value(json!({"kind": "polygon", "vertices": [
                {"point": [100.0, 100.0]}, {"point": [500.0, 100.0], "corner": {"kind": "fillet", "size": 30.0}},
                {"point": [500.0, 400.0]}, {"point": [100.0, 400.0]}
            ]}))
            .unwrap(),
        );
        for (id, refdes, x) in [("p1", "H1", 150.0), ("p2", "J1", 300.0)] {
            p.board.parts.push(
                serde_json::from_value(json!({
                    "id": id, "component_id": id, "refdes": refdes, "footprint_ref": "T:MH",
                    "x": x, "y": 200.0, "rotation": 0.0, "layer": "front"
                }))
                .unwrap(),
            );
        }
        p.library.footprints.insert("T:MH".into(), footprint());
        let library = HashMap::from([(
            "T:MH".to_string(),
            ComponentFootprint::from_record("T:MH", &footprint()).unwrap(),
        )]);
        (p, library)
    }

    fn request(
        p: &Project,
        library: &HashMap<String, ComponentFootprint>,
        body: Value,
    ) -> PreviewRequest {
        let fingerprint = mechanical::export(p, library, None, Options::default())
            .unwrap()
            .json
            .mechanical_fingerprint;
        let mut c = json!({"schema": SCHEMA, "based_on": fingerprint});
        for (k, v) in body.as_object().unwrap() {
            c[k] = v.clone();
        }
        serde_json::from_value(json!({"constraints": c})).unwrap()
    }

    fn apply(p: &mut Project, ops: Vec<ChangeSetOperation>) {
        let changeset = ChangeSet {
            id: "t".into(),
            author: "t".into(),
            created_at: String::new(),
            rationale: None,
            operations: ops,
        };
        core_rs::apply_changeset(p, &changeset).unwrap();
    }

    #[test]
    fn the_export_quoted_back_changes_nothing() {
        let (p, library) = board();
        let mech = mechanical::export(&p, &library, None, Options::default())
            .unwrap()
            .json;
        // Every part at its exported origin and rotation, unlocked; the outline as authored.
        let parts: Vec<Value> = mech
            .parts
            .iter()
            .map(|q| json!({"part_id": q.part_id, "origin": q.origin, "rotation_deg": q.rotation_deg, "lock": false}))
            .collect();
        let outline = json!({"kind": "polygon", "vertices": [
            {"point": [0.0, 30.0]}, {"point": [40.0, 30.0], "corner": {"kind": "fillet", "radius_mm": 3.0}},
            {"point": [40.0, 0.0]}, {"point": [0.0, 0.0]}
        ]});
        let req = request(&p, &library, json!({"parts": parts, "outline": outline}));
        let (ops, _) = plan(&p, &library, None, &req).unwrap();
        assert!(ops.is_empty(), "{ops:?}");
    }

    #[test]
    fn parts_land_where_the_enclosure_puts_them_and_stay_locked() {
        let (mut p, library) = board();
        // J1's origin to (25, 15) mm, turned 90°; H1's hole centre to (5, 25) mm.
        let req = request(
            &p,
            &library,
            json!({"parts": [
                {"refdes": "J1", "origin": [25.0, 15.0], "rotation_deg": 90.0, "reason": "USB opening", "tolerance_mm": 0.2},
                {"refdes": "H1", "hole_center": [5.0, 25.0]}
            ]}),
        );
        let (ops, _) = plan(&p, &library, None, &req).unwrap();
        apply(&mut p, ops);
        let mech = mechanical::export(&p, &library, None, Options::default())
            .unwrap()
            .json;
        let j1 = mech.parts.iter().find(|q| q.refdes == "J1").unwrap();
        assert_eq!((j1.origin, j1.rotation_deg), ([25.0, 15.0], 90.0));
        let hole = mech
            .holes
            .iter()
            .find(|h| h.refdes.as_deref() == Some("H1"))
            .unwrap();
        assert_eq!(hole.center, [5.0, 25.0]);
        let lock = p
            .board
            .parts
            .iter()
            .find(|q| q.refdes == "J1")
            .unwrap()
            .lock
            .clone()
            .unwrap();
        assert_eq!(
            (lock.reason.as_deref(), lock.tolerance_mm),
            (Some("enclosure: USB opening"), Some(0.2))
        );
        // Planning the same constraints again (against the new export) changes nothing.
        let again = request(
            &p,
            &library,
            json!({"parts": [
                {"refdes": "J1", "origin": [25.0, 15.0], "rotation_deg": 90.0, "reason": "USB opening", "tolerance_mm": 0.2},
                {"refdes": "H1", "hole_center": [5.0, 25.0]}
            ]}),
        );
        assert!(plan(&p, &library, None, &again).unwrap().0.is_empty());
    }

    #[test]
    fn locked_parts_and_stale_exports_are_refused_unless_asked() {
        let (mut p, library) = board();
        p.board.parts[1].lock = Some(BoardPartLock {
            reason: Some("user".into()),
            tolerance_mm: None,
            anchor: None,
        });
        let body = json!({"parts": [{"refdes": "J1", "origin": [30.0, 15.0]}]});
        let mut req = request(&p, &library, body.clone());
        assert_eq!(
            plan(&p, &library, None, &req).unwrap_err().0,
            StatusCode::CONFLICT
        );
        req.unlock_locked = true;
        let (ops, _) = plan(&p, &library, None, &req).unwrap();
        assert!(matches!(
            ops[0],
            ChangeSetOperation::SetPartLock { lock: None, .. }
        ));
        assert!(matches!(ops[1], ChangeSetOperation::MovePart { .. }));
        assert!(matches!(
            ops[2],
            ChangeSetOperation::SetPartLock { lock: Some(_), .. }
        ));
        apply(&mut p, ops);
        // The old export no longer describes the board.
        let mut stale = req;
        stale.unlock_locked = false;
        stale.constraints.parts.clear();
        let (status, error) = plan(&p, &library, None, &stale).unwrap_err();
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(error["current_fingerprint"].is_string());
        stale.allow_drift = true;
        assert!(plan(&p, &library, None, &stale).is_ok());
    }

    #[test]
    fn owned_zones_are_added_kept_and_removed() {
        let (mut p, library) = board();
        let zones = json!({
            "height_limits": [{"polygon": [[0, 0], [10, 0], [10, 10], [0, 10]], "side": "top", "max_height_mm": 3.5, "reason": "lid"}],
            "keepouts": [{"polygon": [[20, 20], [30, 20], [30, 30]], "side": "both"}]
        });
        let (ops, _) = plan(&p, &library, None, &request(&p, &library, zones.clone())).unwrap();
        assert_eq!(ops.len(), 2);
        apply(&mut p, ops);
        let height = p
            .board
            .keepouts
            .iter()
            .find(|k| k.max_component_height_mm.is_some())
            .unwrap();
        assert!(
            height.id.starts_with(OWNED)
                && height.layers == ["front_copper"]
                && !height.forbid_parts
        );
        assert_eq!(height.outline[2], [200.0, 300.0]);
        // A user keep-out is never touched; the same zones plan nothing.
        p.board.keepouts.push(BoardKeepout {
            id: "user".into(),
            ..height.clone()
        });
        assert!(plan(&p, &library, None, &request(&p, &library, zones))
            .unwrap()
            .0
            .is_empty());
        let (ops, _) = plan(&p, &library, None, &request(&p, &library, json!({}))).unwrap();
        assert_eq!(ops.len(), 2);
        assert!(ops.iter().all(|op| matches!(op, ChangeSetOperation::RemoveBoardKeepout { keepout_id } if keepout_id.starts_with(OWNED))));
    }

    #[test]
    fn a_new_outline_replaces_a_drawn_one() {
        let (mut p, library) = board();
        p.board.outline = None;
        for (i, (a, b)) in [
            ([100.0, 100.0], [500.0, 100.0]),
            ([500.0, 100.0], [500.0, 400.0]),
            ([500.0, 400.0], [100.0, 400.0]),
            ([100.0, 400.0], [100.0, 100.0]),
        ]
        .into_iter()
        .enumerate()
        {
            p.board.traces.push(serde_json::from_value(json!({
                "id": format!("e{i}"), "layer": "board_outline", "x1": a[0], "y1": a[1], "x2": b[0], "y2": b[1], "width": 1.0
            })).unwrap());
        }
        let req = request(
            &p,
            &library,
            json!({"outline": {"kind": "circle", "center": [20.0, 15.0], "radius_mm": 15.0}}),
        );
        let (ops, _) = plan(&p, &library, None, &req).unwrap();
        assert_eq!(
            ops.iter()
                .filter(|op| matches!(op, ChangeSetOperation::RemoveTrace { .. }))
                .count(),
            4
        );
        apply(&mut p, ops);
        assert!(p.board.traces.iter().all(|t| t.layer != "board_outline"));
        assert_eq!(
            p.board.outline,
            Some(BoardOutline::Circle {
                center: [300.0, 250.0],
                radius: 150.0
            })
        );
    }
}
