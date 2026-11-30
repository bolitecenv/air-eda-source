//! Shared construction of real-copper keepouts. Native pads are borrowed;
//! browser snapshots carry the same already-resolved footprint geometry.
use crate::CopperShape;
use core_rs::{BoardDiffPairConstraint, BoardTrace, BoardVia, DesignRulesConfig};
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
    let half_width = width / 2.0;
    let is_front = layer_position == 0;
    let is_back = layer_position == layers.saturating_sub(1);
    let own = |net: Option<&str>| net == Some(route_net);
    let mut shapes = Vec::new();
    for pad in pads {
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
        shapes.push((shape, half_width + rules.pad_track_clearance(pad.plated)));
    }
    // A differential pair's partner is held at the pair's own edge-to-edge
    // spacing, which is what DRC checks pair members against.
    let partner_spacing = |net: Option<&str>| {
        let net = net?;
        pairs.iter().find_map(|pair| {
            let partners = (pair.plus_net == route_net && pair.minus_net == net)
                || (pair.minus_net == route_net && pair.plus_net == net);
            partners.then_some(pair.spacing)
        })
    };
    for trace in traces {
        if trace.layer != layer || own(trace.net_name.as_deref()) {
            continue;
        }
        let shape = CopperShape::Capsule {
            a: (trace.x1, trace.y1),
            b: (trace.x2, trace.y2),
            r: trace.width / 2.0,
        };
        let spacing = partner_spacing(trace.net_name.as_deref()).unwrap_or(rules.min_clearance);
        shapes.push((shape, half_width + spacing));
    }
    for via in vias {
        if own(via.net_name.as_deref()) {
            continue;
        }
        let shape = CopperShape::Capsule {
            a: (via.x, via.y),
            b: (via.x, via.y),
            r: via.diameter / 2.0,
        };
        shapes.push((shape, half_width + rules.min_via_track_clearance));
    }
    shapes
}
