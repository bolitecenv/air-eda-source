//! Pure board signal/power integrity analyses.  Coordinates use AIR-eda canvas
//! units (10 units = 1 mm); callers decide how to surface these reports.

use crate::common::connectivity::{via_touches_trace, BoardConnectivity};
use crate::common::geometry::closest_point_on_segment;
use core_rs::{BoardTrace, BoardVia, Project, ValidationIssue, ValidationSeverity};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Serialize)]
pub struct SignalIntegrityReport {
    pub pairs: Vec<DiffPairMeasurement>,
    pub issues: Vec<ValidationIssue>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiffPairMeasurement {
    pub constraint_id: String,
    pub plus_length_mm: f64,
    pub minus_length_mm: f64,
    pub skew_mm: f64,
    pub plus_vias: usize,
    pub minus_vias: usize,
    pub reference_plane_present: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PowerIntegrityConfig {
    pub net_name: String,
    pub current_a: f64,
    pub max_drop_v: f64,
    pub copper_thickness_um: f64,
    /// Minimum acceptable routed width, in canvas units.
    pub min_width: f64,
    pub source: Point,
    pub sink: Point,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PowerIntegrityReport {
    pub nets: Vec<PowerMeasurement>,
    pub issues: Vec<ValidationIssue>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PowerMeasurement {
    pub net_name: String,
    pub path_found: bool,
    pub path_length_mm: Option<f64>,
    pub estimated_resistance_ohm: Option<f64>,
    pub estimated_drop_v: Option<f64>,
    pub narrow_trace_ids: Vec<String>,
}

/// Check topology and simple measurable constraints for every explicit pair.
/// Pair spacing is intentionally not checked here; geometry clearance belongs
/// to the board DRC and exact pair spacing needs an offset-trace model.
pub fn analyze_usb_signal_integrity(project: &Project) -> SignalIntegrityReport {
    let mut issues = Vec::new();
    let pairs = project
        .board
        .diff_pair_constraints
        .iter()
        .map(|pair| {
            let plus = traces_for(project, &pair.plus_net);
            let minus = traces_for(project, &pair.minus_net);
            if plus.is_empty() || minus.is_empty() {
                issues.push(issue(
                    "SIGPAIR_TRACE_MISSING",
                    format!("{}: both pair nets require routed traces", pair.id),
                ));
            }
            for (net, traces) in [(&pair.plus_net, &plus), (&pair.minus_net, &minus)] {
                let layers: BTreeSet<&str> = traces.iter().map(|t| t.layer.as_str()).collect();
                let widths: BTreeSet<u64> = traces.iter().map(|t| t.width.to_bits()).collect();
                if widths.len() > 1 || (layers.len() > 1 && !has_layer_transition_vias(project, traces, net)) {
                    issues.push(issue(
                        "SIGPAIR_TRACE_INCONSISTENT",
                        format!("{}: {net} changes layer without a same-net transition via, or uses inconsistent width", pair.id),
                    ));
                }
                if let Some(detail) = branch_detail(traces) {
                    issues.push(issue(
                        "SIGPAIR_STUB_OR_BRANCH",
                        format!("{}: {net} {detail}", pair.id),
                    ));
                }
            }
            let plus_vias = via_count(project, &pair.plus_net);
            let minus_vias = via_count(project, &pair.minus_net);
            if plus_vias != minus_vias {
                issues.push(issue(
                    "SIGPAIR_VIA_COUNT_MISMATCH",
                    format!(
                        "{}: plus/minus via counts differ ({plus_vias}/{minus_vias})",
                        pair.id
                    ),
                ));
            }
            let reference_plane_present = pair.reference_layer.as_ref().is_some_and(|layer| {
                project
                    .board
                    .zones
                    .iter()
                    .any(|z| z.layer == *layer && z.net_name.eq_ignore_ascii_case("GND"))
            });
            if !reference_plane_present {
                issues.push(issue(
                    "SIGPAIR_REFERENCE_GND_MISSING",
                    format!("{}: reference_layer has no GND zone", pair.id),
                ));
            }
            let plus_length_mm = trace_length_mm(&plus);
            let minus_length_mm = trace_length_mm(&minus);
            let skew_mm = (plus_length_mm - minus_length_mm).abs();
            let permitted = if pair.length_tolerance > 0.0 {
                pair.length_tolerance / 10.0
            } else {
                pair.max_skew / 10.0
            };
            if !plus.is_empty() && !minus.is_empty() && skew_mm > permitted {
                issues.push(issue(
                    "SIGPAIR_SKEW_EXCEEDED",
                    format!(
                        "{}: {:.3} mm skew exceeds {:.3} mm",
                        pair.id, skew_mm, permitted
                    ),
                ));
            }
            DiffPairMeasurement {
                constraint_id: pair.id.clone(),
                plus_length_mm,
                minus_length_mm,
                skew_mm,
                plus_vias,
                minus_vias,
                reference_plane_present,
            }
        })
        .collect();
    SignalIntegrityReport { pairs, issues }
}

/// Complete API analysis with resolved footprint/reference-plane geometry.
pub fn analyze_usb_signal_integrity_with_library(
    project: &Project,
    connectivity: &BoardConnectivity,
    library: &HashMap<String, crate::ComponentFootprint>,
) -> SignalIntegrityReport {
    let mut report = analyze_usb_signal_integrity_with_connectivity(project, connectivity);
    // Replace the nominal existence check with the same reference check used
    // by board DRC and fabrication export, without duplicate missing-zone errors.
    report
        .issues
        .retain(|i| i.code != "SIGPAIR_REFERENCE_GND_MISSING");
    report
        .issues
        .extend(super::reference_plane::reference_plane_issues(
            project, library,
        ));
    report
}

/// Add physical-pad completion checks to the pair analysis. Kept separate so
/// pure geometry callers and fixtures without resolved footprints remain valid.
pub fn analyze_usb_signal_integrity_with_connectivity(
    project: &Project,
    connectivity: &BoardConnectivity,
) -> SignalIntegrityReport {
    let mut report = analyze_usb_signal_integrity(project);
    for pair in &project.board.diff_pair_constraints {
        let progress = |net: &str| connectivity.nets.iter().find(|entry| entry.net_name == net);
        let (Some(plus), Some(minus)) = (progress(&pair.plus_net), progress(&pair.minus_net))
        else {
            continue;
        };
        if plus.connected_segments < plus.required_segments
            || minus.connected_segments < minus.required_segments
        {
            let status = format!(
                "plus {} {}/{}, minus {} {}/{}",
                pair.plus_net,
                plus.connected_segments,
                plus.required_segments,
                pair.minus_net,
                minus.connected_segments,
                minus.required_segments
            );
            report.issues.push(ValidationIssue {
                detail: None,
                code: "SIGPAIR_INCOMPLETE_CONNECTIVITY".into(),
                severity: ValidationSeverity::Error,
                message: format!("{}: PCB connectivity incomplete ({status})", pair.id),
                hint: Some(format!(
                    "Route every saved-pair member to completion ({status})"
                )),
                location: None,
            });
        }
    }
    report
}

/// Estimate DC voltage drop along the shortest routed path for each configured
/// power net.  This excludes vias, planes, temperature, connector/contact and
/// current-sharing effects; it is a conservative review aid, not a sign-off.
pub fn analyze_power_integrity(
    project: &Project,
    configs: &[PowerIntegrityConfig],
) -> PowerIntegrityReport {
    let mut issues = Vec::new();
    let nets = configs
        .iter()
        .map(|config| {
            let traces = traces_for(project, &config.net_name);
            let vias: Vec<&BoardVia> = project
                .board
                .vias
                .iter()
                .filter(|via| via.net_name.as_deref() == Some(&config.net_name))
                .collect();
            let (path, length_canvas) = shortest_path(&traces, &vias, config.source, config.sink);
            let narrow_trace_ids: Vec<String> = path
                .as_ref()
                .map(|path| {
                    path.iter()
                        .filter(|(t, _)| t.width < config.min_width)
                        .map(|(t, _)| t.id.clone())
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect()
                })
                .unwrap_or_default();
            if path.is_none() {
                issues.push(issue(
                    "POWER_PATH_MISSING",
                    format!("{}: no routed path from source to sink", config.net_name),
                ));
            }
            if !narrow_trace_ids.is_empty() {
                issues.push(issue(
                    "POWER_TRACE_TOO_NARROW",
                    format!(
                        "{}: path has traces below configured minimum width",
                        config.net_name
                    ),
                ));
            }
            let (estimated_resistance_ohm, estimated_drop_v) = path
                .as_ref()
                .map(|path| {
                    let thickness_m = config.copper_thickness_um * 1e-6;
                    let resistance = path
                        .iter()
                        .map(|(t, length_canvas)| {
                            let length_m = length_canvas / 10.0 / 1000.0;
                            let width_m = t.width / 10.0 / 1000.0;
                            1.724e-8 * length_m / (width_m * thickness_m)
                        })
                        .sum::<f64>();
                    (resistance, resistance * config.current_a)
                })
                .unzip();
            if estimated_drop_v.is_some_and(|drop| drop > config.max_drop_v) {
                issues.push(issue(
                    "POWER_DROP_EXCEEDED",
                    format!(
                        "{}: estimated {:.4} V drop exceeds {:.4} V",
                        config.net_name,
                        estimated_drop_v.unwrap(),
                        config.max_drop_v
                    ),
                ));
            }
            PowerMeasurement {
                net_name: config.net_name.clone(),
                path_found: path.is_some(),
                path_length_mm: length_canvas.map(|v| v / 10.0),
                estimated_resistance_ohm,
                estimated_drop_v,
                narrow_trace_ids,
            }
        })
        .collect();
    PowerIntegrityReport { nets, issues }
}

fn traces_for<'a>(project: &'a Project, net: &str) -> Vec<&'a BoardTrace> {
    project
        .board
        .traces
        .iter()
        .filter(|t| t.net_name.as_deref() == Some(net))
        .collect()
}
fn via_count(project: &Project, net: &str) -> usize {
    project
        .board
        .vias
        .iter()
        .filter(|v| v.net_name.as_deref() == Some(net))
        .count()
}
fn has_layer_transition_vias(project: &Project, traces: &[&BoardTrace], net: &str) -> bool {
    let transition_points: Vec<(f64, f64)> = traces
        .iter()
        .flat_map(|a| {
            traces.iter().filter_map(move |b| {
                (a.layer != b.layer)
                    .then_some([(a.x1, a.y1), (a.x2, a.y2)])
                    .into_iter()
                    .flatten()
                    .find(|point| {
                        (b.x1 - point.0).hypot(b.y1 - point.1) < 1e-6
                            || (b.x2 - point.0).hypot(b.y2 - point.1) < 1e-6
                    })
            })
        })
        .collect();
    !transition_points.is_empty()
        && transition_points.iter().all(|point| {
            project.board.vias.iter().any(|via| {
                via.net_name.as_deref() == Some(net)
                    && (via.x - point.0).hypot(via.y - point.1) < 1e-6
            })
        })
}
fn trace_length_canvas(trace: &BoardTrace) -> f64 {
    (trace.x2 - trace.x1).hypot(trace.y2 - trace.y1)
}
fn trace_length_mm(traces: &[&BoardTrace]) -> f64 {
    traces.iter().map(|t| trace_length_canvas(t) / 10.0).sum()
}
fn issue(code: &str, message: String) -> ValidationIssue {
    ValidationIssue {
        detail: None,
        code: code.into(),
        severity: ValidationSeverity::Error,
        message,
        hint: Some("Review the routed geometry and approved stackup constraints".into()),
        location: None,
    }
}

type Node = (i64, i64, String);
fn node(point: Point, layer: &str) -> Node {
    // Rotated footprint coordinates carry floating-point noise (e.g.
    // 363.50000000000006 versus a stored trace endpoint at 363.5). Use a
    // sub-nanometre grid consistent with the contact/dedup tolerance; raw
    // IEEE bit identity can disconnect an otherwise proven physical path.
    (
        (point.x * 1e6).round() as i64,
        (point.y * 1e6).round() as i64,
        layer.into(),
    )
}
fn trace_nodes(trace: &BoardTrace) -> (Node, Node) {
    (
        node(
            Point {
                x: trace.x1,
                y: trace.y1,
            },
            &trace.layer,
        ),
        node(
            Point {
                x: trace.x2,
                y: trace.y2,
            },
            &trace.layer,
        ),
    )
}
fn branch_detail(traces: &[&BoardTrace]) -> Option<&'static str> {
    let mut degrees: HashMap<Node, usize> = HashMap::new();
    for trace in traces {
        let (a, b) = trace_nodes(trace);
        *degrees.entry(a).or_default() += 1;
        *degrees.entry(b).or_default() += 1;
    }
    if degrees.values().any(|degree| *degree > 2) {
        return Some("has a trace graph degree above 2");
    }
    // A junction can also fall inside a segment, without a shared endpoint
    // in the stored polyline. Two coincident runs double-count route length.
    let has_interior_junction = traces.iter().enumerate().any(|(i, a)| {
        let ends = [(a.x1, a.y1), (a.x2, a.y2)];
        traces[..i].iter().filter(|b| a.layer == b.layer).any(|b| {
            let other = [(b.x1, b.y1), (b.x2, b.y2)];
            let shared_ends = ends
                .iter()
                .filter(|&&(x, y)| other.iter().any(|&(u, v)| (x - u).hypot(y - v) < 1e-6))
                .count();
            shared_ends == 2
                || (shared_ends == 0 && crate::common::geometry::segments_intersect(
                    ends[0], ends[1], other[0], other[1],
                ))
                || ends.iter().any(|&p| interior_contact(p, b))
                || other.iter().any(|&p| interior_contact(p, a))
        })
    });
    has_interior_junction.then_some("has intersecting or overlapping trace centerlines at an interior contact")
}

fn interior_contact((x, y): (f64, f64), trace: &BoardTrace) -> bool {
    (x - trace.x1).hypot(y - trace.y1) > 1e-6
        && (x - trace.x2).hypot(y - trace.y2) > 1e-6
        && point_on_trace(Point { x, y }, trace)
}

type PowerTracePath<'a> = Vec<(&'a BoardTrace, f64)>;

fn shortest_path<'a>(
    traces: &[&'a BoardTrace],
    vias: &[&BoardVia],
    source: Point,
    sink: Point,
) -> (Option<PowerTracePath<'a>>, Option<f64>) {
    let start = node(source, "__power_source__");
    let goal = node(sink, "__power_sink__");
    let mut graph: HashMap<Node, Vec<(Node, usize, f64)>> = HashMap::new();
    let mut via_contacts = vec![Vec::new(); vias.len()];
    for (index, trace) in traces.iter().enumerate() {
        let mut points = vec![
            Point {
                x: trace.x1,
                y: trace.y1,
            },
            Point {
                x: trace.x2,
                y: trace.y2,
            },
        ];
        for point in [source, sink] {
            if point_on_trace(point, trace) {
                points.push(point);
            }
        }
        for (via, contacts) in vias.iter().zip(&mut via_contacts) {
            if via_touches_trace(via, trace) {
                let (x, y) = closest_point_on_segment(
                    (via.x, via.y), (trace.x1, trace.y1), (trace.x2, trace.y2),
                );
                let contact = Point { x, y };
                points.push(contact);
                contacts.push(node(contact, &trace.layer));
            }
        }
        for other in traces {
            if trace.layer == other.layer {
                points.extend(trace_contact_points(trace, other));
            }
        }
        points.sort_by(|a, b| trace_parameter(trace, *a).total_cmp(&trace_parameter(trace, *b)));
        points.dedup_by(|a, b| (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6);
        for pair in points.windows(2) {
            let a = node(pair[0], &trace.layer);
            let b = node(pair[1], &trace.layer);
            let length = (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y);
            graph
                .entry(a.clone())
                .or_default()
                .push((b.clone(), index, length));
            graph.entry(b).or_default().push((a, index, length));
        }
        if point_on_trace(source, trace) {
            let trace_node = node(source, &trace.layer);
            graph
                .entry(start.clone())
                .or_default()
                .push((trace_node.clone(), index, 0.0));
            graph
                .entry(trace_node)
                .or_default()
                .push((start.clone(), index, 0.0));
        }
        if point_on_trace(sink, trace) {
            let trace_node = node(sink, &trace.layer);
            graph
                .entry(goal.clone())
                .or_default()
                .push((trace_node.clone(), index, 0.0));
            graph
                .entry(trace_node)
                .or_default()
                .push((goal.clone(), index, 0.0));
        }
    }
    for (via, contacts) in vias.iter().zip(via_contacts) {
        // Each touching trace is split on its own centreline. The via contributes
        // zero trace resistance, including when it is the requested terminal.
        let point = Point { x: via.x, y: via.y };
        let hub = node(point, &format!("__power_via_{}__", via.id));
        let terminals = [
            (node(point, "__power_source__") == start).then_some(start.clone()),
            (node(point, "__power_sink__") == goal).then_some(goal.clone()),
        ];
        if !contacts.is_empty() {
            for contact in contacts.into_iter().chain(terminals.into_iter().flatten()) {
                graph.entry(contact.clone()).or_default().push((hub.clone(), 0, 0.));
                graph.entry(hub.clone()).or_default().push((contact, 0, 0.));
            }
        }
    }
    let mut dist: HashMap<Node, f64> = HashMap::from([(start.clone(), 0.0)]);
    let mut prev: HashMap<Node, (Node, usize, f64)> = HashMap::new();
    let mut todo = vec![start.clone()];
    while !todo.is_empty() {
        let position = todo
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| dist[a].partial_cmp(&dist[b]).unwrap())
            .map(|(i, _)| i)
            .unwrap();
        let current = todo.swap_remove(position);
        if current == goal {
            break;
        }
        let current_distance = dist[&current];
        for (next, trace_index, weight) in graph.get(&current).into_iter().flatten() {
            let candidate = current_distance + weight;
            if candidate < *dist.get(next).unwrap_or(&f64::INFINITY) {
                dist.insert(next.clone(), candidate);
                prev.insert(next.clone(), (current.clone(), *trace_index, *weight));
                if !todo.contains(next) {
                    todo.push(next.clone());
                }
            }
        }
    }
    let Some(&total) = dist.get(&goal) else {
        return (None, None);
    };
    let mut cursor = goal;
    let mut segments = Vec::new();
    while cursor != start {
        let Some((before, index, length)) = prev.get(&cursor).cloned() else {
            return (None, None);
        };
        if length > 0.0 {
            segments.push((traces[index], length));
        }
        cursor = before;
    }
    segments.reverse();
    (Some(segments), Some(total))
}

/// Contact points which split a same-layer trace into electrically connected
/// graph edges. Callers already group traces by net, so this cannot join nets.
fn trace_contact_points(trace: &BoardTrace, other: &BoardTrace) -> Vec<Point> {
    let mut points = Vec::new();
    for point in [
        Point {
            x: trace.x1,
            y: trace.y1,
        },
        Point {
            x: trace.x2,
            y: trace.y2,
        },
        Point {
            x: other.x1,
            y: other.y1,
        },
        Point {
            x: other.x2,
            y: other.y2,
        },
    ] {
        if point_on_trace(point, trace) && point_on_trace(point, other) {
            points.push(point);
        }
    }
    let ax = trace.x2 - trace.x1;
    let ay = trace.y2 - trace.y1;
    let bx = other.x2 - other.x1;
    let by = other.y2 - other.y1;
    let denominator = ax * by - ay * bx;
    if denominator.abs() > 1e-6 {
        let qx = other.x1 - trace.x1;
        let qy = other.y1 - trace.y1;
        let t = (qx * by - qy * bx) / denominator;
        let u = (qx * ay - qy * ax) / denominator;
        if (-1e-6..=1.0 + 1e-6).contains(&t) && (-1e-6..=1.0 + 1e-6).contains(&u) {
            points.push(Point {
                x: trace.x1 + t * ax,
                y: trace.y1 + t * ay,
            });
        }
    }
    points
}

fn point_on_trace(point: Point, trace: &BoardTrace) -> bool {
    let dx = trace.x2 - trace.x1;
    let dy = trace.y2 - trace.y1;
    let scale = dx.abs().max(dy.abs()).max(1.0);
    ((point.x - trace.x1) * dy - (point.y - trace.y1) * dx).abs() <= 1e-6 * scale
        && point.x >= trace.x1.min(trace.x2) - 1e-6
        && point.x <= trace.x1.max(trace.x2) + 1e-6
        && point.y >= trace.y1.min(trace.y2) - 1e-6
        && point.y <= trace.y1.max(trace.y2) + 1e-6
}

fn trace_parameter(trace: &BoardTrace, point: Point) -> f64 {
    let dx = trace.x2 - trace.x1;
    let dy = trace.y2 - trace.y1;
    let length_sq = dx * dx + dy * dy;
    if length_sq <= f64::EPSILON {
        0.0
    } else {
        ((point.x - trace.x1) * dx + (point.y - trace.y1) * dy) / length_sq
    }
}

