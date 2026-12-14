//! Conservative projection check, not a field solver or proof of plane connectivity.
//! Detects ground-zone boundaries and copper-clearance cutouts beneath saved pairs.
use super::footprint::{resolve_board_pads, BoardPad};
use super::geometry::*;
use crate::ComponentFootprint;
use core_rs::{BoardTrace, BoardZone, Project, ValidationIssue, ValidationSeverity};
use std::collections::HashMap;

/// Imported pair constraints can use KiCad names while pours use board IDs.
pub(crate) fn reference_layer(name: &str) -> String {
    match name {
        "F.Cu" => "front_copper".into(),
        "B.Cu" => "back_copper".into(),
        _ => name.strip_prefix("In").and_then(|s| s.strip_suffix(".Cu"))
            .and_then(|s| s.parse::<usize>().ok()).filter(|i| *i > 0)
            .map_or_else(|| name.to_owned(), |i| format!("in{i}_copper")),
    }
}

pub fn reference_plane_issues(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<ValidationIssue> {
    reference_plane_issues_with_pads(project, &resolve_board_pads(project, library))
}

fn error(pair: &str, code: &str, detail: String) -> ValidationIssue {
    ValidationIssue {
        detail: None,
        code: code.into(), severity: ValidationSeverity::Error,
        message: format!("{pair}: {detail}"), location: None,
        hint: Some("Keep the entire signal projection over ground copper. This geometric check does not prove global ground connectivity or impedance.".into()),
    }
}

fn covered(t: &BoardTrace, polygon: &[[f64; 2]], margin: f64) -> bool {
    polygon.len() >= 3
        && point_in_polygon(t.x1, t.y1, polygon)
        && point_in_polygon(t.x2, t.y2, polygon)
        && segment_polygon_boundary_distance((t.x1, t.y1), (t.x2, t.y2), polygon) + 1e-9
            >= t.width / 2.0 + margin
}

/// Evaluate pair coverage using the already resolved board pads.
pub fn reference_plane_issues_with_pads(project: &Project, pads: &[BoardPad]) -> Vec<ValidationIssue> {
    let linear = project.linear_copper();
    let project = linear.as_ref();
    let board = &project.board;
    let outline = board_outline_polygon(board);
    let mut issues = Vec::new();
    for pair in &board.diff_pair_constraints {
        let reference = pair.reference_layer.as_deref().map(reference_layer);
        let ground: Vec<_> = board
            .zones
            .iter()
            .filter(|z| {
                Some(&z.layer) == reference.as_ref()
                    && z.net_name.eq_ignore_ascii_case("GND")
            })
            .collect();
        if ground.is_empty() {
            issues.push(error(
                &pair.id,
                "SIGPAIR_REFERENCE_GND_MISSING",
                "reference_layer has no GND zone".into(),
            ));
            continue;
        }
        let layer = reference.as_deref().unwrap();
        // One complete zone must support each segment. Split-zone unions are
        // conservatively rejected; no nominal zone-presence shortcut is used.
        for t in board.traces.iter().filter(|t| {
            t.layer.ends_with("_copper")
                && (t.net_name.as_ref() == Some(&pair.plus_net)
                    || t.net_name.as_ref() == Some(&pair.minus_net))
        }) {
            let failure = ground
                .iter()
                .map(|z| {
                    let poly = if z.outline.is_empty() {
                        outline.as_deref().unwrap_or(&[])
                    } else {
                        &z.outline
                    };
                    let edge = if z.edge_clearance > 0.0 {
                        z.edge_clearance
                    } else {
                        z.clearance
                    };
                    if t.layer == layer
                        || !covered(t, poly, 0.0)
                        || outline.as_ref().is_some_and(|o| !covered(t, o, edge))
                    {
                        return Some((
                            "SIGPAIR_REFERENCE_GND_COVERAGE",
                            format!(
                                "trace {} lacks full projection coverage on {} (zone {})",
                                t.id, layer, z.id
                            ),
                        ));
                    }
                    cutout(project, pads, t, z).map(|(witness, gap)| {
                        (
                            "SIGPAIR_REFERENCE_GND_INTERRUPTED",
                            format!(
                                "trace {} over {} clearance cutout on {}; signed gap {:.6} mm",
                                t.id,
                                witness,
                                layer,
                                gap / 10.0
                            ),
                        )
                    })
                })
                .collect::<Vec<_>>();
            if failure.iter().all(Option::is_some) {
                let (code, message) = failure.into_iter().flatten().next().unwrap();
                issues.push(error(&pair.id, code, message));
                break; // compact, deterministic first witness per constraint
            }
        }
    }
    issues
}

// Distance already travelled inside a filled terminal land. Only accept a
// radial exit with its entire round cap inside the signal-layer land. For
// stacked microvias require a co-located connection across the same plane.
pub(crate) fn launch_inset(
    vias: &[core_rs::BoardVia],
    v: &core_rs::BoardVia,
    t: &BoardTrace,
    reference: &str,
    start: (f64, f64),
    end: (f64, f64),
) -> Option<f64> {
    if v.net_name != t.net_name || !v.connects_layer(reference) {
        return None;
    }
    let (x, y) = (start.0 - v.x, start.1 - v.y);
    let d = x.hypot(y);
    if d < 1e-6 {
        return Some(0.);
    }
    let (u, w) = (end.0 - start.0, end.1 - start.1);
    if t.net_name.is_none()
        || x * u + y * w <= 0.
        || (x * w - y * u).abs() > 1e-7 * u.hypot(w)
        || !v
            .stack
            .as_ref()
            .is_some_and(|s| s.filling == Some(true) && s.capping == Some(true))
    {
        return None;
    }
    vias.iter()
        .any(|land| {
            land.net_name == v.net_name
                && (land.x - v.x).hypot(land.y - v.y) < 1e-6
                && land.connects_layer(reference)
                && land.connects_layer(&t.layer)
                && land
                    .stack
                    .as_ref()
                    .is_some_and(|s| s.filling == Some(true) && s.capping == Some(true))
                && d + t.width / 2. <= land.diameter_on(&t.layer) / 2. + 1e-9
        })
        .then_some(d)
}

fn cutout(
    project: &Project,
    pads: &[BoardPad],
    t: &BoardTrace,
    zone: &BoardZone,
) -> Option<(String, f64)> {
    let (a, b) = ((t.x1, t.y1), (t.x2, t.y2));
    let radius = t.width / 2.0 + zone.clearance;
    let ground = |net: Option<&str>| net.is_some_and(|n| n.eq_ignore_ascii_case("GND"));
    let mut nearest: Option<(String, f64)> = None;
    let mut observe = |name: String, gap: f64| {
        if gap < -1e-9 && nearest.as_ref().is_none_or(|(_, old)| gap < *old) {
            nearest = Some((name, gap));
        }
    };
    for other in &project.board.traces {
        if other.layer == zone.layer && !ground(other.net_name.as_deref()) {
            observe(
                format!("trace {}", other.id),
                segment_segment_distance(a, b, (other.x1, other.y1), (other.x2, other.y2))
                    - other.width / 2.0
                    - radius,
            );
        }
    }
    for v in &project.board.vias {
        if !v.connects_layer(&zone.layer) || ground(v.net_name.as_deref()) {
            continue;
        }
        // A functional same-net terminal necessarily perforates its reference.
        // Exempt only its endpoint; a same-net via under a remote run is checked.
        if [(a, b), (b, a)].into_iter().any(|(start, end)| {
            launch_inset(&project.board.vias, v, t, &zone.layer, start, end).is_some()
        }) {
            continue;
        }
        // At fine pitch the mate's antipad can overlap the signal's own
        // terminal cutout. Only ignore overlap proven to be wholly inside
        // that cutout. No allowance for unrelated vias or remote segments.
        let gap = point_segment_distance(v.x, v.y, a.0, a.1, b.0, b.1)
            - v.diameter_on(&zone.layer) / 2.
            - radius;
        if gap >= -1e-9 {
            continue;
        }
        let mates = project.board.diff_pair_constraints.iter().any(|q| {
            [
                (q.plus_net.as_str(), q.minus_net.as_str()),
                (q.minus_net.as_str(), q.plus_net.as_str()),
            ]
            .contains(&(
                t.net_name.as_deref().unwrap_or(""),
                v.net_name.as_deref().unwrap_or(""),
            ))
        });
        if mates
            && project.board.vias.iter().any(|own| {
                if own.net_name != t.net_name
                    || own.layer_span() != v.layer_span()
                    || !own.connects_layer(&zone.layer)
                {
                    return false;
                }
                [(a, b), (b, a)].into_iter().any(|(start, end)| {
                    launch_inset(&project.board.vias, own, t, &zone.layer, start, end).is_some()
                        && inside_terminal(
                            (own.x, own.y),
                            end,
                            (v.x, v.y),
                            t.width / 2.,
                            own.diameter_on(&zone.layer) / 2. + zone.clearance,
                            v.diameter_on(&zone.layer) / 2. + zone.clearance,
                        )
                })
            })
        {
            continue;
        }
        observe(format!("via {}", v.id), gap);
    }
    for p in pads {
        if ground(p.net.as_deref()) || !(p.plated || format!("{}_copper", p.side) == zone.layer) {
            continue;
        }
        let at_terminal = [a, b].iter().any(|q| {
            (q.0 - p.cx).abs() <= p.w / 2.0 + 1e-9 && (q.1 - p.cy).abs() <= p.h / 2.0 + 1e-9
        });
        if p.net == t.net_name && at_terminal {
            continue;
        }
        observe(
            format!(
                "pad {}.{}",
                p.component_path.as_deref().unwrap_or(&p.refdes),
                p.pin
            ),
            segment_rect_distance(a, b, p.cx, p.cy, p.w / 2.0, p.h / 2.0) - radius,
        );
    }
    for other in &project.board.zones {
        if other.layer != zone.layer || ground(Some(&other.net_name)) || other.outline.len() < 3 {
            continue;
        }
        let distance = if point_in_polygon(a.0, a.1, &other.outline)
            || point_in_polygon(b.0, b.1, &other.outline)
        {
            0.0
        } else {
            segment_polygon_boundary_distance(a, b, &other.outline)
        };
        observe(format!("zone {}", other.id), distance - radius);
    }
    nearest
}

// Bound the intersection of the adjacent antipad and the trace strip
// (including its round caps) by its furthest possible axial coordinate.
pub(crate) fn inside_terminal(
    start: (f64, f64),
    end: (f64, f64),
    mate: (f64, f64),
    half: f64,
    own: f64,
    other: f64,
) -> bool {
    let (x, y) = (end.0 - start.0, end.1 - start.1);
    let len = x.hypot(y);
    if len <= own + half || own <= half {
        return false;
    }
    let (u, v) = (mate.0 - start.0, mate.1 - start.1);
    let along = (u * x + v * y) / len;
    let across = (((u * y - v * x) / len).abs() - half).max(0.);
    let far = along + (other * other - across * across).max(0.).sqrt();
    far.max(0.).hypot(half) < own - 1e-6
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adjacent_antipad_must_stay_inside_the_terminal_void() {
        let inside = |mate| inside_terminal((0., 0.), (5., 0.), mate, 0.45, 3.75, 3.75);
        assert!(inside((0., 4.)));
        assert!(!inside((3., 4.)));
        assert!(!inside((4., 0.)));
        assert!(!inside_terminal(
            (0., 0.),
            (2., 0.),
            (0., 4.),
            0.45,
            3.75,
            3.75
        ));
    }
}
