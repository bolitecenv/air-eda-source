//! Boundary measurements shared by design DRC, manufacturing DFM and vendor comparison.
//!
//! All inputs/outputs use board canvas units (10 = 1 mm). This layer has no
//! net exemptions, recognition filters, thresholds, severity or display caps.
//! Callers supply physical, exported or vendor-recognized shapes explicitly.
//! Boundary types prevent copper-edge and drill-edge facts being interchanged.
use super::{
    footprint::GerberFlash,
    geometry::{
        closest_points_segment_segment, point_segment_distance, segment_segment_distance, PointPair,
    },
    pad_geometry::Land,
};
use std::marker::PhantomData;

#[derive(Clone, Copy, Debug)]
pub enum Copper {}
#[derive(Clone, Copy, Debug)]
pub enum Drill {}
#[derive(Clone, Copy, Debug)]
pub enum MaskOpening {}
#[derive(Clone, Copy, Debug)]
pub enum Silkscreen {}
#[derive(Clone, Copy, Debug)]
pub enum BoardEdge {}

#[derive(Clone, Copy, Debug)]
pub struct Gap<A, B> {
    value: f64,
    edges: PhantomData<(A, B)>,
}
impl<A, B> Gap<A, B> {
    fn new(value: f64) -> Self {
        Self {
            value,
            edges: PhantomData,
        }
    }
    pub fn canvas(self) -> f64 {
        self.value
    }
}

pub fn land_gap<A, B>(a: Land, b: Land) -> Gap<A, B> {
    Gap::new(a.gap(b))
}

pub fn land_stroke_gap<A, B>(land: Land, a: [f64; 2], b: [f64; 2], width: f64) -> Gap<A, B> {
    Gap::new(land.line_gap(a, b, width))
}

/// Signed penetration, external separation and containment are distinct facts.
/// Keep their selection at the consumer; clamping the final gap changes shorts.
pub struct LandRound<A, B> {
    signed_center: f64,
    radius: f64,
    edges: PhantomData<(A, B)>,
}
pub fn land_round<A, B>(land: Land, center: [f64; 2], diameter: f64) -> LandRound<A, B> {
    LandRound {
        signed_center: land.point_sdf(center[0], center[1]),
        radius: diameter / 2.,
        edges: PhantomData,
    }
}
impl<A, B> LandRound<A, B> {
    pub fn signed_gap(&self) -> Gap<A, B> {
        Gap::new(self.signed_center - self.radius)
    }
    // Compatibility with design DRC's existing centre-to-land distance. This
    // differs from signed_gap for an embedded centre, even with identical rules.
    pub fn external_center_gap(&self) -> Gap<A, B> {
        Gap::new(self.signed_center.max(0.) - self.radius)
    }
    /// Positive inside the pad, negative when the round feature protrudes.
    pub fn containment_margin(&self) -> Gap<A, B> {
        Gap::new(-self.signed_center - self.radius)
    }
    pub fn contained(&self, epsilon: f64) -> bool {
        self.signed_center + self.radius <= epsilon
    }
}

pub fn via_annular_width(diameter: f64, drill: f64) -> Gap<Copper, Drill> {
    Gap::new((diameter - drill) / 2.)
}

pub fn component_annular_width(p: &GerberFlash) -> Gap<Copper, Drill> {
    let half = (p.hole_width - p.hole_height).abs() / 2.;
    let radius = p.hole_width.min(p.hole_height) / 2.;
    let angle = p.hole_angle.to_radians();
    let land = Land::from_pad(p);
    Gap::new(
        [-1., 1.]
            .into_iter()
            .map(|sign| {
                -land.point_sdf(
                    p.cx + sign * half * angle.cos(),
                    p.cy + sign * half * angle.sin(),
                ) - radius
            })
            .fold(f64::INFINITY, f64::min),
    )
}

/// These existing kernels have different degeneracy tolerances and floating
/// evaluation order. Retain that distinction during the output-stable migration;
/// neither choice selects nets, manufacturing limits or vendor candidates.
#[derive(Clone, Copy)]
pub enum StrokeKernel {
    ScalarClearance,
    ClosestWitness,
}
pub struct StrokePair {
    pub gap: Gap<Copper, Copper>,
    pub closest: Option<PointPair>,
}
pub fn stroke_pair(
    a: [f64; 2],
    b: [f64; 2],
    wa: f64,
    c: [f64; 2],
    d: [f64; 2],
    wb: f64,
    kernel: StrokeKernel,
) -> StrokePair {
    let (a, b, c, d) = ((a[0], a[1]), (b[0], b[1]), (c[0], c[1]), (d[0], d[1]));
    match kernel {
        StrokeKernel::ScalarClearance => StrokePair {
            gap: Gap::new(segment_segment_distance(a, b, c, d) - wa / 2. - wb / 2.),
            closest: None,
        },
        StrokeKernel::ClosestWitness => {
            let (p, q) = closest_points_segment_segment(a, b, c, d);
            StrokePair {
                gap: Gap::new((p.0 - q.0).hypot(p.1 - q.1) - (wa + wb) / 2.),
                closest: Some((p, q)),
            }
        }
    }
}

pub fn round_drill_spacing(a: [f64; 2], da: f64, b: [f64; 2], db: f64) -> Gap<Drill, Drill> {
    Gap::new((a[0] - b[0]).hypot(a[1] - b[1]) - (da + db) / 2.)
}

pub fn round_copper_spacing(a: [f64; 2], da: f64, b: [f64; 2], db: f64) -> Gap<Copper, Copper> {
    // Preserve the existing arithmetic order and serialized DRC fingerprints.
    Gap::new((a[0] - b[0]).hypot(a[1] - b[1]) - da / 2. - db / 2.)
}

pub fn round_copper_stroke_gap(
    center: [f64; 2],
    diameter: f64,
    a: [f64; 2],
    b: [f64; 2],
    width: f64,
) -> Gap<Copper, Copper> {
    Gap::new(
        point_segment_distance(center[0], center[1], a[0], a[1], b[0], b[1])
            - width / 2.
            - diameter / 2.,
    )
}

pub fn round_drill_silk_gap(
    center: [f64; 2],
    drill: f64,
    a: [f64; 2],
    b: [f64; 2],
    width: f64,
) -> Gap<Drill, Silkscreen> {
    Gap::new(
        point_segment_distance(center[0], center[1], a[0], a[1], b[0], b[1]) - (drill + width) / 2.,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copper_and_drill_edges_are_distinct_on_the_same_via() {
        let copper = round_copper_spacing([0., 0.], 3.5, [5., 0.], 3.5);
        let drill = round_drill_spacing([0., 0.], 2., [5., 0.], 2.);
        assert_eq!(copper.canvas(), 1.5);
        assert_eq!(drill.canvas(), 3.);
        assert_eq!(via_annular_width(3.5, 2.).canvas(), 0.75);
    }

    #[test]
    fn signed_penetration_external_distance_and_containment_stay_separate() {
        let pad = Land::new(0., 0., 10., 10., "rect", 0., 0.);
        let hole = land_round::<Copper, Drill>(pad, [0., 0.], 2.);
        assert_eq!(hole.signed_gap().canvas(), -6.);
        assert_eq!(hole.external_center_gap().canvas(), -1.);
        assert!(hole.contained(0.));
        let touching = land_round::<Copper, Drill>(pad, [6., 0.], 2.);
        assert_eq!(touching.signed_gap().canvas(), 0.);
        assert!(!touching.contained(0.));
    }

    #[test]
    fn exported_opening_and_rotated_land_measurements_keep_their_inputs() {
        let pad = Land::new(0., 0., 6., 2., "rect", 0., 90.);
        let opening = Land::new(0., 0., 6.4, 2.4, "rect", 0., 90.);
        let copper = land_round::<Copper, Drill>(pad, [3., 0.], 2.)
            .signed_gap()
            .canvas();
        let mask = land_round::<MaskOpening, Drill>(opening, [3., 0.], 2.)
            .signed_gap()
            .canvas();
        assert!((copper - 1.).abs() < 1e-12);
        assert!((mask - 0.8).abs() < 1e-12);
        let gap = land_stroke_gap::<Copper, Copper>(pad, [3., -4.], [3., 4.], 1.).canvas();
        assert!((gap - 1.5).abs() < 1e-12);
    }

    #[test]
    fn crossings_and_parallel_copper_have_signed_edge_gaps() {
        for kernel in [StrokeKernel::ScalarClearance, StrokeKernel::ClosestWitness] {
            let crossing = stroke_pair([-5., 0.], [5., 0.], 1., [0., -5.], [0., 5.], 3., kernel);
            assert_eq!(crossing.gap.canvas(), -2.);
            let parallel = stroke_pair([-5., 0.], [5., 0.], 1., [-5., 4.], [5., 4.], 3., kernel);
            assert_eq!(parallel.gap.canvas(), 2.);
        }
    }
}
