//! Board API facade and interactive routing. Other board features live in board/.
use crate::auth::State;
use crate::auto_router::{copper_layers, layer_index};
use crate::common::footprint::*;
use crate::common::geometry::*;
use crate::projects::guard_preview_board_ids;
use crate::{AppState, ComponentFootprint, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::*;
#[cfg(test)]
use route_preview_rs::bus::{bus_lane_candidates, BusRouteSource};
use route_preview_rs::CopperShape;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

#[path = "board/diff_pairs.rs"]
mod diff_pairs;
pub(crate) use diff_pairs::*;
#[path = "board/pours.rs"]
mod pours;
pub(crate) use pours::*;
#[path = "board/placement.rs"]
mod placement;
pub(crate) use placement::*;
#[path = "board/inspection.rs"]
mod inspection;
pub(crate) use inspection::*;
#[path = "board/parts.rs"]
mod parts;
pub(crate) use self::parts::*;
#[path = "board/render.rs"]
mod render;
pub(crate) use render::*;
#[path = "board/candidate_diff.rs"]
pub(crate) mod candidate_diff;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct InteractiveRouteRequest {
    pub(crate) x1: f64,
    pub(crate) y1: f64,
    pub(crate) x2: f64,
    pub(crate) y2: f64,
    /// The currently selected canvas layer is an operator preference only. The
    /// server validates it against the stored stackup and endpoint pad sides.
    #[serde(default)]
    pub(crate) requested_layer: Option<String>,
    /// An explicit operator override is optional. Normal routing resolves the
    /// net setting or project design-rule default on the server.
    #[serde(default)]
    pub(crate) width_override: Option<f64>,
    /// The pin that established a multi-click route. It is re-resolved against
    /// the stored board every time; it never supplies a client-owned net name.
    #[serde(default)]
    pub(crate) source_anchor: Option<InteractiveRouteAnchorIntent>,
    /// Only the first leg must begin at the stored source pad centre. Later
    /// legs may begin at an operator-selected point on the in-progress route.
    #[serde(default)]
    pub(crate) start_is_anchor: bool,
    /// Server-issued endpoint from the immediately preceding route command.
    /// It is checked against persisted copper before becoming the next start.
    #[serde(default)]
    pub(crate) continuation: Option<InteractiveRouteContinuation>,
    /// A saved via the operator clicked to begin a route. A through via has
    /// copper on every layer, so the leg may leave it on the requested layer.
    /// Ignored once a continuation exists: later legs start from new copper.
    #[serde(default)]
    pub(crate) start_via_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct InteractiveRouteContinuation {
    pub(crate) trace_id: String,
    pub(crate) endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) via_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct InteractiveRouteAnchorIntent {
    pub(crate) component_id: String,
    pub(crate) component_path: Option<String>,
    pub(crate) pin: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct InteractiveRouteResponse {
    /// Preview geometry only. These are not persisted traces, so exposing a
    /// `BoardTrace` here would leak synthetic `preview-*` IDs into a client;
    /// durable trace IDs are allocated only by the server commit command.
    pub(crate) segments: Vec<InteractiveRouteSegment>,
    /// Attributes resolved from the stored board. The browser uses these for
    /// preview rendering and persistence instead of calculating them itself.
    pub(crate) net_name: String,
    pub(crate) layer: String,
    pub(crate) width: f64,
    pub(crate) start: InteractiveRoutePoint,
    pub(crate) end: InteractiveRoutePoint,
    pub(crate) end_anchor: Option<InteractiveRouteAnchor>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct InteractiveRouteSegment {
    pub(crate) x1: f64,
    pub(crate) y1: f64,
    pub(crate) x2: f64,
    pub(crate) y2: f64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct InteractiveRoutePoint {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct InteractiveRouteAnchor {
    pub(crate) component_id: String,
    pub(crate) component_path: Option<String>,
    pub(crate) pin: String,
    pub(crate) net_name: String,
    pub(crate) x: f64,
    pub(crate) y: f64,
}

#[derive(Debug, Serialize)]
pub(crate) struct InteractiveRouteCommitResponse {
    pub(crate) board: Board,
    pub(crate) trace_ids: Vec<String>,
    pub(crate) net_name: String,
    pub(crate) layer: String,
    pub(crate) width: f64,
    pub(crate) start: InteractiveRoutePoint,
    pub(crate) end: InteractiveRoutePoint,
    pub(crate) end_anchor: Option<InteractiveRouteAnchor>,
    pub(crate) continuation: Option<InteractiveRouteContinuation>,
    pub(crate) completed: bool,
    /// The leg ended on this net's existing copper (a via or track): the
    /// route is joined there and the editor finishes it, as KiCad does.
    pub(crate) end_connected: bool,
    pub(crate) preview_reused: bool,
}

/// Server-owned derived data for PCB panels. The browser renders this; it does
/// not decide which nets form a pair or independently sum copper geometry.
#[derive(Debug, Serialize)]
pub(crate) struct BoardRoutingSummary {
    pub(crate) nets: Vec<String>,
    pub(crate) lengths: HashMap<String, f64>,
    pub(crate) diff_pairs: Vec<BoardDiffPair>,
}

#[derive(Debug, Serialize)]
pub(crate) struct BoardDiffPair {
    pub(crate) base: String,
    pub(crate) plus: String,
    pub(crate) minus: String,
    pub(crate) len_plus: f64,
    pub(crate) len_minus: f64,
}

fn board_routing_summary(project: &Project) -> BoardRoutingSummary {
    let mut nets: BTreeSet<String> = project
        .schematic
        .nets
        .iter()
        .map(|net| net.name.clone())
        .collect();
    for constraint in &project.board.diff_pair_constraints {
        nets.insert(constraint.plus_net.clone());
        nets.insert(constraint.minus_net.clone());
    }
    let mut lengths = HashMap::<String, f64>::new();
    for trace in &project.board.traces {
        let Some(net) = &trace.net_name else { continue };
        if !trace.layer.ends_with("_copper") {
            continue;
        }
        nets.insert(net.clone());
        *lengths.entry(net.clone()).or_default() +=
            (trace.x2 - trace.x1).hypot(trace.y2 - trace.y1);
    }
    let nets = nets.into_iter().collect::<Vec<_>>();
    let suffixes = [
        ("_P", "_N"),
        ("_p", "_n"),
        ("_+", "_-"),
        ("+", "-"),
        ("P", "N"),
        ("p", "n"),
    ];
    let mut used = BTreeSet::new();
    let mut diff_pairs = Vec::new();
    for constraint in &project.board.diff_pair_constraints {
        if used.insert((constraint.plus_net.clone(), constraint.minus_net.clone())) {
            diff_pairs.push(BoardDiffPair {
                base: constraint.id.clone(),
                plus: constraint.plus_net.clone(),
                minus: constraint.minus_net.clone(),
                len_plus: *lengths.get(&constraint.plus_net).unwrap_or(&0.0),
                len_minus: *lengths.get(&constraint.minus_net).unwrap_or(&0.0),
            });
        }
    }
    for plus in &nets {
        for (plus_suffix, minus_suffix) in suffixes {
            if plus_suffix.len() == 1 && plus.len() <= 3 {
                continue;
            }
            let Some(base) = plus.strip_suffix(plus_suffix) else {
                continue;
            };
            if base.is_empty() {
                continue;
            }
            let minus = format!("{}{}", base, minus_suffix);
            if minus != *plus
                && nets.binary_search(&minus).is_ok()
                && used.insert((plus.clone(), minus.clone()))
            {
                diff_pairs.push(BoardDiffPair {
                    base: base.to_string(),
                    plus: plus.clone(),
                    minus: minus.clone(),
                    len_plus: *lengths.get(plus).unwrap_or(&0.0),
                    len_minus: *lengths.get(&minus).unwrap_or(&0.0),
                });
                break;
            }
        }
    }
    BoardRoutingSummary {
        nets,
        lengths,
        diff_pairs,
    }
}

pub(crate) async fn get_board_routing_summary(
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
    (StatusCode::OK, Json(board_routing_summary(project))).into_response()
}

const INTERACTIVE_ROUTE_ANCHOR_RADIUS: f64 = route_preview_rs::endpoints::ANCHOR_RADIUS;

#[derive(Clone)]
struct ResolvedInteractiveRoute {
    net_name: String,
    layer: String,
    width: f64,
    start: InteractiveRoutePoint,
    end: InteractiveRoutePoint,
    end_anchor: Option<InteractiveRouteAnchor>,
    /// Only saved physical pads may be omitted from the router's obstacle
    /// grid. A free click and a continuation's virtual trace endpoint have no
    /// pad copper to exempt.
    endpoint_pad_centres: Vec<(f64, f64)>,
    /// The end landed on this net's existing copper (a via, a track end or a
    /// point along a track) rather than in free space: the leg connects there
    /// exactly, and the route is done.
    end_on_copper: bool,
    /// The end is part-way along this saved track, which is split there so the
    /// junction is a real vertex rather than a track lying across another.
    end_split_trace: Option<String>,
}

#[derive(Clone)]
pub(crate) struct InteractiveRouteCacheEntry {
    key: String,
    geometry: String,
    resolved: ResolvedInteractiveRoute,
    segments: Vec<InteractiveRouteSegment>,
}

fn interactive_cache_key(project: &Project, request: &InteractiveRouteRequest) -> Option<String> {
    serde_json::to_string(&(crate::project_revision(project), request)).ok()
}

fn interactive_geometry_fingerprint(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Option<String> {
    let empty = ChangeSet {
        id: String::new(),
        author: String::new(),
        operations: vec![],
        rationale: None,
        created_at: String::new(),
    };
    crate::preview_candidates::geometry_fingerprint(project, &empty, library).ok()
}

/// Adapt stored copper to the shared endpoint resolver. Preserve stored order
/// for equal-distance ties, and include through vias on every copper layer.
fn route_endpoint_copper(
    project: &Project,
    net: &str,
    layer: &str,
) -> route_preview_rs::endpoints::Copper {
    use route_preview_rs::endpoints::{Copper, Trace, Via};
    Copper {
        traces: project
            .board
            .traces
            .iter()
            .filter(|t| t.layer == layer && t.net_name.as_deref() == Some(net))
            .map(|t| Trace {
                id: t.id.clone(),
                x1: t.x1,
                y1: t.y1,
                x2: t.x2,
                y2: t.y2,
                width: t.width,
            })
            .collect(),
        vias: project
            .board
            .vias
            .iter()
            .filter(|v| v.net_name.as_deref() == Some(net))
            .map(|v| Via {
                x: v.x,
                y: v.y,
                diameter: v.diameter,
            })
            .collect(),
    }
}

fn snap_end_to_own_copper(
    project: &Project,
    net: &str,
    layer: &str,
    start: (f64, f64),
    cursor: (f64, f64),
) -> Option<((f64, f64), Option<String>)> {
    route_endpoint_copper(project, net, layer).snap(start, cursor)
}

fn nearest_board_pad(pads: &[BoardPad], x: f64, y: f64) -> Option<&BoardPad> {
    route_preview_rs::endpoints::nearest_pad(pads.iter().filter(|p| p.net.is_some()), x, y, |p| {
        (p.cx, p.cy)
    })
}

fn physical_pad_land(pad: &BoardPad) -> Option<route_preview_rs::land::Land> {
    (pad.w.is_finite() && pad.h.is_finite() && pad.w > 0.0 && pad.h > 0.0)
        .then(|| pad.land().routing_land())
}

/// The nearest destination pad of `net` within `PAD_TARGET_SNAP` of its copper
/// boundary, excluding any pad located at `start` itself on `layer`.
fn nearest_net_pad<'a>(
    pads: &'a [BoardPad],
    net: &str,
    layer: &str,
    start: (f64, f64),
    x: f64,
    y: f64,
) -> Option<&'a BoardPad> {
    route_preview_rs::endpoints::nearest_target_pad(
        pads.iter().filter(|p| p.net.as_deref() == Some(net)),
        start,
        x,
        y,
        |p| (p.cx, p.cy),
        physical_pad_land,
        |p| pad_supports_layer(p, layer),
    )
}

fn pad_matches_anchor_intent(pad: &BoardPad, intent: &InteractiveRouteAnchorIntent) -> bool {
    pad.component_id == intent.component_id
        && pad.pin.trim() == intent.pin.trim()
        && match intent.component_path.as_deref() {
            Some(path) => pad.component_path.as_deref() == Some(path),
            None => true,
        }
}

fn anchor_dto(pad: &BoardPad, net_name: &str) -> InteractiveRouteAnchor {
    InteractiveRouteAnchor {
        component_id: pad.component_id.clone(),
        component_path: pad.component_path.clone(),
        pin: pad.pin.trim().to_string(),
        net_name: net_name.to_string(),
        x: pad.cx,
        y: pad.cy,
    }
}

fn pad_supports_layer(pad: &BoardPad, layer: &str) -> bool {
    route_preview_rs::endpoints::supports_layer(&pad.side, pad.plated, layer)
}

/// A plated physical land already connects all copper layers. Virtual route
/// anchors have zero size and must never qualify as a through-hole pad.
fn plated_pad_at<'a>(pads: &'a [BoardPad], net: &str, x: f64, y: f64) -> Option<&'a BoardPad> {
    pads.iter().find(|p| {
        p.plated
            && p.w > 0.0
            && p.h > 0.0
            && p.net.as_deref() == Some(net)
            && p.land().point_sdf(x, y) <= 1e-6
    })
}

fn resolve_interactive_route(
    project: &Project,
    pads: &[BoardPad],
    request: &InteractiveRouteRequest,
) -> Result<ResolvedInteractiveRoute, String> {
    resolve_interactive_route_with_target(project, pads, request, true)
}

fn resolve_interactive_route_with_target(
    project: &Project,
    pads: &[BoardPad],
    request: &InteractiveRouteRequest,
    resolve_target: bool,
) -> Result<ResolvedInteractiveRoute, String> {
    if ![request.x1, request.y1, request.x2, request.y2]
        .iter()
        .all(|value| value.is_finite())
    {
        return Err("route coordinates must be finite".to_string());
    }
    let start_pad = match &request.source_anchor {
        Some(intent) => pads
            .iter()
            .filter(|pad| pad_matches_anchor_intent(pad, intent) && pad.net.is_some())
            .min_by(|a, b| {
                let da = (a.cx - request.x1).hypot(a.cy - request.y1);
                let db = (b.cx - request.x1).hypot(b.cy - request.y1);
                da.total_cmp(&db)
            })
            .ok_or_else(|| "route source anchor is not on the stored board".to_string())?,
        None => nearest_board_pad(pads, request.x1, request.y1)
            .ok_or_else(|| "start routing from a stored net pad".to_string())?,
    };
    let net_name = start_pad
        .net
        .as_ref()
        .ok_or_else(|| "route source has no net".to_string())?
        .clone();

    let start_uses_pad = request.source_anchor.is_none() || request.start_is_anchor;
    if request.start_is_anchor
        && (start_pad.cx - request.x1).hypot(start_pad.cy - request.y1)
            > INTERACTIVE_ROUTE_ANCHOR_RADIUS
    {
        return Err("route start no longer matches the stored source pad".to_string());
    }
    let start = if start_uses_pad {
        InteractiveRoutePoint {
            x: start_pad.cx,
            y: start_pad.cy,
        }
    } else {
        InteractiveRoutePoint {
            x: request.x1,
            y: request.y1,
        }
    };

    // A continuation without a via may stay on its persisted copper layer,
    // including an inner layer. It may not change layers until the server has
    // persisted and verified a matching via token.
    let continuation_layer = request
        .continuation
        .as_ref()
        .filter(|continuation| continuation.via_id.is_none())
        .and_then(|continuation| {
            project
                .board
                .traces
                .iter()
                .find(|trace| trace.id == continuation.trace_id)
                .map(|trace| trace.layer.as_str())
        });
    let layers = project.board.layer_count.clamp(2, 20);
    let layer = request
        .requested_layer
        .as_deref()
        .or(continuation_layer)
        .unwrap_or(match start_pad.side.as_str() {
            "back" => "back_copper",
            _ => "front_copper",
        });
    if !copper_layers(layers)
        .iter()
        .any(|candidate| candidate == layer)
    {
        return Err(format!(
            "{} is not a copper layer in this board stackup",
            layer
        ));
    }

    // Only a pad of this net pulls the cursor onto it, KiCad-style. A foreign
    // pad near the cursor is an obstacle like any other: the leg runs up to it
    // and stops clear of it. Refusing the whole preview whenever any foreign
    // pad was within reach blanked the candidate over most of a dense board.
    let end_pad = resolve_target
        .then(|| nearest_net_pad(pads, &net_name, layer, (start.x, start.y), request.x2, request.y2))
        .flatten();
    let end = end_pad.map_or(
        InteractiveRoutePoint {
            x: request.x2,
            y: request.y2,
        },
        |pad| InteractiveRoutePoint {
            x: pad.cx,
            y: pad.cy,
        },
    );
    let is_physical_pad =
        |pad: &BoardPad| pad.w.is_finite() && pad.h.is_finite() && pad.w > 0.0 && pad.h > 0.0;
    let mut endpoint_pad_centres = Vec::new();
    if start_uses_pad && is_physical_pad(start_pad) {
        endpoint_pad_centres.push((start_pad.cx, start_pad.cy));
    }
    if let Some(pad) = end_pad.filter(|pad| is_physical_pad(pad)) {
        if !endpoint_pad_centres
            .iter()
            .any(|&(x, y)| (x - pad.cx).hypot(y - pad.cy) < 1e-6)
        {
            endpoint_pad_centres.push((pad.cx, pad.cy));
        }
    }
    let through_hole = plated_pad_at(pads, &net_name, start.x, start.y).is_some();
    if let Some(persisted) =
        continuation_layer.filter(|persisted| *persisted != layer && !through_hole)
    {
        return Err(format!(
            "route continuation requires {} until a via is placed",
            persisted
        ));
    }
    if !pad_supports_layer(start_pad, layer)
        || end_pad.is_some_and(|pad| !pad_supports_layer(pad, layer))
    {
        return Err(format!("{} cannot be routed on {}", net_name, layer));
    }

    let min_width = project.design_rules.min_track_width;
    let width = match request.width_override {
        Some(width) if width.is_finite() && width >= min_width => width,
        Some(_) => return Err(format!("route width must be at least {}", min_width)),
        None => project
            .board
            .net_settings
            .iter()
            .find(|setting| setting.net_name == net_name)
            .and_then(|setting| setting.trace_width)
            .filter(|width| width.is_finite() && *width >= min_width)
            // With no per-net setting, carry on at the width this net is
            // already routed at. A differential pair member is laid at its
            // pair width; restarting it at the board default can leave no
            // room beside its partner.
            .or_else(|| existing_copper_width(project, &net_name, min_width))
            .unwrap_or(project.design_rules.default_track_width.max(min_width)),
    };

    // No pad of this net under the cursor: land on the net's own copper
    // there, if any, instead of stopping a hair short of it.
    let mut end = end;
    let mut end_on_copper = false;
    let mut end_split_trace = None;
    if resolve_target && end_pad.is_none() {
        if let Some((point, split)) = snap_end_to_own_copper(
            project,
            &net_name,
            layer,
            (start.x, start.y),
            (request.x2, request.y2),
        ) {
            end = InteractiveRoutePoint {
                x: point.0,
                y: point.1,
            };
            end_on_copper = true;
            end_split_trace = split;
        }
    }

    Ok(ResolvedInteractiveRoute {
        net_name,
        layer: layer.to_string(),
        width,
        start,
        end,
        end_anchor: end_pad
            .map(|pad| anchor_dto(pad, start_pad.net.as_deref().unwrap_or_default())),
        endpoint_pad_centres,
        end_on_copper,
        end_split_trace,
    })
}

/// The width most of this net's copper tracks already use, if it has any.
fn existing_copper_width(project: &Project, net_name: &str, min_width: f64) -> Option<f64> {
    let mut counts: Vec<(f64, usize)> = Vec::new();
    for trace in &project.board.traces {
        if trace.net_name.as_deref() != Some(net_name)
            || !trace.layer.ends_with("_copper")
            || !trace.width.is_finite()
            || trace.width < min_width
        {
            continue;
        }
        match counts
            .iter_mut()
            .find(|(width, _)| (*width - trace.width).abs() < 1e-6)
        {
            Some(entry) => entry.1 += 1,
            None => counts.push((trace.width, 1)),
        }
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.total_cmp(&a.0)))
        .map(|(width, _)| width)
}

fn resolve_route_continuation(
    project: &Project,
    request: &mut InteractiveRouteRequest,
    pads: &mut Vec<BoardPad>,
) -> Result<(), String> {
    let Some(continuation) = &request.continuation else {
        return resolve_route_via_start(project, request, pads);
    };
    let trace = project
        .board
        .traces
        .iter()
        .find(|trace| trace.id == continuation.trace_id)
        .ok_or_else(|| "route continuation trace is not persisted".to_string())?;
    if !trace.layer.ends_with("_copper") {
        return Err("route continuation is not copper".to_string());
    }
    let net = trace
        .net_name
        .as_ref()
        .ok_or_else(|| "route continuation has no net".to_string())?
        .clone();
    let (x, y) = match continuation.endpoint.as_str() {
        "start" => (trace.x1, trace.y1),
        "end" => (trace.x2, trace.y2),
        _ => return Err("route continuation endpoint is invalid".to_string()),
    };
    let component_id = format!("__route_{}", trace.id);
    let (plated, side) = match &continuation.via_id {
        Some(via_id) => {
            let via = project
                .board
                .vias
                .iter()
                .find(|via| {
                    via.id == *via_id
                        && via.net_name.as_deref() == Some(net.as_str())
                        && (via.x - x).abs() < 1e-6
                        && (via.y - y).abs() < 1e-6
                })
                .ok_or_else(|| {
                    "route continuation via is not persisted at the trace endpoint".to_string()
                })?;
            let _ = via;
            (true, "front")
        }
        // Layer selection is locked to `trace.layer` above. Marking the
        // virtual anchor plated admits that same inner layer through the pad
        // gate without turning it into a layer-change bypass.
        None => (true, "front"),
    };
    pads.push(BoardPad {
        angle: 0.0,
        shape: String::new(),
        roundrect_rratio: 0.25,
        refdes: "route continuation".to_string(),
        component_id: component_id.clone(),
        component_path: None,
        pin: continuation.endpoint.clone(),
        net: Some(net),
        cx: x,
        cy: y,
        w: 0.0,
        h: 0.0,
        part_cx: x,
        part_cy: y,
        side: side.to_string(),
        plated,
        round: false,
    });
    request.source_anchor = Some(InteractiveRouteAnchorIntent {
        component_id,
        component_path: None,
        pin: continuation.endpoint.clone(),
    });
    // The persisted endpoint, not the browser's x1/y1, defines this leg.
    request.x1 = x;
    request.y1 = y;
    request.start_is_anchor = true;
    Ok(())
}

/// Begin a route at a saved via. Like a continuation, the via becomes a
/// virtual plated anchor at its persisted centre, so the net and coordinates
/// come from the stored board and never from the browser.
fn resolve_route_via_start(
    project: &Project,
    request: &mut InteractiveRouteRequest,
    pads: &mut Vec<BoardPad>,
) -> Result<(), String> {
    let Some(via_id) = &request.start_via_id else {
        return Ok(());
    };
    let via = project
        .board
        .vias
        .iter()
        .find(|via| via.id == *via_id)
        .ok_or_else(|| "route start via is not persisted".to_string())?;
    let net = via
        .net_name
        .clone()
        .ok_or_else(|| "route start via has no net".to_string())?;
    let component_id = format!("__via_{}", via.id);
    pads.push(BoardPad {
        angle: 0.0,
        shape: String::new(),
        roundrect_rratio: 0.25,
        refdes: "route start via".to_string(),
        component_id: component_id.clone(),
        component_path: None,
        pin: via.id.clone(),
        net: Some(net),
        cx: via.x,
        cy: via.y,
        w: 0.0,
        h: 0.0,
        part_cx: via.x,
        part_cy: via.y,
        side: "front".to_string(),
        // Through via: every copper layer of the stackup may leave it.
        plated: true,
        round: true,
    });
    request.source_anchor = Some(InteractiveRouteAnchorIntent {
        component_id,
        component_path: None,
        pin: via.id.clone(),
    });
    request.x1 = via.x;
    request.y1 = via.y;
    request.start_is_anchor = true;
    Ok(())
}

fn engine_leg(
    pads: &[BoardPad],
    resolved: &ResolvedInteractiveRoute,
) -> route_preview_rs::interactive::Leg {
    let start = (resolved.start.x, resolved.start.y);
    let start_is_pad = resolved
        .endpoint_pad_centres
        .iter()
        .any(|&(x, y)| (x - start.0).hypot(y - start.1) < 1e-6);
    let start_pad_rect = start_is_pad
        .then(|| {
            pads.iter()
                .find(|p| (p.cx - start.0).hypot(p.cy - start.1) < 1e-6)
                .map(|p| (p.cx, p.cy, p.w / 2.0, p.h / 2.0))
        })
        .flatten();
    route_preview_rs::interactive::Leg {
        start: route_preview_rs::interactive::Point {
            x: start.0,
            y: start.1,
        },
        end: route_preview_rs::interactive::Point {
            x: resolved.end.x,
            y: resolved.end.y,
        },
        start_pad_rect,
        start_is_pad,
        end_is_pad: resolved.end_anchor.is_some(),
        end_on_copper: resolved.end_on_copper,
    }
}

fn adopt_engine_leg(
    resolved: &mut ResolvedInteractiveRoute,
    leg: route_preview_rs::interactive::Leg,
) {
    resolved.end = InteractiveRoutePoint {
        x: leg.end.x,
        y: leg.end.y,
    };
    if !leg.end_is_pad {
        resolved.end_anchor = None;
    }
    if !leg.end_on_copper {
        resolved.end_on_copper = false;
        resolved.end_split_trace = None;
    }
}

fn interactive_route_segments(
    project: &Project,
    pads: &[BoardPad],
    resolved: &mut ResolvedInteractiveRoute,
) -> Option<Vec<InteractiveRouteSegment>> {
    let scene = quick_route_scene(project, pads, resolved);
    let mut leg = engine_leg(pads, resolved);
    let result = route_preview_rs::interactive::route_leg(&scene, &mut leg);
    adopt_engine_leg(resolved, leg);
    result.map(route_segments_from_engine)
}

#[cfg(test)]
fn interactive_route_segments_on(
    project: &Project,
    pads: &[BoardPad],
    resolved: &mut ResolvedInteractiveRoute,
    avoid_own_copper: bool,
    require_complete: bool,
) -> Option<(Vec<InteractiveRouteSegment>, bool)> {
    let scene = quick_route_scene(project, pads, resolved);
    let mut leg = engine_leg(pads, resolved);
    let result = route_preview_rs::interactive::route_on(
        &scene,
        &mut leg,
        avoid_own_copper,
        require_complete,
    );
    adopt_engine_leg(resolved, leg);
    result.map(|(segments, complete)| (route_segments_from_engine(segments), complete))
}

/// Try short octilinear paths before allocating and searching the routing grid.
/// Every candidate is checked against the same real foreign copper and board
/// edge as the grid. Same-net copper is avoided outside the endpoint joins;
/// anything ambiguous falls back to the existing grid search.
#[cfg(test)]
fn quick_interactive_leg(
    project: &Project,
    pads: &[BoardPad],
    resolved: &ResolvedInteractiveRoute,
) -> Option<Vec<InteractiveRouteSegment>> {
    let scene = quick_route_scene(project, pads, resolved);
    route_preview_rs::quick_leg(
        &scene,
        (resolved.start.x, resolved.start.y),
        (resolved.end.x, resolved.end.y),
    )
    .map(route_segments_from_engine)
}

fn route_segments_from_engine(
    segments: Vec<route_preview_rs::Segment>,
) -> Vec<InteractiveRouteSegment> {
    segments
        .into_iter()
        .map(|s| InteractiveRouteSegment {
            x1: s.x1,
            y1: s.y1,
            x2: s.x2,
            y2: s.y2,
        })
        .collect()
}

fn quick_route_scene(
    project: &Project,
    pads: &[BoardPad],
    resolved: &ResolvedInteractiveRoute,
) -> route_preview_rs::Scene {
    let layers = project.board.layer_count.clamp(2, 20);
    route_preview_rs::Scene {
        keepouts: CopperKeepouts::collect(
            project,
            pads,
            resolved,
            layer_index(&resolved.layer, layers),
            layers,
        )
        .shapes,
        outline: board_outline_polygon(&project.board),
        edge: resolved.width / 2.0 + project.design_rules.min_edge_clearance,
        own_copper: project
            .board
            .traces
            .iter()
            .filter(|t| {
                t.layer == resolved.layer
                    && t.net_name.as_deref() == Some(resolved.net_name.as_str())
            })
            .map(|t| route_preview_rs::OwnCopper {
                a: (t.x1, t.y1),
                b: (t.x2, t.y2),
                radius: (t.width + resolved.width) / 2.0,
            })
            .collect(),
    }
}

/// The copper an interactive leg must keep clear of, from the stored pad
/// geometry and the board's design rules — the same shapes and clearances
/// board DRC applies: every foreign pad's rectangle, foreign track and foreign
/// via, each with the
/// centreline distance the new track needs from it — its half width plus the
/// rule's clearance. This net's own copper is not an obstacle.
struct CopperKeepouts {
    shapes: Vec<(CopperShape, f64)>,
}

impl CopperKeepouts {
    fn collect(
        project: &Project,
        pads: &[BoardPad],
        resolved: &ResolvedInteractiveRoute,
        layer_position: usize,
        layers: usize,
    ) -> Self {
        Self {
            shapes: route_preview_rs::copper::collect(
                pads.iter().map(|p| route_preview_rs::copper::PadCopper {
                    land: p.land().routing_land(),
                    cx: p.cx,
                    cy: p.cy,
                    w: p.w,
                    h: p.h,
                    side: &p.side,
                    plated: p.plated,
                    net: p.net.as_deref(),
                }),
                &project.board.traces,
                &project.board.vias,
                &project.board.diff_pair_constraints,
                &project.design_rules,
                &resolved.net_name,
                &resolved.layer,
                resolved.width,
                &resolved.endpoint_pad_centres,
                layer_position,
                layers,
            ),
        }
    }

    /// Whether a track along p–q keeps its clearance from all of it.
    #[cfg(test)]
    fn segment_is_clear(&self, p: (f64, f64), q: (f64, f64)) -> bool {
        self.shapes
            .iter()
            .all(|(shape, gap)| shape.distance_to_segment(p, q) >= gap - 1e-6)
    }
}

#[cfg(test)]
use route_preview_rs::interactive::nearest_free_cell;
#[cfg(test)]
fn build_interactive_grid(
    project: &Project,
    keepouts: &CopperKeepouts,
    resolved: &ResolvedInteractiveRoute,
) -> crate::auto_router::RouteGrid {
    let mut scene = quick_route_scene(project, &[], resolved);
    scene.keepouts = keepouts.shapes.clone();
    route_preview_rs::interactive::build_interactive_grid(&scene, &engine_leg(&[], resolved))
}
#[cfg(test)]
fn pad_escape(
    grid: &crate::auto_router::RouteGrid,
    obstacles: &CopperKeepouts,
    pad: (f64, f64),
    towards: (f64, f64),
) -> Option<Vec<(f64, f64)>> {
    let scene = route_preview_rs::Scene {
        keepouts: obstacles.shapes.clone(),
        outline: None,
        edge: 0.,
        own_copper: vec![],
    };
    route_preview_rs::interactive::pad_escapes(grid, &scene, pad, towards)
        .into_iter()
        .next()
}
#[cfg(test)]
fn nearest_reachable_cell(
    grid: &crate::auto_router::RouteGrid,
    start: (usize, usize),
    goal: (usize, usize),
) -> Option<(usize, usize)> {
    use route_preview_rs::interactive::{nearest_reached_cell, reachable_cells};
    if grid.is_blocked(start.0, start.1) {
        return None;
    }
    Some(nearest_reached_cell(
        grid,
        &reachable_cells(grid, start),
        goal,
    ))
}

fn next_board_id(board: &Board, prefix: &str) -> String {
    route_preview_rs::drag::next_copper_id(&board.traces, &board.vias, prefix)
}

use bus_via::resolve_via_dimensions;

fn point_segment_distance(x: f64, y: f64, trace: &BoardTrace) -> f64 {
    route_preview_rs::drag::point_segment_distance(x, y, trace)
}

/// How many of a leg's leading segments lie wholly on saved copper of its own
/// net and layer that is at least as wide. The last segment is never counted,
/// so a leg always lays some copper.
fn leading_segments_on_own_copper(
    board: &Board,
    segments: &[InteractiveRouteSegment],
    layer: &str,
    net_name: &str,
    width: f64,
) -> usize {
    let mut covered = 0;
    for segment in segments.iter().take(segments.len().saturating_sub(1)) {
        let hidden = board.traces.iter().any(|trace| {
            trace.layer == layer
                && trace.net_name.as_deref() == Some(net_name)
                && trace.width + 1e-6 >= width
                && point_segment_distance(segment.x1, segment.y1, trace) < 1e-3
                && point_segment_distance(segment.x2, segment.y2, trace) < 1e-3
        });
        if !hidden {
            break;
        }
        covered += 1;
    }
    covered
}

fn has_matching_via(board: &Board, net_name: &str, x: f64, y: f64) -> bool {
    board.vias.iter().any(|via| {
        via.net_name.as_deref() == Some(net_name)
            && (via.x - x).abs() < 1e-6
            && (via.y - y).abs() < 1e-6
    })
}

/// Prepare one leg once, using the authoritative footprint/rule resolver.
/// Browser previews are advisory; commit still recomputes and validates natively.
pub(crate) async fn interactive_route_context(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(mut request): Json<InteractiveRouteRequest>,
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
    let library = state.project_footprints(project).await;
    let mut pads = resolve_board_pads(project, &library);
    if let Err(error) = resolve_route_continuation(project, &mut request, &mut pads) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response();
    }
    // The snapshot must not depend on the first cursor's snapped destination.
    request.x2 = request.x1;
    request.y2 = request.y1;
    let mut resolved = match resolve_interactive_route_with_target(project, &pads, &request, false)
    {
        Ok(value) => value,
        Err(error) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response()
        }
    };
    if request.source_anchor.is_some() && !request.start_is_anchor {
        resolved.endpoint_pad_centres.clear();
    }
    let snapshot = interactive_route_snapshot(project, &pads, &resolved);
    (
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(snapshot),
    )
        .into_response()
}

fn build_via_clearance_scene(
    project: &Project,
    pads: &[BoardPad],
    net_name: &str,
    via_diameter: f64,
    span: (usize, usize),
) -> route_preview_rs::via_clearance::ViaClearanceScene {
    let dr = &project.design_rules;
    let layer_count = project.board.layer_count.clamp(2, 20);
    let max_layer_idx = layer_count.saturating_sub(1);
    let nets = pads
        .iter()
        .filter_map(|p| p.net.as_deref())
        .chain(
            project
                .board
                .traces
                .iter()
                .filter_map(|t| t.net_name.as_deref()),
        )
        .chain(
            project
                .board
                .vias
                .iter()
                .filter_map(|v| v.net_name.as_deref()),
        )
        .chain(std::iter::once(net_name));
    let classes = dr.net_class_clearances(nets);

    let via_pads = pads
        .iter()
        .filter_map(|p| {
            let land = physical_pad_land(p)?;
            let same_net = p.net.as_deref() == Some(net_name);
            let clearance = if same_net {
                dr.min_clearance
            } else {
                classes.between(dr.min_via_pad_clearance, Some(net_name), p.net.as_deref())
            };
            Some(route_preview_rs::via_clearance::ViaCheckPad {
                land,
                same_net,
                plated: p.plated,
                side: p.side.clone(),
                clearance,
                label: Some(format!("{}.{}", p.refdes, p.pin)),
            })
        })
        .collect();

    let via_traces = project
        .board
        .traces
        .iter()
        .filter(|t| t.layer.ends_with("_copper") && t.net_name.as_deref() != Some(net_name))
        .map(|t| {
            let clearance = classes.between(
                dr.min_via_track_clearance,
                Some(net_name),
                t.net_name.as_deref(),
            );
            route_preview_rs::via_clearance::ViaCheckTrace {
                x1: t.x1,
                y1: t.y1,
                x2: t.x2,
                y2: t.y2,
                width: t.width,
                layer_index: layer_index(&t.layer, layer_count),
                clearance,
                label: t.net_name.clone(),
            }
        })
        .collect();

    let via_vias = project
        .board
        .vias
        .iter()
        .map(|v| {
            let same_net = v.net_name.as_deref() == Some(net_name);
            let clearance = if same_net {
                dr.min_via_clearance
            } else {
                classes.between(dr.min_via_clearance, Some(net_name), v.net_name.as_deref())
            };
            let (lo, hi) = v.layer_span();
            route_preview_rs::via_clearance::ViaCheckVia {
                x: v.x,
                y: v.y,
                diameter: v.max_diameter(),
                same_net,
                min_layer: lo.min(max_layer_idx),
                max_layer: hi.min(max_layer_idx),
                clearance,
                label: v.net_name.clone(),
            }
        })
        .collect();

    route_preview_rs::via_clearance::ViaClearanceScene {
        via_diameter,
        layer_count,
        min_layer: span.0.min(max_layer_idx),
        max_layer: span.1.min(max_layer_idx),
        edge_clearance: dr.min_edge_clearance,
        pads: via_pads,
        traces: via_traces,
        vias: via_vias,
    }
}

fn check_via_placement(
    project: &Project,
    pads: &[BoardPad],
    net_name: &str,
    x: f64,
    y: f64,
    diameter: f64,
) -> Result<(), String> {
    let layer_count = project.board.layer_count.clamp(2, 20);
    let span = (0, layer_count.saturating_sub(1));
    let scene = build_via_clearance_scene(project, pads, net_name, diameter, span);
    let outline = board_outline_polygon(&project.board);
    if let Some(violation) = scene.check(x, y, outline.as_deref()) {
        return Err(violation.format_message());
    }
    Ok(())
}

fn interactive_route_snapshot(
    project: &Project,
    pads: &[BoardPad],
    resolved: &ResolvedInteractiveRoute,
) -> route_preview_rs::Snapshot {
    let target_pads = pads
        .iter()
        .filter(|p| p.net.as_deref() == Some(resolved.net_name.as_str()))
        .map(|p| route_preview_rs::endpoints::Pad {
            x: p.cx,
            y: p.cy,
            side: p.side.clone(),
            plated: p.plated,
            physical: p.w.is_finite() && p.h.is_finite() && p.w > 0.0 && p.h > 0.0,
            land: physical_pad_land(p),
        })
        .collect();
    let layer_count = project.board.layer_count.clamp(2, 20);
    let via_diameter = resolve_via_dimensions(project, &resolved.net_name)
        .map(|(d, _)| d)
        .unwrap_or(project.design_rules.min_via_diameter);
    let via_clearance = build_via_clearance_scene(
        project,
        pads,
        &resolved.net_name,
        via_diameter,
        (0, layer_count.saturating_sub(1)),
    );
    route_preview_rs::Snapshot {
        engine_build: route_preview_rs::ENGINE_BUILD.into(),
        start: (resolved.start.x, resolved.start.y),
        start_pad_rect: engine_leg(pads, resolved).start_pad_rect,
        scene: quick_route_scene(project, pads, resolved),
        copper: route_endpoint_copper(project, &resolved.net_name, &resolved.layer),
        pads: target_pads,
        layer: resolved.layer.clone(),
        via_clearance: Some(via_clearance),
    }
}

/// Find one obstacle-avoiding, single-layer route for the PCB editor. This is
/// the fallback server query: the same pads, existing copper, stack-up and
/// design-rule clearance used by autoroute decide whether a hand route fits.
pub(crate) async fn preview_interactive_route(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<InteractiveRouteRequest>,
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
    let cache_key = interactive_cache_key(project, &request);
    let library = state.project_footprints(project).await;
    let mut request = request;
    let mut pads = resolve_board_pads(project, &library);
    if let Err(error) = resolve_route_continuation(project, &mut request, &mut pads) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response();
    }
    let mut resolved = match resolve_interactive_route(project, &pads, &request) {
        Ok(resolved) => resolved,
        Err(error) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response()
        }
    };
    let Some(segments) = interactive_route_segments(project, &pads, &mut resolved) else {
        return (
            StatusCode::OK,
            Json(InteractiveRouteResponse {
                segments: Vec::new(),
                net_name: resolved.net_name,
                layer: resolved.layer,
                width: resolved.width,
                start: resolved.start,
                end: resolved.end,
                end_anchor: resolved.end_anchor,
            }),
        )
            .into_response();
    };
    if let (Some(key), Some(geometry)) = (
        cache_key,
        interactive_geometry_fingerprint(project, &library),
    ) {
        if let Ok(mut cache) = state.interactive_route_cache.lock() {
            if cache.len() >= 128 && !cache.contains_key(&id) {
                cache.clear();
            }
            cache.insert(
                id.clone(),
                InteractiveRouteCacheEntry {
                    key,
                    geometry,
                    resolved: resolved.clone(),
                    segments: segments.clone(),
                },
            );
        }
    }
    (
        StatusCode::OK,
        Json(InteractiveRouteResponse {
            segments,
            net_name: resolved.net_name,
            layer: resolved.layer,
            width: resolved.width,
            start: resolved.start,
            end: resolved.end,
            end_anchor: resolved.end_anchor,
        }),
    )
        .into_response()
}

pub(crate) use route_preview_rs::bus::BusRouteRequest;
fn bus_pads(pads: &[BoardPad]) -> Vec<route_preview_rs::bus::Pad> {
    drag_pads(pads)
        .into_iter()
        .zip(pads)
        .map(|(geometry, p)| route_preview_rs::bus::Pad {
            geometry,
            component_id: p.component_id.clone(),
            component_path: p.component_path.clone(),
            pin: p.pin.clone(),
        })
        .collect()
}
/// Read-only snapshot; no search, DRC or candidate registration on context acquisition.
pub(crate) async fn bus_route_context(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<BusRouteRequest>,
) -> impl IntoResponse {
    if request.sources.len() < 2 || request.sources.len() > 32 {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({"error":"invalid bus route request"})),
        )
            .into_response();
    }
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"project not found"})),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    let snapshot = route_preview_rs::bus::Snapshot {
        engine_build: route_preview_rs::ENGINE_BUILD.into(),
        project: drag_project(project),
        pads: bus_pads(&resolve_board_pads(project, &library)),
        bus_request: request,
    };
    (
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(snapshot),
    )
        .into_response()
}
fn register_lightweight_preview(
    state: &AppState,
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    changeset: &ChangeSet,
) -> Result<serde_json::Value, String> {
    guard_preview_board_ids(project, changeset)?;
    let mut clone = project.clone();
    apply_changeset(&mut clone, changeset).map_err(|error| error.to_string())?;
    let fingerprint =
        crate::preview_candidates::geometry_fingerprint(project, changeset, library)
            .map_err(|_| "cannot verify board footprint geometry".to_string())?;
    let (id, base) = crate::preview_candidates::register_with_geometry(
        state,
        project,
        changeset,
        true,
        Some(fingerprint),
    );
    Ok(serde_json::json!({
        "candidate_id": id,
        "base_revision": base.to_string(),
        "would_apply": true,
        "safe_to_apply": true,
        "regression_issue_count": 0,
        "new_issue_count": 0,
        "regression_issues": [],
        "new_issues": [],
        "diff_pair_metrics": [],
    }))
}

pub(crate) async fn preview_bus_route(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<BusRouteRequest>,
) -> impl IntoResponse {
    let reject = |error: String| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({"error":error})),
        )
            .into_response()
    };
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"project not found"})),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    let pads = bus_pads(&resolve_board_pads(project, &library));
    let mut accepted = None;
    let mut native = project.clone();
    let result = route_preview_rs::bus::compute(
        &drag_project(project),
        &pads,
        &request,
        None,
        |working, lane| {
            native.board.traces = working.board.traces.clone();
            let source = &request.sources[lane.source_index];
            crate::common::connectivity::copper_island(
                &native,
                &library,
                crate::common::connectivity::IslandSeed::Trace(&lane.ids[0]),
            )
            .is_some_and(|i| {
                lane.ids.iter().all(|id| i.trace_ids.contains(id))
                    && source
                        .tip_trace_id
                        .as_ref()
                        .is_none_or(|id| i.trace_ids.contains(id))
                    && lane
                        .start_pad_key
                        .as_ref()
                        .is_none_or(|key| i.pad_keys.contains(key))
                    && lane
                        .end_pad_key
                        .as_ref()
                        .is_none_or(|key| i.pad_keys.contains(key))
            })
        },
        |candidate| {
            let changeset = ChangeSet {
                id: format!("bus-{}", crate::project_revision(project)),
                author: "pcb-bus-route".into(),
                rationale: Some("Route bus members around obstacles".into()),
                created_at: String::new(),
                operations: candidate.operations.clone(),
            };
            accepted = Some(register_lightweight_preview(
                &state,
                project,
                &library,
                &changeset,
            )?);
            Ok(())
        },
    );
    match result {Ok(candidate)=>Json(serde_json::json!({"preview":accepted.unwrap(),"traces":candidate.traces,"members":candidate.members})).into_response(),Err(error)=>reject(error)}
}

#[path = "board/bus_via.rs"]
pub(crate) mod bus_via;
pub(crate) use bus_via::BusViaRequest;
pub(crate) async fn preview_bus_via(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<BusViaRequest>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"project not found"})),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    let mut accepted = None;
    let result = bus_via::plan_bus_via(project, &library, &request, |candidate| {
        let changeset = ChangeSet {
            id: format!("bus-via-{}", crate::project_revision(project)),
            author: "pcb-bus-route".into(),
            rationale: Some("Take bus members to another layer through a row of vias".into()),
            created_at: String::new(),
            operations: candidate.operations.clone(),
        };
        accepted = Some(register_lightweight_preview(
            &state,
            project,
            &library,
            &changeset,
        )?);
        Ok(())
    });
    match result {Ok(c)=>Json(serde_json::json!({"preview":accepted.unwrap(),"traces":c.traces,"vias":c.vias,"members":c.members})).into_response(),Err(error)=>(StatusCode::UNPROCESSABLE_ENTITY,Json(serde_json::json!({"error":error}))).into_response()}
}

pub(crate) use route_preview_rs::drag::DragRouteRequest;
fn drag_project(project: &Project) -> route_preview_rs::drag::Project {
    route_preview_rs::drag::Project {
        design_rules: project.design_rules.clone(),
        board: route_preview_rs::drag::Board {
            traces: project.board.traces.clone(),
            vias: project.board.vias.clone(),
            layer_count: project.board.layer_count,
            diff_pair_constraints: project.board.diff_pair_constraints.clone(),
            outline: board_outline_polygon(&project.board),
            zones: project
                .board
                .zones
                .iter()
                .map(|z| route_preview_rs::drag::Zone {
                    net_name: z.net_name.clone(),
                    layer: z.layer.clone(),
                })
                .collect(),
        },
    }
}
fn drag_pads(pads: &[BoardPad]) -> Vec<route_preview_rs::drag::BoardPad> {
    pads.iter()
        .map(|p| route_preview_rs::drag::BoardPad {
            cx: p.cx,
            cy: p.cy,
            w: p.w,
            h: p.h,
            net: p.net.clone(),
            side: p.side.clone(),
            plated: p.plated,
            bounds: p.bounds(),
            land: p.land().routing_land(),
        })
        .collect()
}
#[cfg(test)]
fn drag_sliding_neighbour(
    project: &Project,
    pads: &[BoardPad],
    selected: &BTreeSet<String>,
    trace: &BoardTrace,
    join: (f64, f64),
    delta: (f64, f64),
) -> Option<route_preview_rs::drag::SlidingNeighbor> {
    route_preview_rs::drag::drag_sliding_neighbour(
        &drag_project(project),
        &drag_pads(pads),
        selected,
        trace,
        join,
        delta,
    )
}
#[cfg(test)]
fn drag_sliding_chain(
    project: &Project,
    pads: &[BoardPad],
    selected: &BTreeSet<String>,
    trace: &BoardTrace,
    join: (f64, f64),
    delta: (f64, f64),
) -> Option<route_preview_rs::drag::SlidingChain> {
    route_preview_rs::drag::drag_sliding_chain(
        &drag_project(project),
        &drag_pads(pads),
        selected,
        trace,
        join,
        delta,
    )
}
/// Read-only gesture context: no candidate registration or DRC on pointer moves.
pub(crate) async fn drag_route_context(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<DragRouteRequest>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"project not found"})),
        )
            .into_response();
    };
    let geometry = drag_project(project);
    if let Err(error) = route_preview_rs::drag::validate(&geometry, &request) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({"error":error})),
        )
            .into_response();
    }
    let library = state.project_footprints(project).await;
    let pads = drag_pads(&resolve_board_pads(project, &library));
    let snapshot = route_preview_rs::drag::Snapshot {
        engine_build: route_preview_rs::ENGINE_BUILD.into(),
        project: geometry,
        pads,
        request,
    };
    (
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(snapshot),
    )
        .into_response()
}
/// Recompute from current stored geometry, validate, then register a guarded
/// native candidate. Browser traces are never accepted as candidate geometry.
pub(crate) async fn preview_drag_route(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<DragRouteRequest>,
) -> impl IntoResponse {
    let reject = |error: String| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({"error":error})),
        )
            .into_response()
    };
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"project not found"})),
        )
            .into_response();
    };
    let geometry = drag_project(project);
    if let Err(error) = route_preview_rs::drag::validate(&geometry, &request) {
        return reject(error);
    }
    let library = state.project_footprints(project).await;
    let pads = drag_pads(&resolve_board_pads(project, &library));
    let candidate = match route_preview_rs::drag::compute(&geometry, &pads, &request, None) {
        Ok(c) => c,
        Err(e) => return reject(e),
    };
    let endpoint = request.drag_endpoint.is_some();
    let revision = crate::project_revision(project);
    let changeset = ChangeSet {
        id: format!(
            "{}-{revision}",
            if endpoint { "endpoint-drag" } else { "drag" }
        ),
        author: if endpoint {
            "pcb-endpoint-drag"
        } else {
            "pcb-drag-route"
        }
        .into(),
        rationale: Some(
            if endpoint {
                "Reroute a dragged trace endpoint"
            } else {
                "Reroute dragged tracks through pointer"
            }
            .into(),
        ),
        created_at: String::new(),
        operations: candidate.operations,
    };
    match register_lightweight_preview(&state, project, &library, &changeset) {
        Ok(preview) => Json(serde_json::json!({"preview":preview,"traces":candidate.traces,"removed_trace_ids":candidate.removed_trace_ids,"quick_legs":candidate.quick_legs})).into_response(),
        Err(error) => reject(error),
    }
}

/// Persist one interactive-route leg. The browser supplies only
/// gesture intent; copper geometry, IDs, history and the continuation token are
/// owned by the server.
pub(crate) async fn commit_interactive_route(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<InteractiveRouteRequest>,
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
    let cache_key = interactive_cache_key(project, &request);
    let library = state.project_footprints(project).await;
    let geometry = interactive_geometry_fingerprint(project, &library);
    let cached = state
        .interactive_route_cache
        .lock()
        .ok()
        .and_then(|mut cache| cache.remove(&id))
        .filter(|entry| {
            cache_key.as_ref() == Some(&entry.key) && geometry.as_ref() == Some(&entry.geometry)
        });
    let (resolved, segments, preview_reused) = if let Some(entry) = cached {
        (entry.resolved, entry.segments, true)
    } else {
        let mut request = request;
        let mut pads = resolve_board_pads(project, &library);
        if let Err(error) = resolve_route_continuation(project, &mut request, &mut pads) {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response();
        }
        let mut resolved = match resolve_interactive_route(project, &pads, &request) {
            Ok(value) => value,
            Err(error) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse { error }),
                )
                    .into_response()
            }
        };
        let Some(segments) = interactive_route_segments(project, &pads, &mut resolved) else {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse {
                    error: "no clear route".to_string(),
                }),
            )
                .into_response();
        };
        (resolved, segments, false)
    };
    let before = project.clone();
    let mut projected = project.board.clone();
    let mut trace_ids = Vec::with_capacity(segments.len());
    let mut operations = Vec::with_capacity(segments.len() + 3);
    // Ending part-way along a track splits it there, so the joint is a vertex
    // both tracks end at instead of one track lying across the other.
    if let Some(split) = resolved
        .end_split_trace
        .as_ref()
        .and_then(|id| project.board.traces.iter().find(|trace| trace.id == *id))
        .cloned()
    {
        let (px, py) = (resolved.end.x, resolved.end.y);
        let interior = (split.x1 - px).hypot(split.y1 - py) > 1e-6
            && (split.x2 - px).hypot(split.y2 - py) > 1e-6;
        if interior {
            projected.traces.retain(|trace| trace.id != split.id);
            operations.push(ChangeSetOperation::RemoveTrace {
                trace_id: split.id.clone(),
            });
            for (x1, y1, x2, y2) in [(split.x1, split.y1, px, py), (px, py, split.x2, split.y2)] {
                let piece = BoardTrace {
                    id: next_board_id(&projected, "trace"),
                    x1,
                    y1,
                    x2,
                    y2,
                    ..split.clone()
                };
                projected.traces.push(piece.clone());
                operations.push(ChangeSetOperation::AddTrace { trace: piece });
            }
        }
    }
    // A leg that had to leave along this net's own track (no separate path was
    // clear) is not laid a second time over it. Its leading segments that lie
    // wholly on saved copper of the net are left out, and the leg joins that
    // copper where it departs from it, at a vertex.
    let covered = leading_segments_on_own_copper(
        &projected,
        &segments,
        &resolved.layer,
        &resolved.net_name,
        resolved.width,
    );
    let segments: Vec<InteractiveRouteSegment> = segments.into_iter().skip(covered).collect();
    if covered > 0 {
        if let Some(first) = segments.first() {
            let (px, py) = (first.x1, first.y1);
            let split = projected
                .traces
                .iter()
                .find(|trace| {
                    trace.layer == resolved.layer
                        && trace.net_name.as_deref() == Some(resolved.net_name.as_str())
                        && point_segment_distance(px, py, trace) < 1e-3
                        && (trace.x1 - px).hypot(trace.y1 - py) > 1e-3
                        && (trace.x2 - px).hypot(trace.y2 - py) > 1e-3
                })
                .cloned();
            if let Some(split) = split {
                projected.traces.retain(|trace| trace.id != split.id);
                operations.push(ChangeSetOperation::RemoveTrace {
                    trace_id: split.id.clone(),
                });
                for (x1, y1, x2, y2) in [(split.x1, split.y1, px, py), (px, py, split.x2, split.y2)]
                {
                    let piece = BoardTrace {
                        id: next_board_id(&projected, "trace"),
                        x1,
                        y1,
                        x2,
                        y2,
                        ..split.clone()
                    };
                    projected.traces.push(piece.clone());
                    operations.push(ChangeSetOperation::AddTrace { trace: piece });
                }
            }
        }
    }
    for segment in segments {
        let trace = BoardTrace {
            id: next_board_id(&projected, "trace"),
            layer: resolved.layer.clone(),
            width: resolved.width,
            net_name: Some(resolved.net_name.clone()),
            x1: segment.x1,
            y1: segment.y1,
            x2: segment.x2,
            y2: segment.y2,
        };
        trace_ids.push(trace.id.clone());
        projected.traces.push(trace.clone());
        operations.push(ChangeSetOperation::AddTrace { trace });
    }
    let changeset = ChangeSet {
        id: format!(
            "interactive-route-{}",
            trace_ids.first().cloned().unwrap_or_default()
        ),
        author: "pcb-interactive-route".to_string(),
        rationale: Some("interactive route leg".to_string()),
        created_at: String::new(),
        operations,
    };
    if let Err(error) = apply_changeset(project, &changeset) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response();
    }
    let completed = crate::common::connectivity::board_connectivity(project, &library)
        .nets
        .iter()
        .find(|net| net.net_name == resolved.net_name)
        .is_some_and(|net| net.completion >= 1.0);
    {
        let mut histories = state.project_history.write().await;
        histories.entry(id).or_default().record_with_merge_key(
            before,
            project.clone(),
            changeset,
            crate::project_activity::route_merge_key(),
        );
    }
    state.persist_project(project);
    let continuation = trace_ids
        .last()
        .map(|trace_id| InteractiveRouteContinuation {
            trace_id: trace_id.clone(),
            endpoint: "end".to_string(),
            via_id: None,
        });
    (
        StatusCode::OK,
        Json(InteractiveRouteCommitResponse {
            board: project.board.clone(),
            trace_ids,
            net_name: resolved.net_name,
            layer: resolved.layer,
            width: resolved.width,
            start: resolved.start,
            end: resolved.end,
            end_anchor: resolved.end_anchor,
            continuation,
            completed,
            end_connected: resolved.end_on_copper,
            preview_reused,
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct InteractiveRouteViaRequest {
    pub(crate) continuation: InteractiveRouteContinuation,
    pub(crate) requested_layer: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct InteractiveRouteViaResponse {
    pub(crate) board: Board,
    pub(crate) via_id: String,
    pub(crate) continuation: InteractiveRouteContinuation,
    /// The source trace's persisted layer. Only undo returns it, so the
    /// browser never guesses which layer a multi-layer via came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) restored_layer: Option<String>,
}

/// Place the via for a route continuation as one persisted ChangeSet. Diameter,
/// drill, net and location are resolved from the saved trace and board rules.
pub(crate) async fn commit_interactive_route_via(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<InteractiveRouteViaRequest>,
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
    let trace = match project
        .board
        .traces
        .iter()
        .find(|trace| trace.id == request.continuation.trace_id)
    {
        Some(trace) if trace.layer.ends_with("_copper") => trace.clone(),
        _ => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse {
                    error: "route continuation trace is not persisted copper".to_string(),
                }),
            )
                .into_response()
        }
    };
    let Some(net_name) = trace.net_name.clone() else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "route continuation has no net".to_string(),
            }),
        )
            .into_response();
    };
    if request.continuation.via_id.is_some() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "route continuation already has a via".to_string(),
            }),
        )
            .into_response();
    }
    if !copper_layers(project.board.layer_count)
        .iter()
        .any(|layer| layer == &request.requested_layer)
    {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "via target is not a board copper layer".to_string(),
            }),
        )
            .into_response();
    }
    if request.requested_layer == trace.layer {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "via must change the route copper layer".to_string(),
            }),
        )
            .into_response();
    }
    let (x, y) = match request.continuation.endpoint.as_str() {
        "start" => (trace.x1, trace.y1),
        "end" => (trace.x2, trace.y2),
        _ => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse {
                    error: "route continuation endpoint is invalid".to_string(),
                }),
            )
                .into_response()
        }
    };
    let library = state.project_footprints(project).await;
    let pads = resolve_board_pads(project, &library);
    if plated_pad_at(&pads, &net_name, x, y).is_some() {
        // The plated barrel is already the layer transition. Do not persist a
        // coincident via or record a no-op change in project history.
        return (
            StatusCode::OK,
            Json(InteractiveRouteViaResponse {
                board: project.board.clone(),
                via_id: String::new(),
                continuation: request.continuation,
                restored_layer: None,
            }),
        )
            .into_response();
    }
    if has_matching_via(&project.board, &net_name, x, y) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "route continuation already has a via at this endpoint".to_string(),
            }),
        )
            .into_response();
    }
    let (diameter, drill) = match resolve_via_dimensions(project, &net_name) {
        Ok(pair) => pair,
        Err(error) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response()
        }
    };
    if let Err(error) = check_via_placement(project, &pads, &net_name, x, y, diameter) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response();
    }
    let via = BoardVia {
        id: next_board_id(&project.board, "via"),
        x,
        y,
        diameter,
        drill,
        net_name: Some(net_name),
        stack: None,
    };
    let before = project.clone();
    let changeset = ChangeSet {
        id: format!("interactive-via-{}", via.id),
        author: "pcb-interactive-route".to_string(),
        rationale: Some("interactive route via".to_string()),
        created_at: String::new(),
        operations: vec![ChangeSetOperation::AddVia { via: via.clone() }],
    };
    if let Err(error) = apply_changeset(project, &changeset) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response();
    }
    state
        .project_history
        .write()
        .await
        .entry(id)
        .or_default()
        .record_with_merge_key(
            before,
            project.clone(),
            changeset,
            crate::project_activity::route_merge_key(),
        );
    state.persist_project(project);
    let continuation = InteractiveRouteContinuation {
        via_id: Some(via.id.clone()),
        ..request.continuation
    };
    (
        StatusCode::OK,
        Json(InteractiveRouteViaResponse {
            board: project.board.clone(),
            via_id: via.id,
            continuation,
            restored_layer: None,
        }),
    )
        .into_response()
}

/// Remove only the immediately preceding server-issued via from a route token.
pub(crate) async fn undo_interactive_route_via(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(continuation): Json<InteractiveRouteContinuation>,
) -> impl IntoResponse {
    let Some(via_id) = continuation.via_id.clone() else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "route continuation has no reversible via".to_string(),
            }),
        )
            .into_response();
    };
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
    let trace = match project
        .board
        .traces
        .iter()
        .find(|trace| trace.id == continuation.trace_id)
    {
        Some(trace) => trace,
        None => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse {
                    error: "route continuation trace is not persisted".to_string(),
                }),
            )
                .into_response()
        }
    };
    let restored_layer = trace.layer.clone();
    let (x, y) = match continuation.endpoint.as_str() {
        "start" => (trace.x1, trace.y1),
        "end" => (trace.x2, trace.y2),
        _ => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse {
                    error: "route continuation endpoint is invalid".to_string(),
                }),
            )
                .into_response()
        }
    };
    let net = trace.net_name.as_deref();
    let valid = project.board.vias.iter().any(|via| {
        via.id == via_id
            && via.net_name.as_deref() == net
            && (via.x - x).abs() < 1e-6
            && (via.y - y).abs() < 1e-6
    });
    if !valid {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "reversible via does not match continuation".to_string(),
            }),
        )
            .into_response();
    }
    let before = project.clone();
    let changeset = ChangeSet {
        id: format!("undo-interactive-via-{via_id}"),
        author: "pcb-interactive-route".to_string(),
        rationale: Some("undo route via".to_string()),
        created_at: String::new(),
        operations: vec![ChangeSetOperation::RemoveVia { via_id }],
    };
    if let Err(error) = apply_changeset(project, &changeset) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response();
    }
    state
        .project_history
        .write()
        .await
        .entry(id)
        .or_default()
        .record_with_merge_key(
            before,
            project.clone(),
            changeset,
            crate::project_activity::route_merge_key(),
        );
    state.persist_project(project);
    let continuation = InteractiveRouteContinuation {
        via_id: None,
        ..continuation
    };
    (
        StatusCode::OK,
        Json(InteractiveRouteViaResponse {
            board: project.board.clone(),
            via_id: String::new(),
            continuation,
            restored_layer: Some(restored_layer),
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct PlaceBoardViaRequest {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

#[derive(Debug, Serialize)]
pub(crate) struct PlaceBoardViaResponse {
    pub(crate) board: Board,
    pub(crate) via_id: String,
}

/// Standalone via placement resolves the touched saved pad/trace and via sizes
/// on the server; an unconnected point is refused rather than guessed locally.
pub(crate) async fn place_board_via(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<PlaceBoardViaRequest>,
) -> impl IntoResponse {
    if !request.x.is_finite() || !request.y.is_finite() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "via coordinates must be finite".to_string(),
            }),
        )
            .into_response();
    }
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
    let library = state.project_footprints(project).await;
    let pads = resolve_board_pads(project, &library);
    let net = pads
        .iter()
        .filter(|pad| {
            (pad.cx - request.x).hypot(pad.cy - request.y) <= INTERACTIVE_ROUTE_ANCHOR_RADIUS
        })
        .find_map(|pad| pad.net.clone())
        .or_else(|| {
            project
                .board
                .traces
                .iter()
                .filter(|trace| {
                    trace.layer.ends_with("_copper")
                        && point_segment_distance(request.x, request.y, trace) <= 1.0
                })
                .find_map(|trace| trace.net_name.clone())
        });
    let Some(net_name) = net else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "via must touch saved net copper or pad".to_string(),
            }),
        )
            .into_response();
    };
    let (diameter, drill) = match resolve_via_dimensions(project, &net_name) {
        Ok(pair) => pair,
        Err(error) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response()
        }
    };
    if let Err(error) =
        check_via_placement(project, &pads, &net_name, request.x, request.y, diameter)
    {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response();
    }
    let via = BoardVia {
        id: next_board_id(&project.board, "via"),
        x: request.x,
        y: request.y,
        diameter,
        drill,
        net_name: Some(net_name),
        stack: None,
    };
    let before = project.clone();
    let changeset = ChangeSet {
        id: format!("place-via-{}", via.id),
        author: "pcb-via".to_string(),
        rationale: Some("place board via".to_string()),
        created_at: String::new(),
        operations: vec![ChangeSetOperation::AddVia { via: via.clone() }],
    };
    if let Err(error) = apply_changeset(project, &changeset) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: error.to_string(),
            }),
        )
            .into_response();
    }
    state
        .project_history
        .write()
        .await
        .entry(id)
        .or_default()
        .record_with_merge_key(
            before,
            project.clone(),
            changeset,
            // Pressed at the start of a hand-routed track, the via is part of
            // that track's undo step. The Place Via tool names no track.
            crate::project_activity::route_merge_key(),
        );
    state.persist_project(project);
    (
        StatusCode::OK,
        Json(PlaceBoardViaResponse {
            board: project.board.clone(),
            via_id: via.id,
        }),
    )
        .into_response()
}

#[cfg(test)]
#[path = "board/tests.rs"]
mod tests;
