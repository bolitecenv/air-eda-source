//! Read-only routing arithmetic. This is deliberately not a DRC/acceptance gate.
use crate::auth::State;
use crate::common::footprint::{resolve_board_pads, resolve_part_geometry, BoardPad};
use crate::common::geometry::{closest_point_on_segment, closest_points_segment_segment};
use crate::common::pad_geometry::Land;
use crate::{AppState, ComponentFootprint};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::{same_net, BoardTrace, BoardVia, ClearancePolicy, DesignRulesConfig, Project};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

pub(crate) mod silk;

pub(crate) type Point = [f64; 2];

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Query {
    Via { point: Point },
    Segment { points: [Point; 2], layer: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Route {
    pub(crate) points: Vec<Point>,
    pub(crate) layers: Vec<String>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum Input {
    Queries { queries: Vec<Query> },
    Route { route: Route },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ViaSpec {
    pub(crate) diameter: f64,
    pub(crate) drill: f64,
    pub(crate) count: Option<usize>,
}

fn one() -> usize {
    1
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub(crate) revision: String,
    pub(crate) geometry_revision: Option<String>,
    pub(crate) net_name: String,
    pub(crate) width: f64,
    pub(crate) via_spec: ViaSpec,
    pub(crate) allowed_bbox: Option<[f64; 4]>,
    #[serde(default = "one")]
    pub(crate) witness_limit: usize,
    pub(crate) request: Input,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Pad {
    pub(crate) component_path: String,
    pub(crate) pin: String,
    pub(crate) net: Option<String>,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) w: f64,
    pub(crate) h: f64,
    pub(crate) angle: f64,
    pub(crate) side: String,
    pub(crate) plated: bool,
    pub(crate) shape: String,
    pub(crate) roundrect_rratio: f64,
}

impl From<BoardPad> for Pad {
    fn from(p: BoardPad) -> Self {
        Self {
            component_path: p.component_path.unwrap_or(p.component_id),
            pin: p.pin,
            net: p.net,
            x: p.cx,
            y: p.cy,
            w: p.w,
            h: p.h,
            angle: p.angle,
            side: p.side,
            plated: p.plated,
            shape: p.shape,
            roundrect_rratio: p.roundrect_rratio,
        }
    }
}

impl Pad {
    fn id(&self) -> String {
        format!("{}.{}", self.component_path, self.pin)
    }
    fn clearance_land(&self) -> Land {
        if self.shape == "right_triangle" {
            return Land::new(self.x, self.y, self.w, self.h, &self.shape, 0., self.angle);
        }
        // Keep the evaluated v39 conservative diagnostic, not the rejected v40 bundle.
        Land::new(self.x, self.y, self.w, self.h, "rect", 0., self.angle)
    }
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Snapshot {
    pub(crate) pads: Vec<Pad>,
    pub(crate) traces: Vec<BoardTrace>,
    pub(crate) vias: Vec<BoardVia>,
    pub(crate) design_rules: DesignRulesConfig,
    // Required in offline snapshots: an omitted field must not mean no obstacles.
    pub(crate) authored_silkscreen: Vec<BoardTrace>,
}

impl Snapshot {
    pub(crate) fn resolve(
        project: &Project,
        library: &HashMap<String, ComponentFootprint>,
    ) -> Result<Self, String> {
        let missing: Vec<_> = project
            .board
            .parts
            .iter()
            .filter(|p| resolve_part_geometry(&p.footprint_ref, library).is_none())
            .map(|p| p.id.as_str())
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "unresolved footprint geometry: {}",
                missing.join(", ")
            ));
        }
        if crate::common::copper_graphics::validation_issues(project)
            .iter()
            .any(|issue| issue.code == "MFG_COPPER_GRAPHIC_INVALID")
        {
            return Err("invalid physical copper graphics; inspect board validation".into());
        }
        let graphics = crate::common::copper_graphics::resolved(project, library);
        if graphics.len() != project.board.copper_graphics.len() {
            return Err("unresolved physical copper graphics".into());
        }
        let snapshot = Self {
            pads: resolve_board_pads(project, library)
                .into_iter()
                .map(Pad::from)
                .collect(),
            traces: project
                .board
                .traces
                .iter()
                .chain(graphics.iter())
                .filter(|t| t.layer.ends_with("_copper"))
                .cloned()
                .collect(),
            vias: project.board.vias.clone(),
            design_rules: project.design_rules.clone(),
            authored_silkscreen: silk::resolve(project, library)?,
        };
        snapshot.validate()?;
        Ok(snapshot)
    }
    pub(crate) fn validate(&self) -> Result<(), String> {
        silk::validate(&self.authored_silkscreen)?;
        let rules = &self.design_rules;
        let clearances = [
            Some(rules.min_clearance),
            rules.min_pad_track_clearance,
            rules.min_pth_track_clearance,
            Some(rules.min_via_pad_clearance),
            Some(rules.min_via_track_clearance),
            Some(rules.min_via_clearance),
            Some(rules.min_via_hole_clearance),
        ];
        if !clearances
            .iter()
            .flatten()
            .all(|v| v.is_finite() && *v >= 0.)
            || !self.pads.iter().all(|p| {
                valid_point([p.x, p.y])
                    && [p.w, p.h]
                        .iter()
                        .all(|v| v.is_finite() && *v > 0. && *v <= 1e6)
                    && p.angle.is_finite()
            })
            || !self.traces.iter().all(|t| {
                valid_point([t.x1, t.y1])
                    && valid_point([t.x2, t.y2])
                    && t.width.is_finite()
                    && t.width >= 0.
                    && t.width <= 1e6
            })
            || !self.vias.iter().all(|v| {
                valid_point([v.x, v.y])
                    && [v.diameter, v.drill]
                        .iter()
                        .all(|v| v.is_finite() && *v > 0. && *v <= 1e6)
                    && v.drill <= v.diameter
            })
        {
            return Err("resolved geometry or clearances contain invalid dimensions".into());
        }
        Ok(())
    }
}

fn valid_point(p: Point) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() <= 1e9)
}
fn surface(layer: &str) -> bool {
    matches!(layer, "front_copper" | "back_copper")
}
pub(crate) fn distance(p: Point, a: Point, b: Point) -> f64 {
    let q = closest_point_on_segment((p[0], p[1]), (a[0], a[1]), (b[0], b[1]));
    (p[0] - q.0).hypot(p[1] - q.1)
}
pub(crate) fn segment_distance(a: Point, b: Point, c: Point, d: Point) -> f64 {
    let (p, q) =
        closest_points_segment_segment((a[0], a[1]), (b[0], b[1]), (c[0], c[1]), (d[0], d[1]));
    (p.0 - q.0).hypot(p.1 - q.1)
}

fn expand(
    input: &Input,
    pads: &[Pad],
    net: &str,
    count: Option<usize>,
) -> Result<(Vec<Query>, Value), String> {
    match input {
        Input::Queries { queries } => Ok((queries.clone(), Value::Null)),
        Input::Route { route: r } => {
            if !(2..=24).contains(&r.points.len())
                || r.points.len() != r.layers.len()
                || !r.points.iter().all(|p| valid_point(*p))
                || !r.layers.iter().all(|s| surface(s))
            {
                return Err(
                    "route needs 2..24 finite points and equally many front/back layers".into(),
                );
            }
            let mut queries = vec![];
            let mut issues = vec![];
            let mut vias = vec![];
            for i in 0..r.points.len() - 1 {
                let (a, b) = (r.points[i], r.points[i + 1]);
                if r.layers[i] != r.layers[i + 1] {
                    if a != b {
                        return Err("a layer transition requires the exact same coordinate".into());
                    }
                    queries.push(Query::Via { point: a });
                    vias.push(a);
                    if i == 0
                        || i + 2 == r.points.len()
                        || r.layers[i - 1] != r.layers[i]
                        || r.layers[i + 2] != r.layers[i + 1]
                    {
                        issues.push(
                            json!({"step":i,"issue":"via_missing_incoming_or_outgoing_segment"}),
                        );
                    }
                } else {
                    let (dx, dy) = ((b[0] - a[0]).abs(), (b[1] - a[1]).abs());
                    if dx.hypot(dy) < 3. - 1e-7 {
                        issues.push(json!({"step":i,"issue":"segment_shorter_than_3_canvas"}));
                    }
                    if !(dx < 1e-7 || dy < 1e-7 || (dx - dy).abs() < 1e-7) {
                        issues.push(json!({"step":i,"issue":"segment_not_horizontal_vertical_or_45_degrees"}));
                    }
                    if a != b {
                        queries.push(Query::Segment {
                            points: [a, b],
                            layer: r.layers[i].clone(),
                        });
                    }
                }
            }
            let visits:Vec<_>=pads.iter().filter(|p|p.net.as_deref()==Some(net)).map(|p| {
                let indices:Vec<_>=r.points.iter().enumerate().filter(|(i,q)|
                    (q[0]-p.x).hypot(q[1]-p.y)<1e-7 && (p.plated || r.layers[*i]==format!("{}_copper",p.side)))
                    .map(|(i,_)|i).collect();
                json!({"component_path":p.component_path,"pin":p.pin,"valid_side_vertex_indices":indices})
            }).collect();
            let mut unique = vec![];
            for p in &vias {
                if !unique.contains(p) {
                    unique.push(*p);
                }
            }
            Ok((
                queries,
                json!({"via_count":vias.len(),"required_via_count":count,"distinct_via_count":unique.len(),
                "shape_issues":issues,"required_pad_visits":visits,"not_a_full_route_contract_check":true}),
            ))
        }
    }
}

// Full counts come from every obstacle; only witness presentation is bounded.
fn group(
    mut rows: Vec<(f64, String, usize, f64)>,
    limit: usize,
    make: impl Fn(&(f64, String, usize, f64)) -> Value,
) -> Value {
    rows.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    json!({"total":rows.len(),"negative_count":rows.iter().filter(|r|r.0<0.).count(),
        "truncated":rows.len()>limit,"witnesses":rows.iter().take(limit).map(make).collect::<Vec<_>>()})
}

pub(crate) fn probe(snapshot: &Snapshot, request: &Request) -> Result<Value, String> {
    snapshot.validate()?;
    let r = request;
    let rules = &snapshot.design_rules;
    let net = r.net_name.as_str();
    if net.trim().is_empty()
        || !(1..=8).contains(&r.witness_limit)
        || ![r.width, r.via_spec.diameter, r.via_spec.drill]
            .iter()
            .all(|n| n.is_finite() && *n > 0. && *n <= 1e6)
        || r.via_spec.drill > r.via_spec.diameter
    {
        return Err(
            "require a net, positive finite dimensions (drill <= diameter), and witness_limit 1..8"
                .into(),
        );
    }
    if let Some(b) = r.allowed_bbox {
        if !valid_point([b[0], b[1]]) || !valid_point([b[2], b[3]]) || b[0] > b[2] || b[1] > b[3] {
            return Err("allowed_bbox must be finite and ordered".into());
        }
    }
    if !snapshot.pads.iter().any(|p| p.net.as_deref() == Some(net))
        && !snapshot
            .traces
            .iter()
            .any(|t| t.net_name.as_deref() == Some(net))
        && !snapshot
            .vias
            .iter()
            .any(|v| v.net_name.as_deref() == Some(net))
    {
        return Err("target net has no resolved board pads or copper".into());
    }
    let (queries, facts) = expand(&r.request, &snapshot.pads, net, r.via_spec.count)?;
    if !(1..=32).contains(&queries.len()) {
        return Err("provide 1..32 primitive queries".into());
    }
    let policy = if rules.net_classes.is_empty() {
        ClearancePolicy::new(rules, rules.net_class_clearances([]))
    } else {
        let nets = snapshot
            .pads
            .iter()
            .filter_map(|p| p.net.as_deref())
            .chain(snapshot.traces.iter().filter_map(|t| t.net_name.as_deref()))
            .chain(snapshot.vias.iter().filter_map(|v| v.net_name.as_deref()))
            .chain(std::iter::once(net));
        ClearancePolicy::for_nets(rules, nets)
    };
    let mut answers = vec![];
    for query in queries {
        let (a, b, layer, via) = match &query {
            Query::Via { point } => (*point, *point, None, true),
            Query::Segment { points, layer } => {
                if !surface(layer) || points[0] == points[1] {
                    return Err("a positive-length segment needs a front/back copper layer".into());
                }
                (points[0], points[1], Some(layer.as_str()), false)
            }
        };
        if !valid_point(a) || !valid_point(b) {
            return Err("coordinates must be finite and within +/-1e9 canvas".into());
        }
        let radius = if via {
            r.via_spec.diameter / 2.
        } else {
            r.width / 2.
        };
        let mut pads = vec![];
        let mut traces = vec![];
        let mut vias = vec![];
        for (index, p) in snapshot.pads.iter().enumerate() {
            if same_net(p.net.as_deref(), Some(net))
                || (!via && !p.plated && layer != Some(format!("{}_copper", p.side).as_str()))
            {
                continue;
            }
            let minimum = if via {
                policy.via_pad(Some(net), p.net.as_deref())
            } else {
                policy.track_pad(Some(net), p.net.as_deref(), p.plated)
            };
            let gap = if via {
                p.clearance_land().point_sdf(a[0], a[1]) - radius
            } else {
                p.clearance_land().line_gap(a, b, r.width)
            };
            pads.push((
                gap - minimum,
                p.id(),
                index,
                if via { radius + minimum } else { minimum },
            ));
        }
        for (index, t) in snapshot.traces.iter().enumerate() {
            if same_net(t.net_name.as_deref(), Some(net))
                || !t.layer.ends_with("_copper")
                || (!via && layer != Some(t.layer.as_str()))
            {
                continue;
            }
            let c = [t.x1, t.y1];
            let d = [t.x2, t.y2];
            let minimum = if via {
                policy.via_track(Some(net), t.net_name.as_deref())
            } else {
                policy
                    .track_track(Some(net), t.net_name.as_deref(), &[])
                    .0
            };
            let exclusion = radius + t.width / 2. + minimum;
            traces.push((
                (if via {
                    distance(a, c, d)
                } else {
                    segment_distance(a, b, c, d)
                }) - exclusion,
                t.id.clone(),
                index,
                if via { exclusion } else { minimum },
            ));
        }
        for (index, v) in snapshot.vias.iter().enumerate() {
            let same = same_net(v.net_name.as_deref(), Some(net));
            if !via {
                if same || !layer.is_some_and(|l| v.connects_layer(l)) {
                    continue;
                }
            }
            let via_diam = layer.map_or_else(|| v.max_diameter(), |l| v.diameter_on(l));
            if via_diam <= 0.0 {
                continue;
            }
            let (exclusion, rule_margin) = if via {
                let center_spacing = policy.via_via_center_spacing(
                    r.via_spec.diameter,
                    r.via_spec.drill,
                    Some(net),
                    v.max_diameter(),
                    v.drill,
                    v.net_name.as_deref(),
                    true,
                );
                (center_spacing, center_spacing)
            } else {
                let mut clr = policy.via_track(v.net_name.as_deref(), Some(net));
                if let Some(hole_clr) = policy.hole_to_copper() {
                    if v.drill > 0.0 {
                        clr = clr.max(hole_clr - (via_diam - v.drill) / 2.0);
                    }
                }
                (radius + via_diam / 2. + clr, clr)
            };
            let gap = if via {
                (a[0] - v.x).hypot(a[1] - v.y)
            } else {
                distance([v.x, v.y], a, b)
            };
            vias.push((gap - exclusion, v.id.clone(), index, rule_margin));
        }
        let silk_rows = if via {
            silk::rows(&snapshot.authored_silkscreen, a, r.via_spec.drill)
        } else {
            vec![]
        };
        let total = pads.len() + traces.len() + vias.len() + silk_rows.len();
        let negative = pads
            .iter()
            .chain(traces.iter())
            .chain(vias.iter())
            .chain(silk_rows.iter())
            .filter(|r| r.0 < 0.)
            .count();
        let witness = |kind: &str,
                       row: &(f64, String, usize, f64),
                       net: &Option<String>,
                       obstacle: Value,
                       layer: Option<&str>| {
            let mut value =
                json!({"kind":kind,"id":row.1,"net":net,"margin":row.0,"obstacle":obstacle});
            if via {
                value["layer"] = json!(layer);
                value["centerline_exclusion"] = json!(row.3);
            } else {
                value["minimum_clearance"] = json!(row.3);
            }
            value
        };
        let pad_group = group(pads, r.witness_limit, |row| {
            let p = &snapshot.pads[row.2];
            witness("pad", row, &p.net, json!(p), None)
        });
        let trace_group = group(traces, r.witness_limit, |row| {
            let t = &snapshot.traces[row.2];
            witness("trace", row, &t.net_name, json!(t), Some(&t.layer))
        });
        let via_group = group(vias, r.witness_limit, |row| {
            let v = &snapshot.vias[row.2];
            witness("via", row, &v.net_name, json!(v), None)
        });
        let silk_group = group(silk_rows, r.witness_limit, |row| {
            let t = &snapshot.authored_silkscreen[row.2];
            json!({"kind":"silk","id":t.id,"net":null,"layer":t.layer,
                "margin":row.0,"edge_gap":row.0 + silk::MIN_HOLE_CLEARANCE,
                "minimum_clearance":silk::MIN_HOLE_CLEARANCE,
                "centerline_exclusion":row.3,"obstacle":t})
        });
        let inside = r.allowed_bbox.map(|bbox| {
            [a, b]
                .iter()
                .all(|p| bbox[0] <= p[0] && p[0] <= bbox[2] && bbox[1] <= p[1] && p[1] <= bbox[3])
        });
        answers.push(json!({"units":"canvas; 10 units = 1 mm","query":query,"inside_allowed_bbox":inside,
            "explicit_obstacle_count":total,"negative_margin_count":negative,
            "nearest_by_kind":{"pad":pad_group,"trace":trace_group,"via":via_group,"silk":silk_group},
            "pad_rectangles_are_conservative":true,"native_preview_required":true,
            "not_checked":["new copper against itself","minimum dimensions and route topology","board-outline topology",
                "zones and keepouts","endpoint connectivity","whole-board nonregression","archive reload","proposed removals or moves",
                "silkscreen mask, width and board-edge rules; optional library legend","other manufacturing rules"],
            "authority":"Arithmetic diagnostic only; no route acceptance or completion decision."}));
    }
    Ok(
        json!({"queries":answers,"route_facts":facts,"native_preview_required":true,
        "authored_silk_hole_clearance_checked":true,"minimum_silk_hole_clearance_canvas":silk::MIN_HOLE_CLEARANCE,
        "warning":"Conservative arithmetic only. A zero negative-margin count does not prove a legal or complete route."}),
    )
}

pub(crate) async fn handle(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<Request>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error":"project not found"})),
        );
    };
    let revision = crate::project_revision(project).to_string();
    if request.revision != revision {
        return (
            StatusCode::CONFLICT,
            Json(
                json!({"error":"project changed; re-observe pads and copper","current_revision":revision}),
            ),
        );
    }
    let library = state.project_footprints(project).await;
    let snapshot = match Snapshot::resolve(project, &library) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"error":error})),
            )
        }
    };
    // Covers external footprint-library changes as well as project edits.
    let geometry_revision = crate::project_archive::hash(
        &serde_json::to_vec(&snapshot).expect("serializable geometry"),
    );
    if request
        .geometry_revision
        .as_ref()
        .is_some_and(|expected| expected != &geometry_revision)
    {
        return (
            StatusCode::CONFLICT,
            Json(
                json!({"error":"resolved geometry changed; re-observe pads and copper","current_geometry_revision":geometry_revision}),
            ),
        );
    }
    match probe(&snapshot, &request) {
        Ok(mut value) => {
            value["revision"] = json!(revision);
            value["geometry_revision"] = json!(geometry_revision);
            value["all_resolved_pad_trace_via_obstacles_checked"] = json!(true);
            value["target_pad_count"] = json!(snapshot
                .pads
                .iter()
                .filter(|p| p.net.as_deref() == Some(request.net_name.as_str()))
                .count());
            (StatusCode::OK, Json(value))
        }
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error":error})),
        ),
    }
}


