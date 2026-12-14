//! Shared construction of real-copper keepouts. Native pads are borrowed;
//! browser snapshots carry the same already-resolved footprint geometry.
use crate::CopperShape;
use core_rs::{same_net, BoardDiffPairConstraint, BoardTrace, BoardVia, ClearancePolicy, DesignRulesConfig};
pub struct PadCopper<'a> {
    pub land: crate::land::Land,
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    pub side: &'a str,
    pub plated: bool,
    pub net: Option<&'a str>,
}
#[allow(clippy::too_many_arguments)]
pub fn collect<'a>(
    pads: impl Iterator<Item = PadCopper<'a>>,
    traces: &[BoardTrace],
    vias: &[BoardVia],
    pairs: &[BoardDiffPairConstraint],
    rules: &DesignRulesConfig,
    route_net: &str,
    layer: &str,
    width: f64,
    endpoint_pad_centres: &[(f64, f64)],
    layer_position: usize,
    layers: usize,
) -> Vec<(CopperShape, f64)> {
    let pads_vec: Vec<PadCopper<'a>> = pads.collect();
    let policy = if rules.net_classes.is_empty() {
        ClearancePolicy::new(rules, rules.net_class_clearances([]))
    } else {
        let nets = pads_vec
            .iter()
            .filter_map(|p| p.net)
            .chain(traces.iter().filter_map(|t| t.net_name.as_deref()))
            .chain(vias.iter().filter_map(|v| v.net_name.as_deref()))
            .chain(std::iter::once(route_net));
        ClearancePolicy::for_nets(rules, nets)
    };
    let half_width = width / 2.0;
    let is_front = layer_position == 0;
    let is_back = layer_position == layers.saturating_sub(1);
    let own = |net: Option<&str>| same_net(net, Some(route_net));
    let mut shapes = Vec::new();
    for pad in &pads_vec {
        let on_layer =
            pad.plated || (is_front && pad.side != "back") || (is_back && pad.side == "back");
        let endpoint = endpoint_pad_centres
            .iter()
            .any(|&(x, y)| (pad.cx - x).hypot(pad.cy - y) < 1e-6);
        if !on_layer || endpoint || own(pad.net) || !(pad.w > 0.0 && pad.h > 0.0) {
            continue;
        }
        // Keep the established rectangular clearance envelope for ordinary pads.
        // A triangular custom land has a deliberate copper-free side.
        let shape = CopperShape::pad(pad.land, pad.w, pad.h);
        let pad_clr = policy.track_pad(Some(route_net), pad.net, pad.plated);
        shapes.push((shape, half_width + pad_clr));
    }
    for trace in traces {
        if trace.layer != layer || own(trace.net_name.as_deref()) {
            continue;
        }
        let (spacing, _) = policy.track_track(Some(route_net), trace.net_name.as_deref(), pairs);
        let mut push = |t: &BoardTrace| shapes.push((CopperShape::Capsule {
            a: (t.x1, t.y1),
            b: (t.x2, t.y2),
            r: t.width / 2.0,
        }, half_width + spacing));
        if trace.bulge == 0. {
            push(trace);
        } else {
            trace.chords().iter().for_each(push);
        }
    }
    for via in vias {
        if own(via.net_name.as_deref()) || !via.connects_layer(layer) {
            continue;
        }
        let via_diam = via.diameter_on(layer);
        if via_diam <= 0.0 {
            continue;
        }
        let shape = CopperShape::Capsule {
            a: (via.x, via.y),
            b: (via.x, via.y),
            r: via_diam / 2.0,
        };
        let mut spacing = policy.via_track(via.net_name.as_deref(), Some(route_net));
        if let Some(hole_clr) = policy.hole_to_copper() {
            if via.drill > 0.0 {
                spacing = spacing.max(hole_clr - (via_diam - via.drill) / 2.0);
            }
        }
        shapes.push((shape, half_width + spacing));
    }
    shapes
}
