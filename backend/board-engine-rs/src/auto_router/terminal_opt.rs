//! Reconsider complete two-terminal nets from physical pads, without fixing old
//! vias or escape points. Bounded single-layer candidates complement grid A*;
//! they are not a global optimum claim or a substitute for board preview.
use super::cleanup::{routing_issue_fingerprints, shortcuts};
use crate::common::{connectivity::board_connectivity, footprint::*, geometry::*};
use crate::ComponentFootprint;
use core_rs::{BoardTrace, Project};
use std::collections::{BTreeSet, HashMap};

const EPS: f64 = 1e-6;
fn on_layer(p: &BoardPad, layer: &str) -> bool {
    p.plated
        || (p.side == "front" && layer == "front_copper")
        || (p.side == "back" && layer == "back_copper")
}

fn wirelength(traces: &[BoardTrace]) -> f64 {
    traces
        .iter()
        .map(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1))
        .sum()
}

/// Only copper explicitly owned by the current routing request may be replaced.
/// Every live pad is counted; incomplete nets and electrical constraints are
/// excluded. A whole-board refill/connectivity and uncapped DRC gate is mandatory.
pub fn optimize_terminals(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
    eligible_traces: &BTreeSet<String>,
    eligible_vias: &BTreeSet<String>,
    length_nets: &BTreeSet<String>,
) {
    if project
        .board
        .parts
        .iter()
        .any(|p| resolve_part_geometry(&p.footprint_ref, library).is_none())
    {
        return;
    }
    let pads = resolve_board_pads(project, library);
    let nets: BTreeSet<_> = project
        .board
        .traces
        .iter()
        .filter(|t| eligible_traces.contains(&t.id))
        .filter_map(|t| t.net_name.clone())
        .collect();
    let outline = board_outline_polygon(&project.board);
    let graphics = crate::common::copper_graphics::resolved(project, library);
    let mut used: BTreeSet<_> = project
        .board
        .traces
        .iter()
        .map(|t| t.id.clone())
        .chain(project.board.vias.iter().map(|v| v.id.clone()))
        .chain(project.board.parts.iter().map(|p| p.id.clone()))
        .chain(project.board.zones.iter().map(|z| z.id.clone()))
        .chain(project.board.copper_graphics.iter().map(|g| g.id.clone()))
        .collect();
    let mut serial = 0;
    for net in nets {
        if length_nets.contains(&net)
            || project
                .board
                .diff_pair_constraints
                .iter()
                .any(|p| p.plus_net == net || p.minus_net == net)
            || project
                .board
                .power_paths
                .iter()
                .any(|p| p.nets.contains(&net))
            || project.board.zones.iter().any(|z| z.net_name == net)
            || graphics.iter().any(|t| t.net_name.as_ref() == Some(&net))
        {
            continue;
        }
        let terminals: Vec<_> = pads
            .iter()
            .filter(|p| p.net.as_ref() == Some(&net))
            .collect();
        if terminals.len() != 2 {
            continue;
        }
        let old: Vec<_> = project
            .board
            .traces
            .iter()
            .filter(|t| t.net_name.as_ref() == Some(&net))
            .cloned()
            .collect();
        let vias: Vec<_> = project
            .board
            .vias
            .iter()
            .filter(|v| v.net_name.as_ref() == Some(&net))
            .collect();
        if old.is_empty()
            || old.iter().any(|t| {
                !eligible_traces.contains(&t.id)
                    || t.id.starts_with("lt-")
                    || t.id.starts_with("lm-")
            })
            || vias.iter().any(|v| !eligible_vias.contains(&v.id))
        {
            continue;
        }
        let width = old[0].width;
        // Preserve deliberate neck-down/current-carrying widths, rather than
        // guessing which width or escape should replace a mixed-width route.
        if !width.is_finite() || width <= 0.0 || old.iter().any(|t| t.width != width) {
            continue;
        }
        let before = board_connectivity(project, library);
        if !before
            .nets
            .iter()
            .any(|n| n.net_name == net && n.required_segments == 1 && n.connected_segments == 1)
        {
            continue;
        }
        let old_length = wirelength(&old);
        let a = (terminals[0].cx, terminals[0].cy);
        let b = (terminals[1].cx, terminals[1].cy);
        let mut options = vec![];
        for layer in super::copper_layers(project.board.layer_count) {
            if !terminals.iter().all(|p| on_layer(p, &layer)) {
                continue;
            }
            for path in shortcuts(a, b) {
                let traces: Vec<_> = path
                    .windows(2)
                    .map(|w| BoardTrace {
                        id: String::new(),
                        net_name: Some(net.clone()),
                        layer: layer.clone(),
                        width,
                        x1: w[0].0,
                        y1: w[0].1,
                        x2: w[1].0,
                        y2: w[1].1,
                    })
                    .collect();
                let len = wirelength(&traces);
                if traces.len() > old.len()
                    || len > old_length + EPS
                    || (len >= old_length - EPS && vias.is_empty() && traces.len() >= old.len())
                {
                    continue;
                }
                let r = &project.design_rules;
                if traces.iter().any(|t| {
                    let (a, b) = ((t.x1, t.y1), (t.x2, t.y2));
                    (b.0 - a.0).hypot(b.1 - a.1) < 3.0 - EPS
                        || pads.iter().any(|p| {
                            p.net.as_ref() != Some(&net)
                                && on_layer(p, &layer)
                                && p.land().line_gap([a.0, a.1], [b.0, b.1], width)
                                    < r.min_clearance - EPS
                        })
                        || project.board.traces.iter().chain(graphics.iter()).any(|u| {
                            u.net_name.as_ref() != Some(&net)
                                && u.layer == layer
                                && segment_segment_distance(a, b, (u.x1, u.y1), (u.x2, u.y2))
                                    < (width + u.width) / 2.0 + r.min_clearance - EPS
                        })
                        || project.board.vias.iter().any(|v| {
                            v.net_name.as_ref() != Some(&net)
                                && point_segment_distance(v.x, v.y, a.0, a.1, b.0, b.1)
                                    < (width + v.diameter) / 2.0 + r.min_via_track_clearance - EPS
                        })
                        || outline.as_ref().is_some_and(|o| {
                            !point_in_polygon(a.0, a.1, o)
                                || !point_in_polygon(b.0, b.1, o)
                                || segment_polygon_boundary_distance(a, b, o)
                                    < width / 2.0 + r.min_edge_clearance - EPS
                        })
                }) {
                    continue;
                }
                options.push(traces);
            }
        }
        options.sort_by(|a, b| {
            wirelength(a)
                .total_cmp(&wirelength(b))
                .then(a.len().cmp(&b.len()))
        });
        if options.is_empty() {
            continue;
        }
        let baseline = routing_issue_fingerprints(project, library);
        let baseline_quality: BTreeSet<_> =
            crate::common::routing_quality::issues(project, library)
                .iter()
                .map(|i| serde_json::to_string(i).unwrap())
                .collect();
        for mut traces in options {
            for t in &mut traces {
                loop {
                    serial += 1;
                    t.id = format!("ar-terminal-{serial}");
                    if used.insert(t.id.clone()) {
                        break;
                    }
                }
            }
            let mut candidate = project.clone();
            candidate
                .board
                .traces
                .retain(|t| t.net_name.as_ref() != Some(&net));
            candidate
                .board
                .vias
                .retain(|v| v.net_name.as_ref() != Some(&net));
            candidate.board.traces.extend(traces);
            let after = board_connectivity(&candidate, library);
            if before.nets.iter().any(|n| {
                !after.nets.iter().any(|m| {
                    m.net_name == n.net_name
                        && m.required_segments == n.required_segments
                        && m.connected_segments >= n.connected_segments
                })
            }) {
                continue;
            }
            if !routing_issue_fingerprints(&candidate, library).is_subset(&baseline) {
                continue;
            }
            if crate::common::routing_quality::issues(&candidate, library)
                .iter()
                .any(|i| !baseline_quality.contains(&serde_json::to_string(i).unwrap()))
            {
                continue;
            }
            *project = candidate;
            break;
        }
    }
}
