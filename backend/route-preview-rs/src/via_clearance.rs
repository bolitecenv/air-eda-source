//! Single-source-of-truth single-via copper & edge clearance checks.
//! Shared across board DRC/DFM (`board-engine-rs`), backend enforcement (`api-rs`),
//! and browser WASM live via-placement preview (`route-preview-rs`).

use crate::geometry::{point_in_polygon, point_polygon_boundary_distance, point_segment_distance};
use crate::land::Land;
use serde::{Deserialize, Serialize};

pub const VIA_CLEARANCE_EPSILON: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViaViolationKind {
    PadShort,
    PadClearance,
    SameNetPadSlit,
    TrackShort,
    TrackClearance,
    ViaShort,
    ViaClearance,
    ViaHoleClearance,
    HoleCopperClearance,
    OutsideOutline,
    EdgeClearance,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViaClearanceViolation {
    pub kind: ViaViolationKind,
    /// Signed copper-to-copper / copper-to-edge gap in canvas units (10 = 1 mm).
    pub gap: f64,
    /// Required minimum clearance in canvas units.
    pub required: f64,
    /// Optional human-readable offending object label (e.g. "R8.1" or net name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

impl ViaClearanceViolation {
    pub fn is_overlap(&self) -> bool {
        self.gap <= 0.0 || matches!(self.kind, ViaViolationKind::OutsideOutline)
    }

    pub fn format_message(&self) -> String {
        let gap_mm = self.gap / 10.0;
        let req_mm = self.required / 10.0;
        let target = self
            .target
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| format!(" ({s})"))
            .unwrap_or_default();
        match self.kind {
            ViaViolationKind::PadShort => {
                format!("Via overlaps pad{target}")
            }
            ViaViolationKind::PadClearance => {
                format!(
                    "Via-to-pad clearance is {gap_mm:.3} mm (requires >= {req_mm:.3} mm){target}"
                )
            }
            ViaViolationKind::SameNetPadSlit => {
                format!(
                    "Via-to-pad neck/slit is {gap_mm:.3} mm (requires >= {req_mm:.3} mm){target}"
                )
            }
            ViaViolationKind::TrackShort => {
                format!("Via overlaps trace{target}")
            }
            ViaViolationKind::TrackClearance => {
                format!(
                    "Via-to-track clearance is {gap_mm:.3} mm (requires >= {req_mm:.3} mm){target}"
                )
            }
            ViaViolationKind::ViaShort => {
                format!("Via overlaps existing via{target}")
            }
            ViaViolationKind::ViaClearance => {
                format!(
                    "Via-to-via clearance is {gap_mm:.3} mm (requires >= {req_mm:.3} mm){target}"
                )
            }
            ViaViolationKind::ViaHoleClearance => {
                format!(
                    "Via drill-to-drill spacing is {gap_mm:.3} mm (requires >= {req_mm:.3} mm){target}"
                )
            }
            ViaViolationKind::HoleCopperClearance => {
                format!(
                    "Via drill-to-copper spacing is {gap_mm:.3} mm (requires >= {req_mm:.3} mm){target}"
                )
            }
            ViaViolationKind::OutsideOutline => {
                "Via is outside the board outline".to_string()
            }
            ViaViolationKind::EdgeClearance => {
                format!(
                    "Via-to-edge clearance is {gap_mm:.3} mm (requires >= {req_mm:.3} mm)"
                )
            }
        }
    }
}

/// Signed gap between a via circle and a pad land (negative even when the via center lies deep inside).
pub fn via_pad_signed_gap(vx: f64, vy: f64, via_diameter: f64, pad: &Land) -> f64 {
    pad.point_sdf(vx, vy) - via_diameter / 2.0
}

/// External center gap between a via circle and a pad land, matching `measurements::land_round().external_center_gap()`.
pub fn via_pad_external_gap(vx: f64, vy: f64, via_diameter: f64, pad: &Land) -> f64 {
    pad.point_sdf(vx, vy).max(0.0) - via_diameter / 2.0
}

/// Pure single-via vs pad clearance check.
pub fn check_via_vs_pad(
    vx: f64,
    vy: f64,
    via_diameter: f64,
    pad: &Land,
    min_clearance: f64,
    same_net: bool,
    epsilon: f64,
) -> Option<(ViaViolationKind, f64)> {
    if same_net {
        let gap = via_pad_signed_gap(vx, vy, via_diameter, pad);
        if gap > epsilon && gap < min_clearance - epsilon {
            Some((ViaViolationKind::SameNetPadSlit, gap))
        } else {
            None
        }
    } else {
        let gap = via_pad_external_gap(vx, vy, via_diameter, pad);
        if gap <= 0.0 {
            Some((ViaViolationKind::PadShort, gap))
        } else if gap < min_clearance - epsilon {
            Some((ViaViolationKind::PadClearance, gap))
        } else {
            None
        }
    }
}

/// Copper-to-copper gap between a via barrel/pad and a track segment.
pub fn via_track_gap(
    [vx, vy]: [f64; 2],
    via_diameter: f64,
    [[x1, y1], [x2, y2]]: [[f64; 2]; 2],
    width: f64,
) -> f64 {
    point_segment_distance(vx, vy, x1, y1, x2, y2) - width / 2.0 - via_diameter / 2.0
}

/// Pure single-via vs track clearance check.
pub fn check_via_vs_track(
    [vx, vy]: [f64; 2],
    via_diameter: f64,
    [[x1, y1], [x2, y2]]: [[f64; 2]; 2],
    width: f64,
    min_clearance: f64,
    same_net: bool,
    epsilon: f64,
) -> Option<(ViaViolationKind, f64)> {
    if same_net {
        return None;
    }
    let gap = via_track_gap([vx, vy], via_diameter, [[x1, y1], [x2, y2]], width);
    if gap <= 0.0 {
        Some((ViaViolationKind::TrackShort, gap))
    } else if gap < min_clearance - epsilon {
        Some((ViaViolationKind::TrackClearance, gap))
    } else {
        None
    }
}

/// Copper-to-copper gap between two circular via lands.
pub fn via_via_gap(vx1: f64, vy1: f64, d1: f64, vx2: f64, vy2: f64, d2: f64) -> f64 {
    (vx1 - vx2).hypot(vy1 - vy2) - d1 / 2.0 - d2 / 2.0
}

/// Pure single-via vs via clearance check.
pub fn check_via_vs_via(
    [vx1, vy1]: [f64; 2],
    d1: f64,
    [vx2, vy2]: [f64; 2],
    d2: f64,
    min_clearance: f64,
    epsilon: f64,
) -> Option<(ViaViolationKind, f64)> {
    let gap = via_via_gap(vx1, vy1, d1, vx2, vy2, d2);
    if gap <= 0.0 {
        Some((ViaViolationKind::ViaShort, gap))
    } else if gap + epsilon < min_clearance {
        Some((ViaViolationKind::ViaClearance, gap))
    } else {
        None
    }
}

/// Edge-to-edge gap between two drilled holes.
pub fn via_drill_gap(
    vx1: f64,
    vy1: f64,
    drill1: f64,
    vx2: f64,
    vy2: f64,
    drill2: f64,
) -> f64 {
    (vx1 - vx2).hypot(vy1 - vy2) - (drill1 + drill2) / 2.0
}

/// Drilled hole-to-hole clearance check (applies regardless of net whenever spans drill through the same dielectric).
pub fn check_via_vs_via_drill(
    [vx1, vy1]: [f64; 2],
    drill1: f64,
    [vx2, vy2]: [f64; 2],
    drill2: f64,
    min_hole_clearance: f64,
    epsilon: f64,
) -> Option<(ViaViolationKind, f64)> {
    let gap = via_drill_gap(vx1, vy1, drill1, vx2, vy2, drill2);
    if gap + epsilon < min_hole_clearance {
        Some((ViaViolationKind::ViaHoleClearance, gap))
    } else {
        None
    }
}

/// Drilled hole edge to pad copper clearance check.
pub fn check_hole_vs_pad(
    vx: f64,
    vy: f64,
    drill: f64,
    pad: &Land,
    min_hole_clearance: f64,
    epsilon: f64,
) -> Option<(ViaViolationKind, f64)> {
    let gap = pad.point_sdf(vx, vy) - drill / 2.0;
    if gap + epsilon < min_hole_clearance {
        Some((ViaViolationKind::HoleCopperClearance, gap))
    } else {
        None
    }
}

/// Drilled hole edge to track copper clearance check.
pub fn check_hole_vs_track(
    [vx, vy]: [f64; 2],
    drill: f64,
    [[x1, y1], [x2, y2]]: [[f64; 2]; 2],
    width: f64,
    min_hole_clearance: f64,
    epsilon: f64,
) -> Option<(ViaViolationKind, f64)> {
    let gap = point_segment_distance(vx, vy, x1, y1, x2, y2) - width / 2.0 - drill / 2.0;
    if gap + epsilon < min_hole_clearance {
        Some((ViaViolationKind::HoleCopperClearance, gap))
    } else {
        None
    }
}

/// Drilled hole edge to foreign via land clearance check.
pub fn check_hole_vs_via_land(
    [vx, vy]: [f64; 2],
    drill: f64,
    [ox, oy]: [f64; 2],
    other_diameter: f64,
    min_hole_clearance: f64,
    epsilon: f64,
) -> Option<(ViaViolationKind, f64)> {
    let gap = (vx - ox).hypot(vy - oy) - drill / 2.0 - other_diameter / 2.0;
    if gap + epsilon < min_hole_clearance {
        Some((ViaViolationKind::HoleCopperClearance, gap))
    } else {
        None
    }
}

/// Pure single-via vs board outline clearance check.
pub fn check_via_vs_outline(
    vx: f64,
    vy: f64,
    via_diameter: f64,
    outline: &[[f64; 2]],
    min_edge_clearance: f64,
    epsilon: f64,
) -> Option<(ViaViolationKind, f64)> {
    if outline.len() < 3 {
        return None;
    }
    let gap = point_polygon_boundary_distance(vx, vy, outline) - via_diameter / 2.0;
    if !point_in_polygon(vx, vy, outline) || gap <= 0.0 {
        Some((ViaViolationKind::OutsideOutline, gap))
    } else if gap < min_edge_clearance - epsilon {
        Some((ViaViolationKind::EdgeClearance, gap))
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViaCheckPad {
    pub land: Land,
    pub same_net: bool,
    pub plated: bool,
    /// `"front"`, `"back"`, or `"both"`.
    pub side: String,
    pub clearance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViaCheckTrace {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub width: f64,
    pub layer_index: usize,
    pub clearance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViaCheckVia {
    pub x: f64,
    pub y: f64,
    pub diameter: f64,
    #[serde(default)]
    pub drill: f64,
    pub same_net: bool,
    pub min_layer: usize,
    pub max_layer: usize,
    pub clearance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Compact obstacle set attached to routing `Snapshot` for instant browser WASM
/// and native backend single-via clearance verification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViaClearanceScene {
    pub via_diameter: f64,
    #[serde(default)]
    pub via_drill: f64,
    pub layer_count: usize,
    pub min_layer: usize,
    pub max_layer: usize,
    pub edge_clearance: f64,
    #[serde(default)]
    pub min_via_hole_clearance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_net_hole_clearance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_hole_clearance: Option<f64>,
    #[serde(default)]
    pub pads: Vec<ViaCheckPad>,
    #[serde(default)]
    pub traces: Vec<ViaCheckTrace>,
    #[serde(default)]
    pub vias: Vec<ViaCheckVia>,
}

impl ViaClearanceScene {
    fn layer_in_span(layer_idx: usize, span: (usize, usize)) -> bool {
        layer_idx >= span.0 && layer_idx <= span.1
    }

    fn spans_overlap(a: (usize, usize), b: (usize, usize)) -> bool {
        a.0 <= b.1 && b.0 <= a.1
    }

    fn pad_meets_span(pad: &ViaCheckPad, span: (usize, usize), layer_count: usize) -> bool {
        if pad.plated {
            return true;
        }
        let front = span.0 == 0;
        let back = span.1 >= layer_count.saturating_sub(1);
        match pad.side.as_str() {
            "front" => front,
            "back" => back,
            _ => front || back,
        }
    }

    fn record_worst(
        best: &mut Option<ViaClearanceViolation>,
        candidate: ViaClearanceViolation,
    ) {
        let replace = match best {
            None => true,
            Some(prev) => {
                match (candidate.is_overlap(), prev.is_overlap()) {
                    (true, false) => true,
                    (false, true) => false,
                    (true, true) => candidate.gap < prev.gap,
                    (false, false) => (candidate.required - candidate.gap) > (prev.required - prev.gap),
                }
            }
        };
        if replace {
            *best = Some(candidate);
        }
    }

    /// Check candidate via with scene's default diameter, drill & span.
    pub fn check(
        &self,
        vx: f64,
        vy: f64,
        outline: Option<&[[f64; 2]]>,
    ) -> Option<ViaClearanceViolation> {
        self.check_with_spec_and_drill(
            [vx, vy],
            self.via_diameter,
            self.via_drill,
            (self.min_layer, self.max_layer),
            self.layer_count,
            outline,
        )
    }

    /// Check candidate via with explicit diameter & layer span (uses scene's default `via_drill`).
    pub fn check_with_spec(
        &self,
        vx: f64,
        vy: f64,
        via_diameter: f64,
        span: (usize, usize),
        layer_count: usize,
        outline: Option<&[[f64; 2]]>,
    ) -> Option<ViaClearanceViolation> {
        self.check_with_spec_and_drill(
            [vx, vy],
            via_diameter,
            self.via_drill,
            span,
            layer_count,
            outline,
        )
    }

    /// Check candidate via with explicit diameter, drill & layer span.
    pub fn check_with_spec_and_drill(
        &self,
        [vx, vy]: [f64; 2],
        via_diameter: f64,
        via_drill: f64,
        span: (usize, usize),
        layer_count: usize,
        outline: Option<&[[f64; 2]]>,
    ) -> Option<ViaClearanceViolation> {
        if !vx.is_finite() || !vy.is_finite() || via_diameter <= 0.0 {
            return None;
        }
        let mut best: Option<ViaClearanceViolation> = None;

        if let Some(poly) = outline {
            if let Some((kind, gap)) = check_via_vs_outline(
                vx,
                vy,
                via_diameter,
                poly,
                self.edge_clearance,
                VIA_CLEARANCE_EPSILON,
            ) {
                Self::record_worst(
                    &mut best,
                    ViaClearanceViolation {
                        kind,
                        gap,
                        required: self.edge_clearance,
                        target: None,
                    },
                );
            }
        }

        for pad in &self.pads {
            if !Self::pad_meets_span(pad, span, layer_count) {
                continue;
            }
            if let Some((kind, gap)) = check_via_vs_pad(
                vx,
                vy,
                via_diameter,
                &pad.land,
                pad.clearance,
                pad.same_net,
                VIA_CLEARANCE_EPSILON,
            ) {
                Self::record_worst(
                    &mut best,
                    ViaClearanceViolation {
                        kind,
                        gap,
                        required: pad.clearance,
                        target: pad.label.clone(),
                    },
                );
            }
            if !pad.same_net {
                if let Some(hole_clr) = self.min_hole_clearance.filter(|_| via_drill > 0.0) {
                    if let Some((kind, gap)) = check_hole_vs_pad(
                        vx,
                        vy,
                        via_drill,
                        &pad.land,
                        hole_clr,
                        VIA_CLEARANCE_EPSILON,
                    ) {
                        Self::record_worst(
                            &mut best,
                            ViaClearanceViolation {
                                kind,
                                gap,
                                required: hole_clr,
                                target: pad.label.clone(),
                            },
                        );
                    }
                }
            }
        }

        for trace in &self.traces {
            if !Self::layer_in_span(trace.layer_index, span) {
                continue;
            }
            if let Some((kind, gap)) = check_via_vs_track(
                [vx, vy],
                via_diameter,
                [[trace.x1, trace.y1], [trace.x2, trace.y2]],
                trace.width,
                trace.clearance,
                false,
                VIA_CLEARANCE_EPSILON,
            ) {
                Self::record_worst(
                    &mut best,
                    ViaClearanceViolation {
                        kind,
                        gap,
                        required: trace.clearance,
                        target: trace.label.clone(),
                    },
                );
            }
            if let Some(hole_clr) = self.min_hole_clearance.filter(|_| via_drill > 0.0) {
                if let Some((kind, gap)) = check_hole_vs_track(
                    [vx, vy],
                    via_drill,
                    [[trace.x1, trace.y1], [trace.x2, trace.y2]],
                    trace.width,
                    hole_clr,
                    VIA_CLEARANCE_EPSILON,
                ) {
                    Self::record_worst(
                        &mut best,
                        ViaClearanceViolation {
                            kind,
                            gap,
                            required: hole_clr,
                            target: trace.label.clone(),
                        },
                    );
                }
            }
        }

        for via in &self.vias {
            if !Self::spans_overlap(span, (via.min_layer, via.max_layer)) {
                continue;
            }
            // Coincident same-net via reuses the existing barrel rather than colliding.
            if via.same_net && (vx - via.x).hypot(vy - via.y) <= 1e-4 {
                continue;
            }
            let hole_gap = if via.same_net {
                self.same_net_hole_clearance
                    .unwrap_or(self.min_via_hole_clearance)
            } else {
                self.min_via_hole_clearance
            };
            let drill_overlaps = span.0 < via.max_layer && via.min_layer < span.1;
            if !(via.same_net && !drill_overlaps) {
                if let Some((kind, gap)) = check_via_vs_via(
                    [vx, vy],
                    via_diameter,
                    [via.x, via.y],
                    via.diameter,
                    via.clearance,
                    VIA_CLEARANCE_EPSILON,
                ) {
                    Self::record_worst(
                        &mut best,
                        ViaClearanceViolation {
                            kind,
                            gap,
                            required: via.clearance,
                            target: via.label.clone(),
                        },
                    );
                }
            }
            if drill_overlaps && via_drill > 0.0 && via.drill > 0.0 && hole_gap > 0.0 {
                if let Some((kind, gap)) = check_via_vs_via_drill(
                    [vx, vy],
                    via_drill,
                    [via.x, via.y],
                    via.drill,
                    hole_gap,
                    VIA_CLEARANCE_EPSILON,
                ) {
                    Self::record_worst(
                        &mut best,
                        ViaClearanceViolation {
                            kind,
                            gap,
                            required: hole_gap,
                            target: via.label.clone(),
                        },
                    );
                }
            }
            if !via.same_net {
                if let Some(hole_clr) = self.min_hole_clearance.filter(|_| via_drill > 0.0) {
                    if let Some((kind, gap)) = check_hole_vs_via_land(
                        [vx, vy],
                        via_drill,
                        [via.x, via.y],
                        via.diameter,
                        hole_clr,
                        VIA_CLEARANCE_EPSILON,
                    ) {
                        Self::record_worst(
                            &mut best,
                            ViaClearanceViolation {
                                kind,
                                gap,
                                required: hole_clr,
                                target: via.label.clone(),
                            },
                        );
                    }
                }
            }
        }

        best
    }

    /// Fast early-exit clearance check using the scene's default via spec.
    pub fn is_clear(&self, vx: f64, vy: f64, outline: Option<&[[f64; 2]]>) -> bool {
        self.is_clear_with_margin(vx, vy, outline, 0.0)
    }

    /// Early-exit clearance check inflating all required clearances by `margin`.
    /// Passing `margin == 0.0` agrees with `self.check(vx, vy, outline).is_none()`,
    /// while a positive `margin` (e.g. `0.02` canvas units) safely absorbs JSON
    /// rounding when clamping interactive via positions to clearance boundaries.
    pub fn is_clear_with_margin(
        &self,
        vx: f64,
        vy: f64,
        outline: Option<&[[f64; 2]]>,
        margin: f64,
    ) -> bool {
        if !vx.is_finite() || !vy.is_finite() || self.via_diameter <= 0.0 {
            return false;
        }
        let span = (self.min_layer, self.max_layer);
        let margin = margin.max(0.0);

        if let Some(poly) = outline {
            if check_via_vs_outline(
                vx,
                vy,
                self.via_diameter,
                poly,
                self.edge_clearance + margin,
                VIA_CLEARANCE_EPSILON,
            )
            .is_some()
            {
                return false;
            }
        }

        let via_radius = self.via_diameter / 2.0;
        let hole_clr_active = self.min_hole_clearance.filter(|_| self.via_drill > 0.0);

        for pad in &self.pads {
            if !Self::pad_meets_span(pad, span, self.layer_count) {
                continue;
            }
            if check_via_vs_pad(
                vx,
                vy,
                self.via_diameter,
                &pad.land,
                pad.clearance + margin,
                pad.same_net,
                VIA_CLEARANCE_EPSILON,
            )
            .is_some()
            {
                return false;
            }
            if !pad.same_net {
                if let Some(hole_clr) = hole_clr_active {
                    if check_hole_vs_pad(
                        vx,
                        vy,
                        self.via_drill,
                        &pad.land,
                        hole_clr + margin,
                        VIA_CLEARANCE_EPSILON,
                    )
                    .is_some()
                    {
                        return false;
                    }
                }
            }
        }

        let hole_radius = self.via_drill / 2.0;
        for trace in &self.traces {
            if !Self::layer_in_span(trace.layer_index, span) {
                continue;
            }
            let max_reach = (trace.width / 2.0)
                + (via_radius + trace.clearance + margin)
                    .max(hole_clr_active.map_or(0.0, |c| hole_radius + c + margin));
            if vx < trace.x1.min(trace.x2) - max_reach
                || vx > trace.x1.max(trace.x2) + max_reach
                || vy < trace.y1.min(trace.y2) - max_reach
                || vy > trace.y1.max(trace.y2) + max_reach
            {
                continue;
            }
            if check_via_vs_track(
                [vx, vy],
                self.via_diameter,
                [[trace.x1, trace.y1], [trace.x2, trace.y2]],
                trace.width,
                trace.clearance + margin,
                false,
                VIA_CLEARANCE_EPSILON,
            )
            .is_some()
            {
                return false;
            }
            if let Some(hole_clr) = hole_clr_active {
                if check_hole_vs_track(
                    [vx, vy],
                    self.via_drill,
                    [[trace.x1, trace.y1], [trace.x2, trace.y2]],
                    trace.width,
                    hole_clr + margin,
                    VIA_CLEARANCE_EPSILON,
                )
                .is_some()
                {
                    return false;
                }
            }
        }

        for via in &self.vias {
            if !Self::spans_overlap(span, (via.min_layer, via.max_layer)) {
                continue;
            }
            if via.same_net && (vx - via.x).hypot(vy - via.y) <= 1e-4 {
                continue;
            }
            let hole_gap = if via.same_net {
                self.same_net_hole_clearance
                    .unwrap_or(self.min_via_hole_clearance)
            } else {
                self.min_via_hole_clearance
            };
            let drill_overlaps = span.0 < via.max_layer && via.min_layer < span.1;
            if !(via.same_net && !drill_overlaps)
                && check_via_vs_via(
                    [vx, vy],
                    self.via_diameter,
                    [via.x, via.y],
                    via.diameter,
                    via.clearance + margin,
                    VIA_CLEARANCE_EPSILON,
                )
                .is_some()
            {
                return false;
            }
            if drill_overlaps
                && self.via_drill > 0.0
                && via.drill > 0.0
                && hole_gap > 0.0
                && check_via_vs_via_drill(
                    [vx, vy],
                    self.via_drill,
                    [via.x, via.y],
                    via.drill,
                    hole_gap + margin,
                    VIA_CLEARANCE_EPSILON,
                )
                .is_some()
            {
                return false;
            }
            if !via.same_net {
                if let Some(hole_clr) = hole_clr_active {
                    if check_hole_vs_via_land(
                        [vx, vy],
                        self.via_drill,
                        [via.x, via.y],
                        via.diameter,
                        hole_clr + margin,
                        VIA_CLEARANCE_EPSILON,
                    )
                    .is_some()
                    {
                        return false;
                    }
                }
            }
        }

        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_coordinates_preserve_signed_gaps_and_net_rules() {
        use ViaViolationKind::*;
        let via = [13.0, 17.0];
        let other = [16.0, 21.0]; // 3-4-5 triangle
        let track = [[7.0, 23.0], [19.0, 23.0]];
        let eps = VIA_CLEARANCE_EPSILON;
        assert_eq!(via_track_gap(via, 4.0, track, 2.0), 3.0);
        assert_eq!(check_via_vs_track(via, 4.0, track, 2.0, 3.0, false, eps), None);
        assert_eq!(check_via_vs_track(via, 4.0, track, 2.0, 4.0, true, eps), None);
        assert_eq!(check_via_vs_track(via, 4.0, track, 2.0, 4.0, false, eps),
                   Some((TrackClearance, 3.0)));
        assert_eq!(check_via_vs_via(via, 4.0, other, 8.0, 1.0, eps), Some((ViaShort, -1.0)));
        assert_eq!(check_via_vs_via_drill(via, 2.0, other, 1.0, 4.0, eps),
                   Some((ViaHoleClearance, 3.5)));
        assert_eq!(check_hole_vs_track(via, 2.0, track, 2.0, 5.0, eps),
                   Some((HoleCopperClearance, 4.0)));
        assert_eq!(check_hole_vs_via_land(via, 2.0, other, 4.0, 3.0, eps),
                   Some((HoleCopperClearance, 2.0)));
    }

    fn rect_land(cx: f64, cy: f64, w: f64, h: f64) -> Land {
        Land {
            x: cx,
            y: cy,
            hx: w / 2.0,
            hy: h / 2.0,
            r: 0.0,
            angle: 0.0,
            right_triangle: false,
        }
    }

    #[test]
    fn detects_0603_inter_pad_slit_and_clearance_violation() {
        // 0603 resistor: 8.5 canvas units = 0.85 mm gap between inner pad edges
        // (pad 1 at x=-8.0, w=7.5 -> right edge -4.25; pad 2 at x=+8.0, w=7.5 -> left edge +4.25).
        // A 0.6 mm (6.0 canvas units) via centered at x=0 leaves only (8.5 - 6.0)/2 = 1.25 (0.125 mm)
        // to each pad (< 0.127 mm min_clearance and < 0.20 mm min_via_pad_clearance).
        let scene = ViaClearanceScene {
            via_diameter: 6.0,
            via_drill: 3.0,
            layer_count: 2,
            min_layer: 0,
            max_layer: 1,
            edge_clearance: 3.0,
            same_net_hole_clearance: None,
            min_via_hole_clearance: 2.0,
            min_hole_clearance: None,
            pads: vec![
                ViaCheckPad {
                    land: rect_land(-8.0, 0.0, 7.5, 9.0),
                    same_net: true,
                    plated: false,
                    side: "front".into(),
                    clearance: 1.27,
                    label: Some("R8.1".into()),
                },
                ViaCheckPad {
                    land: rect_land(8.0, 0.0, 7.5, 9.0),
                    same_net: false,
                    plated: false,
                    side: "front".into(),
                    clearance: 2.0,
                    label: Some("R8.2".into()),
                },
            ],
            traces: vec![],
            vias: vec![],
        };
        let v = scene.check(0.0, 0.0, None).expect("0603 gap should reject via");
        assert_eq!(v.kind, ViaViolationKind::PadClearance);
        assert_eq!(v.target.as_deref(), Some("R8.2"));
        assert!((v.gap - 1.25).abs() < 1e-6);

        // Even if both pads are same-net, the 0.125 mm hairline slit < 0.127 mm min_clearance is caught.
        let mut same_net_scene = scene.clone();
        same_net_scene.pads[1].same_net = true;
        same_net_scene.pads[1].clearance = 1.27;
        let v_slit = same_net_scene
            .check(0.0, 0.0, None)
            .expect("same-net slit should reject via");
        assert_eq!(v_slit.kind, ViaViolationKind::SameNetPadSlit);
        assert!((v_slit.gap - 1.25).abs() < 1e-6);

        // Via-in-pad centered inside R8.1 (same_net) is allowed (gap <= 0).
        assert!(same_net_scene.check(-8.0, 0.0, None).is_none());
    }

    #[test]
    fn checks_tracks_vias_and_board_outline() {
        let outline = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        let scene = ViaClearanceScene {
            via_diameter: 6.0,
            via_drill: 3.0,
            layer_count: 2,
            min_layer: 0,
            max_layer: 1,
            edge_clearance: 3.0,
            same_net_hole_clearance: None,
            min_via_hole_clearance: 2.0,
            min_hole_clearance: None,
            pads: vec![],
            traces: vec![ViaCheckTrace {
                x1: 20.0,
                y1: 20.0,
                x2: 80.0,
                y2: 20.0,
                width: 2.5,
                layer_index: 0,
                clearance: 2.0,
                label: Some("SIG".into()),
            }],
            vias: vec![ViaCheckVia {
                x: 50.0,
                y: 50.0,
                diameter: 6.0,
                drill: 3.0,
                same_net: false,
                min_layer: 0,
                max_layer: 1,
                clearance: 2.0,
                label: Some("NET2".into()),
            }],
        };

        // Too close to track: distance 5 -> gap = 5 - 1.25 - 3.0 = 0.75 < 2.0
        let vt = scene.check(30.0, 25.0, Some(&outline)).unwrap();
        assert_eq!(vt.kind, ViaViolationKind::TrackClearance);
        assert!((vt.gap - 0.75).abs() < 1e-6);

        // Too close to via: dist 7 -> gap = 1.0 < 2.0
        let vv = scene.check(57.0, 50.0, Some(&outline)).unwrap();
        assert_eq!(vv.kind, ViaViolationKind::ViaClearance);

        // Existing same-net via at exact location is allowed to snap/reuse,
        // while a different-net via at exact location is ViaShort.
        assert_eq!(
            scene.check(50.0, 50.0, Some(&outline)).unwrap().kind,
            ViaViolationKind::ViaShort
        );

        // Too close to board edge: center at y = 4.5, radius = 3.0 -> gap = 1.5 < 3.0
        let ve = scene.check(15.0, 4.5, Some(&outline)).unwrap();
        assert_eq!(ve.kind, ViaViolationKind::EdgeClearance);

        // Outside board outline
        let vo = scene.check(105.0, 50.0, Some(&outline)).unwrap();
        assert_eq!(vo.kind, ViaViolationKind::OutsideOutline);

        // Clear spot passes
        assert!(scene.check(30.0, 70.0, Some(&outline)).is_none());
        assert!(scene.is_clear(30.0, 70.0, Some(&outline)));
        assert!(!scene.is_clear(30.0, 25.0, Some(&outline)));
        assert!(!scene.is_clear(57.0, 50.0, Some(&outline)));
        assert!(!scene.is_clear(15.0, 4.5, Some(&outline)));
        assert!(!scene.is_clear(105.0, 50.0, Some(&outline)));
    }

    #[test]
    fn checks_via_drill_to_drill_stacked_microvias_and_hole_to_copper() {
        // Same-net vias where copper lands stay clear (gap = 2.5 >= 2.0) yet
        // min_via_hole_clearance = 6.0 demands >= 9.0 center distance: rejected!
        let drill_scene = ViaClearanceScene {
            via_diameter: 5.0,
            via_drill: 4.0,
            layer_count: 4,
            min_layer: 0,
            max_layer: 3,
            edge_clearance: 2.0,
            same_net_hole_clearance: None,
            min_via_hole_clearance: 6.0,
            min_hole_clearance: Some(4.0),
            pads: vec![],
            traces: vec![ViaCheckTrace {
                x1: 10.0,
                y1: 80.0,
                x2: 90.0,
                y2: 80.0,
                width: 2.0,
                layer_index: 0,
                clearance: 2.0,
                label: Some("CLK".into()),
            }],
            vias: vec![ViaCheckVia {
                x: 50.0,
                y: 50.0,
                diameter: 5.0,
                drill: 4.0,
                same_net: true,
                min_layer: 0,
                max_layer: 3,
                clearance: 2.0,
                label: Some("GND".into()),
            }],
        };
        let v_drill = drill_scene.check(58.0, 50.0, None).unwrap();
        assert_eq!(v_drill.kind, ViaViolationKind::ViaHoleClearance);
        assert!((v_drill.gap - 4.0).abs() < 1e-6);

        // Coincident same-net stacked microvias sharing only layer 1 (0..=1 vs 1..=3): allowed.
        let stacked = ViaClearanceScene {
            vias: vec![ViaCheckVia {
                x: 50.0,
                y: 50.0,
                diameter: 5.0,
                drill: 3.0,
                same_net: true,
                min_layer: 0,
                max_layer: 1,
                clearance: 2.0,
                label: Some("GND".into()),
            }],
            ..drill_scene.clone()
        };
        assert!(stacked
            .check_with_spec_and_drill([51.0, 50.0], 5.0, 3.0, (1, 3), 4, None)
            .is_none());

        // Foreign track violates min_hole_clearance (4.0) even if copper gap >= via_track (2.0).
        // Track at y=80 (half=1.0), via at y=74.5: copper gap = 5.5 - 1 - 2.5 = 2.0 (OK),
        // hole gap = 5.5 - 1 - 2.0 = 2.5 < 4.0 -> HoleCopperClearance!
        let v_hole = drill_scene.check(50.0, 74.5, None).unwrap();
        assert_eq!(v_hole.kind, ViaViolationKind::HoleCopperClearance);
        assert!((v_hole.gap - 2.5).abs() < 1e-6);
    }
}
