// Auto-router submodule: nets.
// Split from mod.rs; see mod.rs for the module graph and re-exports.
// Items are moved verbatim; cross-module references resolve via
// `pub use` re-exports in the parent module.
use crate::common::footprint::*;
use crate::common::geometry::{board_outline_polygon, point_in_polygon};
use crate::ComponentFootprint;
use core_rs::Project;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub struct RouteAnchor {
    pub label: String,
    /// Pad centre (world).
    pub x: f64,
    pub y: f64,
    /// Escape point: just outside the pad along its outward axis, so the grid
    /// router starts in the open channel instead of trying to thread between
    /// fine-pitch neighbour pads. A short stub connects (x,y) -> (ex,ey).
    pub ex: f64,
    pub ey: f64,
    /// Copper layer(s) this pad connects to.
    pub layer: PadLayer,
    /// Pad size in world units (after rotation), for geometric clearance checks.
    pub pw: f64,
    pub ph: f64,
}

fn outward_escape(
    [padx, pady]: [f64; 2],
    [dx, dy]: [f64; 2],
    [pw, ph]: [f64; 2],
    margin: f64,
    outline: Option<&[[f64; 2]]>,
) -> (f64, f64) {
    let (mut ex, mut ey) = if dx.abs() >= dy.abs() {
        let dir = if dx >= 0.0 { 1.0 } else { -1.0 };
        (padx + dir * (pw / 2.0 + margin), pady)
    } else {
        let dir = if dy >= 0.0 { 1.0 } else { -1.0 };
        (padx, pady + dir * (ph / 2.0 + margin))
    };
    if let Some(outline) = outline {
        if !point_in_polygon(ex, ey, outline) {
            // On a board-edge connector row, the nominal component-outward
            // escape can point off-board. Escape the same pad inward instead;
            // otherwise A* begins beyond the board grid and reports no path.
            if dx.abs() >= dy.abs() {
                let dir = if dx >= 0.0 { -1.0 } else { 1.0 };
                ex = padx + dir * (pw / 2.0 + margin);
            } else {
                let dir = if dy >= 0.0 { -1.0 } else { 1.0 };
                ey = pady + dir * (ph / 2.0 + margin);
            }
        }
    }
    (ex, ey)
}

/// Prim's minimal spanning tree over anchors (Euclidean), returning index pairs.
pub fn mst_edges(anchors: &[RouteAnchor]) -> Vec<(usize, usize)> {
    let n = anchors.len();
    if n < 2 {
        return vec![];
    }
    let mut in_tree = vec![false; n];
    in_tree[0] = true;
    let mut edges = Vec::with_capacity(n - 1);
    for _ in 1..n {
        let mut best: Option<(usize, usize)> = None;
        let mut best_distance = f64::INFINITY;
        for i in 0..n {
            if !in_tree[i] {
                continue;
            }
            for j in 0..n {
                if in_tree[j] {
                    continue;
                }
                let distance = (anchors[i].x - anchors[j].x).hypot(anchors[i].y - anchors[j].y);
                if distance < best_distance {
                    best_distance = distance;
                    best = Some((i, j));
                }
            }
        }
        match best {
            Some((i, j)) => {
                in_tree[j] = true;
                edges.push((i, j));
            }
            None => break,
        }
    }
    edges
}

pub fn mst_edge_alternatives(anchors: &[RouteAnchor], edge: (usize, usize)) -> Vec<(usize, usize)> {
    alternatives_for_tree_edge(anchors, &mst_edges(anchors), edge)
}

pub(super) fn alternatives_for_tree_edge(
    anchors: &[RouteAnchor],
    tree: &[(usize, usize)],
    edge: (usize, usize),
) -> Vec<(usize, usize)> {
    let mut adjacency = vec![Vec::new(); anchors.len()];
    for &(a, b) in tree {
        if (a == edge.0 && b == edge.1) || (a == edge.1 && b == edge.0) {
            continue;
        }
        adjacency[a].push(b);
        adjacency[b].push(a);
    }
    let mut left = vec![false; anchors.len()];
    let mut stack = vec![edge.0];
    left[edge.0] = true;
    while let Some(node) = stack.pop() {
        for &next in &adjacency[node] {
            if !left[next] {
                left[next] = true;
                stack.push(next);
            }
        }
    }
    let mut alternatives = Vec::new();
    for a in 0..anchors.len() {
        for b in 0..anchors.len() {
            if !left[a] || left[b] || (a == edge.0 && b == edge.1) {
                continue;
            }
            alternatives.push((a, b));
        }
    }
    alternatives.sort_by(|&(a1, b1), &(a2, b2)| {
        let distance =
            |a: usize, b: usize| (anchors[a].x - anchors[b].x).hypot(anchors[a].y - anchors[b].y);
        distance(a1, b1).total_cmp(&distance(a2, b2))
    });
    alternatives.truncate(8);
    alternatives
}

/// A net's routable pad anchors, gathered before any board mutation.
pub struct NetRoute {
    pub name: String,
    pub width: f64,
    pub anchors: Vec<RouteAnchor>,
}

/// Classify the local rail name. KiCad can qualify it with a sheet path.
pub(super) fn is_power_net(name: &str) -> bool {
    let leaf = name.rsplit('/').next().unwrap_or(name).trim();
    let upper = leaf.to_ascii_uppercase();
    let voltage = upper.strip_prefix(['+', '-']).unwrap_or(&upper);
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    // Both 1V8 and 1.8V occur on imported boards. Require a complete
    // voltage label so 3V3_EN and 5V_SENSE keep their signal widths.
    if let Some((whole, fraction)) = voltage.split_once('V') {
        if digits(whole) && (fraction.is_empty() || digits(fraction)) {
            return true;
        }
        if fraction.is_empty()
            && whole
                .split_once('.')
                .is_some_and(|(a, b)| digits(a) && digits(b))
        {
            return true;
        }
    }
    let n: String = upper
        .chars()
        .filter(|c| !matches!(c, '+' | '-' | '_' | ' '))
        .collect();
    matches!(
        n.as_str(),
        "GND"
            | "VDD"
            | "VCC"
            | "VSS"
            | "VEE"
            | "3V3"
            | "5V"
            | "12V"
            | "VBAT"
            | "PWR"
            | "POWER"
            | "VPWR"
    ) || n.starts_with("VIN")
        || n.starts_with("VOUT")
        || n.ends_with("PWR")
}

/// Per-net and imported net-class defaults take precedence over the router's
/// preferred width. The fabrication minimum applies to every new segment.
pub(super) fn preferred_trace_width(project: &Project, net: &str, fallback: f64) -> f64 {
    let rules = &project.design_rules;
    project
        .board
        .net_settings
        .iter()
        .find(|setting| setting.net_name == net)
        .and_then(|setting| setting.trace_width)
        .filter(|width| *width > 0.0)
        .or_else(|| rules.net_class_value(Some(net), |class| class.track_width))
        .unwrap_or(fallback)
        .max(rules.min_track_width)
}

/// Resolve every placed part's pads to world coordinates and net tags.
/// Shared by both routing modes.
pub fn collect_net_routes(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    net_filter: Option<&BTreeSet<String>>,
) -> (Vec<NetRoute>, Vec<String>, Vec<String>) {
    let mut skipped_parts: Vec<String> = Vec::new();
    for part in &project.board.parts {
        if resolve_part_geometry(&part.footprint_ref, library).is_none() {
            skipped_parts.push(format!("{} ({})", part.refdes, part.footprint_ref));
        }
    }

    let board_pads = resolve_board_pads(project, library);
    let outline = board_outline_polygon(&project.board);
    let mut pads_by_net = BTreeMap::<String, Vec<&BoardPad>>::new();
    for pad in &board_pads {
        if let Some(net) = &pad.net {
            pads_by_net.entry(net.clone()).or_default().push(pad);
        }
    }
    let resolved_pin_keys = board_pads
        .iter()
        .filter_map(|pad| {
            pad.component_path
                .as_ref()
                .map(|path| format!("{}:{}", path, pad.pin.trim()))
        })
        .collect::<BTreeSet<_>>();
    let unresolved_pins = resolve_schematic_pin_nets(project)
        .into_iter()
        .filter(|(_, net)| {
            net_filter
                .map(|filter| filter.contains(net))
                .unwrap_or(true)
        })
        .filter_map(|(pin, _)| {
            (!resolved_pin_keys.contains(&pin)).then(|| format!("{} (no resolved board pad)", pin))
        })
        .collect();
    let mut routes: Vec<NetRoute> = Vec::new();

    for (net_name, pads) in pads_by_net {
        if let Some(filter) = net_filter {
            if !filter.contains(&net_name) {
                continue;
            }
        }

        // Nets carried by a copper pour (a plane) are connected through that
        // plane, not by point-to-point tracks. Routing them as tracks would
        // run over the plane and cross other nets, so skip them here. An
        // explicit net_filter overrides this (the caller asked for it).
        // HDI connects physical islands after refill, including planes.
        if project.design_rules.hdi_steps.is_none()
            && net_filter.is_none()
            && project
                .board
                .zones
                .iter()
                .any(|zone| zone.net_name == net_name)
        {
            continue;
        }

        let mut anchors: Vec<RouteAnchor> = Vec::new();
        for pad in pads {
            let padx = pad.cx;
            let pady = pad.cy;
            // Escape outward from the part centre along the pad's dominant axis,
            // clearing the pad's own extent plus a margin.
            let (pw, ph) = (pad.w, pad.h);
            let dx = padx - pad.part_cx;
            let dy = pady - pad.part_cy;
            // Escape clear of the widest-trace pad halo used by the router grid.
            let margin = 8.0;
            let (ex, ey) =
                outward_escape([padx, pady], [dx, dy], [pw, ph], margin, outline.as_deref());
            let pad_layer = if pad.plated {
                PadLayer::Both
            } else if pad.side == "back" {
                PadLayer::Back
            } else {
                PadLayer::Front
            };
            anchors.push(RouteAnchor {
                label: format!(
                    "{}:{}",
                    pad.component_path.as_deref().unwrap_or(&pad.component_id),
                    pad.pin
                ),
                x: padx,
                y: pady,
                ex,
                ey,
                layer: pad_layer,
                pw,
                ph,
            });
        }

        if anchors.len() < 2 {
            continue;
        }

        let default_width = if is_power_net(&net_name) { 2.4 } else { 1.6 };
        let width = preferred_trace_width(project, &net_name, default_width);

        routes.push(NetRoute {
            name: net_name,
            width,
            anchors,
        });
    }

    (routes, unresolved_pins, skipped_parts)
}

#[cfg(test)]
mod tests {
    use super::outward_escape;

    #[test]
    fn qualified_voltage_rails_use_the_power_width_only_for_the_complete_label() {
        for name in ["/3V3", "/Power/+3.3V", "/core/1v8", "-2.5V", "/PSU/GND"] {
            assert!(super::is_power_net(name), "{name}");
        }
        for name in [
            "/3V3/EN",
            "/Power/3V3_EN",
            "/5V_SENSE",
            "/IO/12",
            "V1.8_MUX",
        ] {
            assert!(!super::is_power_net(name), "{name}");
        }
    }

    #[test]
    fn width_respects_manufacturing_minimum_and_net_preferences() {
        let mut project = core_rs::Project::default();
        project.design_rules.min_track_width = 2.02;
        let width = |p: &core_rs::Project| super::preferred_trace_width(p, "CLK", 1.6);
        assert_eq!(width(&project), 2.02);
        project.design_rules.net_classes.push(core_rs::NetClass {
            name: "Default".into(),
            track_width: Some(3.0),
            ..Default::default()
        });
        assert_eq!(width(&project), 3.0);
        project.board.net_settings.push(core_rs::BoardNetSetting {
            net_name: "CLK".into(),
            trace_width: Some(2.5),
            via_diameter: None,
            via_drill: None,
        });
        assert_eq!(width(&project), 2.5);
        project.board.net_settings[0].trace_width = Some(1.2);
        assert_eq!(width(&project), 2.02);
    }

    #[test]
    fn fine_pitch_escape_reverses_inward_when_outward_point_is_off_board() {
        let outline = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        // A wide pad near the right edge would put its standard 8-unit escape
        // outside the board. The inward alternative remains in the legal area.
        assert_eq!(
            outward_escape([92.0, 50.0], [30.0, 0.0], [8.0, 2.0], 8.0, Some(&outline)),
            (80.0, 50.0)
        );
    }

    #[test]
    fn fine_pitch_escape_keeps_component_outward_direction_when_it_fits() {
        let outline = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        assert_eq!(
            outward_escape([50.0, 50.0], [20.0, 0.0], [8.0, 2.0], 8.0, Some(&outline)),
            (62.0, 50.0)
        );
    }
}
