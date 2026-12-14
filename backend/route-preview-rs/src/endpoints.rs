//! Pad/copper selection and layer rules shared with the authoritative native resolver.
use serde::{Deserialize, Serialize};
pub const ANCHOR_RADIUS: f64 = 14.0;
pub const PAD_TARGET_SNAP: f64 = 2.0;

pub fn nearest_pad<'a, T: 'a>(
    pads: impl Iterator<Item = &'a T>,
    x: f64,
    y: f64,
    centre: impl Fn(&T) -> (f64, f64),
) -> Option<&'a T> {
    pads.filter_map(|pad| {
        let (cx, cy) = centre(pad);
        let distance = (cx - x).hypot(cy - y);
        (distance <= ANCHOR_RADIUS).then_some((distance, pad))
    })
    .min_by(|(left, _), (right, _)| left.total_cmp(right))
    .map(|(_, pad)| pad)
}

/// Nearest destination pad of the same net, excluding any pad located at
/// `start` itself on the active routing layer. Physical pads snap within
/// `PAD_TARGET_SNAP` of their copper boundary (`Land::point_sdf`), so open
/// space beside a small SMD pad remains free for placing intermediate bend vertices.
pub fn nearest_target_pad<'a, T: 'a>(
    pads: impl Iterator<Item = &'a T>,
    start: (f64, f64),
    x: f64,
    y: f64,
    centre: impl Fn(&T) -> (f64, f64),
    land: impl Fn(&T) -> Option<crate::land::Land>,
    supports_active_layer: impl Fn(&T) -> bool,
) -> Option<&'a T> {
    pads.filter_map(|pad| {
        let (cx, cy) = centre(pad);
        if (cx - start.0).hypot(cy - start.1) < 1e-6 && supports_active_layer(pad) {
            return None;
        }
        let center_distance = (cx - x).hypot(cy - y);
        let edge_distance = match land(pad) {
            Some(land) => land.point_sdf(x, y).max(0.0),
            None => center_distance,
        };
        (edge_distance <= PAD_TARGET_SNAP).then_some((edge_distance, center_distance, pad))
    })
    .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)))
    .map(|(_, _, pad)| pad)
}

pub fn supports_layer(side: &str, plated: bool, layer: &str) -> bool {
    match layer {
        "front_copper" => plated || side == "front",
        "back_copper" => plated || side == "back",
        _ => plated,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pad {
    pub x: f64,
    pub y: f64,
    pub side: String,
    pub plated: bool,
    /// Zero-size virtual continuation anchors cannot exempt physical keepouts.
    pub physical: bool,
    #[serde(default)]
    pub land: Option<crate::land::Land>,
}

/// Additional snap distance beyond the copper radius, in canvas units.
pub const COPPER_SNAP: f64 = 3.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trace {
    #[serde(default)]
    pub curved: bool,
    pub id: String,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub width: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Via {
    pub x: f64,
    pub y: f64,
    pub diameter: f64,
}

/// Same-net copper in stored order. Traces are limited to the active layer;
/// through vias are shared by all layers. Filtering happens once per context.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Copper {
    pub traces: Vec<Trace>,
    pub vias: Vec<Via>,
}
impl Copper {
    /// Existing native snapping algorithm: via, then endpoint, then projection.
    /// Exclude vias at the start and track interiors touching the start, but
    /// retain the opposite endpoint of such a track. Return a split ID only
    /// for projection; the server recomputes it before any actual split.
    pub fn snap(
        &self,
        start: (f64, f64),
        cursor: (f64, f64),
    ) -> Option<((f64, f64), Option<String>)> {
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6;
        let own_traces = &self.traces;
        let at_start = |trace: &Trace| {
            near((trace.x1, trace.y1), start)
                || near((trace.x2, trace.y2), start)
                || crate::geometry::point_segment_distance(
                    start.0, start.1, trace.x1, trace.y1, trace.x2, trace.y2,
                ) < 1e-6
        };
        let distance = |p: (f64, f64)| (p.0 - cursor.0).hypot(p.1 - cursor.1);
        let via = self
            .vias
            .iter()
            .filter(|via| !near((via.x, via.y), start))
            .map(|via| {
                (
                    (via.x, via.y),
                    distance((via.x, via.y)) - via.diameter / 2.0,
                )
            })
            .filter(|(_, gap)| *gap <= COPPER_SNAP)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((point, _)) = via {
            return Some((point, None));
        }
        let end = own_traces
            .iter()
            .flat_map(|trace| {
                [
                    ((trace.x1, trace.y1), trace.width),
                    ((trace.x2, trace.y2), trace.width),
                ]
            })
            .filter(|(point, _)| !near(*point, start))
            .map(|(point, width)| (point, distance(point) - width / 2.0))
            .filter(|(_, gap)| *gap <= COPPER_SNAP)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((point, _)) = end {
            return Some((point, None));
        }
        own_traces
            .iter()
            // A chord projection is not a point on the arc. Snap only to its endpoints.
            .filter(|trace| !trace.curved && !at_start(trace))
            .filter_map(|trace| {
                let (dx, dy) = (trace.x2 - trace.x1, trace.y2 - trace.y1);
                let length2 = dx * dx + dy * dy;
                if length2 <= 1e-12 {
                    return None;
                }
                let t = (((cursor.0 - trace.x1) * dx + (cursor.1 - trace.y1) * dy) / length2)
                    .clamp(0.0, 1.0);
                // Exact on horizontal and vertical tracks, so the joint shares the
                // track's coordinate instead of a rounding error of it.
                let foot = if dx == 0.0 {
                    (
                        trace.x1,
                        cursor
                            .1
                            .clamp(trace.y1.min(trace.y2), trace.y1.max(trace.y2)),
                    )
                } else if dy == 0.0 {
                    (
                        cursor
                            .0
                            .clamp(trace.x1.min(trace.x2), trace.x1.max(trace.x2)),
                        trace.y1,
                    )
                } else {
                    (trace.x1 + dx * t, trace.y1 + dy * t)
                };
                let gap = distance(foot) - trace.width / 2.0;
                (gap <= COPPER_SNAP).then(|| (foot, trace.id.clone(), gap))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(point, trace_id, _)| (point, Some(trace_id)))
    }
}
