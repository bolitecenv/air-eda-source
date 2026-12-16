//! Read-only JLCDFM-style comparison. This is NOT the fabrication gate.
//! Bands are observed Built-in system rules; primitive recognition is approximate.
use crate::auth::State;
use crate::common::measurements::{
    self as measure, BoardEdge, Copper, Drill, MaskOpening, Silkscreen,
};
use crate::common::{
    footprint::{collect_part_pad_flashes, resolve_board_pads, GerberFlash},
    geometry::{board_outline_polygon, closest_points_segment_segment, point_in_polygon},
    pad_geometry::Land,
};
use crate::{AppState, ComponentFootprint, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use core_rs::{IssueLocation, Project};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

pub(crate) mod copper;
pub(crate) mod mask;

pub(crate) const EPS: f64 = 1e-7;
const SAMPLE_LIMIT: usize = 50;
pub(crate) const MIL: f64 = 0.0254;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Band {
    Danger,
    Warning,
    Good,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Counts {
    pub danger: usize,
    pub warning: usize,
    pub good: usize,
}
impl Counts {
    pub(crate) fn add(&mut self, b: Band) {
        match b {
            Band::Danger => self.danger += 1,
            Band::Warning => self.warning += 1,
            Band::Good => self.good += 1,
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Ranges {
    pub danger_below_mm: f64,
    pub warning_below_mm: f64,
    pub observed_mil: Option<[f64; 3]>,
    pub thresholds_inclusive: bool,
}
impl Ranges {
    pub(crate) fn mil(a: f64, b: f64, c: f64) -> Self {
        Self {
            danger_below_mm: a * MIL,
            warning_below_mm: b * MIL,
            observed_mil: Some([a, b, c]),
            thresholds_inclusive: false,
        }
    }
    fn mm(a: f64, b: f64) -> Self {
        Self {
            danger_below_mm: a,
            warning_below_mm: b,
            observed_mil: None,
            thresholds_inclusive: false,
        }
    }
    fn mil_inclusive(a: f64, b: f64, c: f64) -> Self {
        Self {
            thresholds_inclusive: true,
            ..Self::mil(a, b, c)
        }
    }
    fn band(self, value: f64) -> Band {
        let below = |limit| {
            if self.thresholds_inclusive {
                value <= limit + EPS
            } else {
                value < limit - EPS
            }
        };
        if below(self.danger_below_mm) {
            Band::Danger
        } else if below(self.warning_below_mm) {
            Band::Warning
        } else {
            Band::Good
        }
    }
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Measurement {
    pub band: Band,
    pub value_mm: Option<f64>,
    pub layer: String,
    pub object_a: String,
    pub object_b: Option<String>,
    pub location: IssueLocation,
}
#[derive(Debug, Serialize)]
pub(crate) struct LayerResults {
    pub layer: String,
    pub measured_count: usize,
    pub total: Counts,
    pub displayed: Counts,
    pub truncated: bool,
    pub samples: Vec<Measurement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_cutoff_tie: Option<DisplayCutoffTie>,
}
#[derive(Debug, Serialize)]
pub(crate) struct DisplayCutoffTie {
    pub band: Band,
    pub value_mm: f64,
    pub arithmetic_tolerance_mm: f64,
    pub eligible_count: usize,
    pub shown_count: usize,
    pub omitted_count: usize,
    pub candidates: Vec<Measurement>,
    pub candidates_truncated: bool,
}
pub(crate) fn display_cutoff_tie(points: &[Measurement]) -> Option<DisplayCutoffTie> {
    if points.len() <= SAMPLE_LIMIT {
        return None;
    }
    let boundary = &points[SAMPLE_LIMIT - 1];
    let value = boundary.value_mm?;
    // Arithmetic roundoff only, many orders below the Gerber grid. Never use
    // the vendor's rounded 0.01-mm display value to merge different distances.
    let tolerance = f64::EPSILON * 64. * value.abs().max(1.);
    let same = |m: &Measurement| {
        m.band == boundary.band && m.value_mm.is_some_and(|v| (v - value).abs() <= tolerance)
    };
    let eligible_count = points.iter().filter(|m| same(m)).count();
    let shown_count = points[..SAMPLE_LIMIT].iter().filter(|m| same(m)).count();
    let omitted_count = eligible_count - shown_count;
    if omitted_count == 0 {
        return None;
    }
    Some(DisplayCutoffTie {
        band: boundary.band,
        value_mm: value,
        arithmetic_tolerance_mm: tolerance,
        eligible_count,
        shown_count,
        omitted_count,
        candidates: points
            .iter()
            .filter(|m| same(m))
            .take(SAMPLE_LIMIT)
            .cloned()
            .collect(),
        candidates_truncated: eligible_count > SAMPLE_LIMIT,
    })
}
#[derive(Debug, Serialize)]
pub(crate) struct Category {
    pub id: String,
    pub group: String,
    pub label: String,
    pub coverage: String,
    pub note: String,
    pub ranges: Option<Ranges>,
    pub search_radius_mm: Option<f64>,
    pub search_radius_inclusive: bool,
    pub total: Option<Counts>,
    pub displayed: Option<Counts>,
    pub layers: Vec<LayerResults>,
    #[serde(skip)]
    pub(crate) points: Vec<Measurement>,
}
impl Category {
    pub(crate) fn new(id: &str, group: &str, label: &str, ranges: Option<Ranges>, note: &str) -> Self {
        Self {
            id: id.into(),
            group: group.into(),
            label: label.into(),
            coverage: "partial".into(),
            note: note.into(),
            ranges,
            search_radius_mm: None,
            search_radius_inclusive: true,
            total: None,
            displayed: None,
            layers: vec![],
            points: vec![],
        }
    }
    fn unavailable(id: &str, group: &str, label: &str, note: &str) -> Self {
        let mut c = Self::new(id, group, label, None, note);
        c.coverage = "unavailable".into();
        c
    }
    fn measure(
        &mut self,
        canvas: f64,
        layer: &str,
        a: String,
        b: Option<String>,
        location: IssueLocation,
    ) {
        if !canvas.is_finite() {
            return;
        }
        let mm = canvas / 10.;
        if let Some(radius) = self.search_radius_mm {
            if if self.search_radius_inclusive {
                mm > radius + EPS
            } else {
                mm >= radius - EPS
            } {
                return;
            }
        }
        let band = self.ranges.unwrap().band(mm);
        self.points.push(Measurement {
            band,
            value_mm: Some(mm),
            layer: layer.into(),
            object_a: a,
            object_b: b,
            location,
        });
    }
    fn warning(&mut self, layer: &str, a: String, location: IssueLocation) {
        self.points.push(Measurement {
            band: Band::Warning,
            value_mm: None,
            layer: layer.into(),
            object_a: a,
            object_b: None,
            location,
        });
    }
    pub(crate) fn finish(mut self) -> Self {
        if self.coverage == "unavailable" {
            return self;
        }
        let mut grouped = BTreeMap::<String, Vec<Measurement>>::new();
        for m in self.points.drain(..) {
            grouped.entry(m.layer.clone()).or_default().push(m);
        }
        let mut total = Counts::default();
        let mut displayed = Counts::default();
        for (layer, mut points) in grouped {
            points.sort_by(|a, b| {
                a.band
                    .cmp(&b.band)
                    .then_with(|| {
                        a.value_mm
                            .unwrap_or(0.)
                            .total_cmp(&b.value_mm.unwrap_or(0.))
                    })
                    .then_with(|| a.object_a.cmp(&b.object_a))
                    .then_with(|| a.object_b.cmp(&b.object_b))
            });
            let measured_count = points.len();
            let mut lc = Counts::default();
            for m in &points {
                lc.add(m.band);
                total.add(m.band);
            }
            let display_cutoff_tie = display_cutoff_tie(&points);
            points.truncate(SAMPLE_LIMIT);
            let mut shown = Counts::default();
            for m in &points {
                shown.add(m.band);
                displayed.add(m.band);
            }
            self.layers.push(LayerResults {
                layer,
                measured_count,
                total: lc,
                displayed: shown,
                truncated: measured_count > SAMPLE_LIMIT,
                samples: points,
                display_cutoff_tie,
            });
        }
        self.total = Some(total);
        self.displayed = Some(displayed);
        self
    }
}
#[derive(Debug, Serialize)]
pub(crate) struct ComparisonReport {
    /// Process constraints are separate from the geometric KPI counts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_silk_problems: Option<Vec<&'static str>>,
    pub profile: &'static str,
    pub project_id: String,
    pub input_sha256: String,
    pub approximate: bool,
    pub affects_fabrication_gate: bool,
    pub sample_limit_per_layer: usize,
    pub notes: Vec<String>,
    pub dedicated_mask_graphics: usize,
    pub mask_comparison_scope: mask::MaskComparisonScope,
    pub reference_checks: Vec<mask::ReferenceCheck>,
    pub categories: Vec<Category>,
}
fn outer(layer: &str) -> bool {
    matches!(layer, "front_copper" | "back_copper")
}
pub(crate) fn side(back: bool) -> &'static str {
    if back {
        "back_copper"
    } else {
        "front_copper"
    }
}
fn mask_side(back: bool) -> &'static str {
    if back {
        "back_mask"
    } else {
        "front_mask"
    }
}
pub(crate) fn pad_label(p: &GerberFlash) -> String {
    format!("{}.{}", p.refdes, p.pin)
}
fn pad_location(p: &GerberFlash) -> IssueLocation {
    IssueLocation::default().with_point(p.cx, p.cy)
}
pub(crate) fn expanded(mut l: Land, e: f64) -> Land {
    if l.r > 0. || l.right_triangle {
        l.r += e;
    } else {
        l.hx += e;
        l.hy += e;
    }
    l
}
pub(crate) fn hole(p: &GerberFlash) -> Land {
    Land::new(
        p.cx,
        p.cy,
        p.hole_width.max(p.hole_height),
        p.hole_width.min(p.hole_height),
        "oval",
        0.5,
        p.hole_angle,
    )
}
pub(crate) fn ring(p: &GerberFlash) -> f64 {
    measure::component_annular_width(p).canvas()
}
#[derive(Clone)]
pub(crate) struct Track {
    pub(crate) id: String,
    pub(crate) layer: String,
    pub(crate) width: f64,
    pub(crate) a: [f64; 2],
    pub(crate) b: [f64; 2],
    pub(crate) net: Option<String>,
}
pub(crate) struct DrillFeature {
    land: Land,
    label: String,
    location: IssueLocation,
    plated: bool,
    net: Option<String>,
}
pub(crate) fn raw_outer_tracks(project: &Project) -> Vec<Track> {
    project
        .board
        .traces
        .iter()
        .filter(|t| outer(&t.layer) && (t.x2 - t.x1).hypot(t.y2 - t.y1) > EPS)
        .map(|t| Track {
            id: t.id.clone(),
            layer: t.layer.clone(),
            width: t.width,
            a: [t.x1, t.y1],
            b: [t.x2, t.y2],
            net: t.net_name.clone(),
        })
        .collect()
}
pub(crate) fn merge_tracks(project: &Project) -> Vec<Track> {
    // Adjacent collinear primitives of the same net/width are one physical line.
    let mut groups = BTreeMap::<String, (Track, [f64; 2], f64, Vec<(f64, f64, String)>)>::new();
    for t in project.board.traces.iter().filter(|t| outer(&t.layer)) {
        let len = (t.x2 - t.x1).hypot(t.y2 - t.y1);
        if len < EPS {
            continue;
        }
        let mut u = [(t.x2 - t.x1) / len, (t.y2 - t.y1) / len];
        if u[0] < -EPS || (u[0].abs() < EPS && u[1] < 0.) {
            u = [-u[0], -u[1]];
        }
        let offset = -u[1] * t.x1 + u[0] * t.y1;
        let p = u[0] * t.x1 + u[1] * t.y1;
        let q = u[0] * t.x2 + u[1] * t.y2;
        let key = format!(
            "{}|{:?}|{:.6}|{:.6}|{:.6}|{:.5}",
            t.layer, t.net_name, t.width, u[0], u[1], offset
        );
        let value = groups.entry(key).or_insert_with(|| {
            (
                Track {
                    id: t.id.clone(),
                    layer: t.layer.clone(),
                    width: t.width,
                    a: [t.x1, t.y1],
                    b: [t.x2, t.y2],
                    net: t.net_name.clone(),
                },
                u,
                offset,
                vec![],
            )
        });
        value.3.push((p.min(q), p.max(q), t.id.clone()));
    }
    let mut out = vec![];
    for (_, (base, u, o, mut spans)) in groups {
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<(f64, f64, String)> = vec![];
        for (a, b, id) in spans {
            if let Some(last) = merged.last_mut() {
                if a <= last.1 + 0.001 {
                    last.1 = last.1.max(b);
                    if id < last.2 {
                        last.2 = id;
                    }
                    continue;
                }
            }
            merged.push((a, b, id));
        }
        for (a, b, id) in merged {
            out.push(Track {
                id,
                a: [u[0] * a - u[1] * o, u[1] * a + u[0] * o],
                b: [u[0] * b - u[1] * o, u[1] * b + u[0] * o],
                ..base.clone()
            });
        }
    }
    out
}
pub(crate) fn segment_gap(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> f64 {
    let (p, q) =
        closest_points_segment_segment((a[0], a[1]), (b[0], b[1]), (c[0], c[1]), (d[0], d[1]));
    (p.0 - q.0).hypot(p.1 - q.1)
}
// Comparison-only empirical recognition. These are not fabrication limits.
fn trace_spacing_candidate(t: &Track) -> bool {
    let length = (t.b[0] - t.a[0]).hypot(t.b[1] - t.a[1]);
    if length < 28. * MIL * 10. - EPS {
        return false;
    }
    let (w, l) = (t.width / 10., length / 10.);
    // Empirical affine fits to independent observed width/length coupons,
    // not an inferred JLCDFM implementation or a fabrication limit. Keep both
    // fits bounded to the calibrated width ranges; retain v11 elsewhere,
    // including the unobserved 0.585..0.590-mm transition. Endpoint projection
    // tolerance covers the emitted six-decimal Gerber grid only.
    let emitted_epsilon = 3e-6;
    if w > 0.5 + EPS && w <= 0.585 + EPS {
        return l >= 3.5 * w - 0.762 - emitted_epsilon;
    }
    if (0.59 - EPS..=1. + EPS).contains(&w) {
        return l <= 3. * w - 0.4572 + emitted_epsilon;
    }
    !(t.width > 5. + EPS && length > 3. * t.width + EPS)
}

fn trace_origin_land_contact(source: &Track, pads: &[(GerberFlash, bool)]) -> bool {
    let dx = source.b[0] - source.a[0];
    let dy = source.b[1] - source.a[1];
    let length = dx.hypot(dy);
    if length <= EPS {
        return false;
    }
    // A directional, inscribed-disc recognition probe reproduces the tested
    // start/centre/end and reverse-draw cases. Retain the signed interval for
    // strokes shorter than their width: replacing it with a physical copper
    // union would erase the observed direction dependence.
    let stop = (2. * source.width).min(length);
    let radius = (stop - source.width).abs().min(source.width) / 2.;
    if radius <= EPS {
        return false;
    }
    let offset = (source.width + stop) / 2.;
    let point = [
        source.a[0] + dx * offset / length,
        source.a[1] + dy * offset / length,
    ];
    let coordinate = |v: f64| (v * 1000.).round() as i64;
    pads.iter().any(|(p, back)| {
        // Drilled flashes remain outside this observed SMD family. A flash
        // centred exactly at the draw origin is its intentional pad endpoint.
        if p.npth
            || p.plated
            || side(*back) != source.layer
            || (coordinate(p.cx) == coordinate(source.a[0])
                && coordinate(p.cy) == coordinate(source.a[1]))
        {
            return false;
        }
        let mut land = Land::from_pad(p);
        if p.shape == "roundrect" && land.r <= 1.4 + EPS {
            land = Land::new(p.cx, p.cy, p.w, p.h, "rect", 0., p.angle);
        }
        land.point_sdf(point[0], point[1]) < radius - EPS
    })
}

// Comparison-only recognition of a parallel sliver between opposite 45-degree
// bends. The 80-cell overlap sweep refutes a monotonic cap-width rule: 0.16 mm
// and below, and 0.28 mm and above remain visible. Exclusion is bounded here to
// the observed 0.19..0.25-mm interval (0.19 from the earlier unequal-width
// witness). Untested transition gaps remain eligible; no exact vendor boundary
// or fabrication clearance is inferred from these observations.
fn trace_bend_sliver(t: &Track, u: &Track, sources: &[Track]) -> bool {
    let dx = t.b[0] - t.a[0];
    let dy = t.b[1] - t.a[1];
    let length = dx.hypot(dy);
    if length <= EPS {
        return false;
    }
    let axis = [dx / length, dy / length];
    let dot = |p: [f64; 2]| (p[0] - t.a[0]) * axis[0] + (p[1] - t.a[1]) * axis[1];
    let pa = dot(u.a);
    let pb = dot(u.b);
    let (low, high, lo_point, hi_point) = if pa < pb {
        (pa, pb, u.a, u.b)
    } else {
        (pb, pa, u.b, u.a)
    };
    let overlap = length.min(high) - 0_f64.max(low);
    // Bound the projected endpoint error of the six-decimal synthetic Gerber.
    let emitted_point_epsilon = 3e-5;
    if overlap < 1.9 - emitted_point_epsilon || overlap > 2.5 + emitted_point_epsilon {
        return false;
    }
    let (tp, up, sign) = if low > EPS && high > length + EPS && low < length - EPS {
        (t.b, lo_point, 1.)
    } else if low < -EPS && high < length - EPS && high > EPS {
        (t.a, hi_point, -1.)
    } else {
        return false;
    };
    let rays = |track: &Track, endpoint: [f64; 2], outward: f64| {
        sources
            .iter()
            .filter_map(|s| {
                if s.id == track.id
                    || s.layer != track.layer
                    || s.net != track.net
                    || (s.width - track.width).abs() > EPS
                {
                    return None;
                }
                let same = |p: [f64; 2]| (p[0] - endpoint[0]).hypot(p[1] - endpoint[1]) < 1e-5;
                let far = if same(s.a) {
                    s.b
                } else if same(s.b) {
                    s.a
                } else {
                    return None;
                };
                let v = [far[0] - endpoint[0], far[1] - endpoint[1]];
                let l = v[0].hypot(v[1]);
                if l <= EPS {
                    return None;
                }
                let v = [v[0] / l, v[1] / l];
                let projection = v[0] * axis[0] + v[1] * axis[1];
                if (projection.abs() - std::f64::consts::FRAC_1_SQRT_2).abs() > 1e-6
                    || projection * outward <= 0.
                {
                    return None;
                }
                Some(v)
            })
            .collect::<Vec<_>>()
    };
    let a = rays(t, tp, sign);
    if a.is_empty() {
        return false;
    }
    let b = rays(u, up, -sign);
    a.iter()
        .any(|v| b.iter().any(|w| v[0] * w[0] + v[1] * w[1] < -1. + 1e-6))
}

// A drilled round endpoint opposite an outward 90-degree bend is recognized
// directionally. The 32-cell reversal experiment keeps identical copper and
// independently flips all four draws: only the opposite straight draw's
// origin at the inner junction suppresses this pair. Reversing that draw
// retains it. Do not infer this from the adjoining leg's source direction.
fn trace_round_bend_origin(
    t: &Track,
    u: &Track,
    sources: &[Track],
    pads: &[(GerberFlash, bool)],
    vias: &[core_rs::BoardVia],
) -> bool {
    let dx = t.b[0] - t.a[0];
    let dy = t.b[1] - t.a[1];
    let length = dx.hypot(dy);
    if length <= EPS {
        return false;
    }
    let axis = [dx / length, dy / length];
    let dot = |p: [f64; 2]| (p[0] - t.a[0]) * axis[0] + (p[1] - t.a[1]) * axis[1];
    let (pa, pb) = (dot(u.a), dot(u.b));
    let (low, high, lo, hi) = if pa < pb {
        (pa, pb, u.a, u.b)
    } else {
        (pb, pa, u.b, u.a)
    };
    let overlap = length.min(high) - 0_f64.max(low);
    let separation = ((u.a[0] - t.a[0]) * axis[1] - (u.a[1] - t.a[1]) * axis[0]).abs();
    if overlap <= EPS || overlap > separation + 3e-5 {
        return false;
    }
    let (tp, up) = if low > EPS && high > length + EPS && low < length - EPS {
        (t.b, lo)
    } else if low < -EPS && high < length - EPS && high > EPS {
        (t.a, hi)
    } else {
        return false;
    };
    let same = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-5;
    let round = |track: &Track, p: [f64; 2]| {
        vias.iter()
            .any(|v| same([v.x, v.y], p) && v.diameter > track.width + EPS)
            || pads.iter().any(|(v, _)| {
                v.plated
                    && !v.npth
                    && v.shape == "circle"
                    && same([v.cx, v.cy], p)
                    && v.w.min(v.h) > track.width + EPS
            })
    };
    let offset = dot(up);
    let normal = [
        up[0] - t.a[0] - axis[0] * offset,
        up[1] - t.a[1] - axis[1] * offset,
    ];
    let outward = |track: &Track, p: [f64; 2], away: [f64; 2]| {
        // A merged candidate whose retained source does not start here stays
        // eligible; extending this to other source fragments is unverified.
        sources
            .iter()
            .find(|s| s.id == track.id)
            .is_some_and(|s| same(s.a, p))
            && sources.iter().any(|s| {
                if s.id == track.id
                    || s.layer != track.layer
                    || s.net != track.net
                    || (s.width - track.width).abs() > EPS
                {
                    return false;
                }
                let far = if same(s.a, p) {
                    s.b
                } else if same(s.b, p) {
                    s.a
                } else {
                    return false;
                };
                let v = [far[0] - p[0], far[1] - p[1]];
                let l = v[0].hypot(v[1]);
                l > EPS
                    && (v[0] * axis[0] + v[1] * axis[1]).abs() < 1e-6 * l
                    && v[0] * away[0] + v[1] * away[1] > EPS
            })
    };
    (round(t, tp) && outward(u, up, normal))
        || (round(u, up) && outward(t, tp, [-normal[0], -normal[1]]))
}

// Observed land/region recognition, independent of the fabrication checks.
// Probe the midpoint of the shared parallel interval on each facing edge.
// A land or positive region must cover that edge itself; an island in the gap
// or an unrelated trace crossing the bridge is not a land-coverage exemption.
fn trace_facing_land_covered(
    t: &Track,
    u: &Track,
    pads: &[(GerberFlash, bool)],
    region_contains: &impl Fn(&str, [f64; 2]) -> bool,
) -> bool {
    let v = [t.b[0] - t.a[0], t.b[1] - t.a[1]];
    let len = v[0].hypot(v[1]);
    if len <= EPS {
        return false;
    }
    let axis = [v[0] / len, v[1] / len];
    let normal = [-axis[1], axis[0]];
    let project = |p: [f64; 2]| (p[0] - t.a[0]) * axis[0] + (p[1] - t.a[1]) * axis[1];
    let (a, b) = (project(u.a), project(u.b));
    let mid = (0_f64.max(a.min(b)) + len.min(a.max(b))) / 2.;
    let separation = (u.a[0] - t.a[0]) * normal[0] + (u.a[1] - t.a[1]) * normal[1];
    let sign = separation.signum();
    let center = [t.a[0] + axis[0] * mid, t.a[1] + axis[1] * mid];
    let faces = [
        [
            center[0] + normal[0] * sign * t.width / 2.,
            center[1] + normal[1] * sign * t.width / 2.,
        ],
        [
            center[0] + normal[0] * (separation - sign * u.width / 2.),
            center[1] + normal[1] * (separation - sign * u.width / 2.),
        ],
    ];
    faces.into_iter().any(|q| {
        region_contains(&t.layer, q)
            || pads.iter().any(|(p, back)| {
                !p.npth
                    && !p.plated
                    && side(*back) == t.layer
                    && Land::from_pad(p).point_sdf(q[0], q[1]) < -EPS
            })
    })
}

pub(crate) fn evaluate_trace_spacing(
    tracks: &[Track],
    sources: &[Track],
    pads: &[(GerberFlash, bool)],
    vias: &[core_rs::BoardVia],
    region_contains: impl Fn(&str, [f64; 2]) -> bool,
    category: &mut Category,
) {
    let originals = sources
        .iter()
        .map(|t| (t.id.as_str(), t))
        .collect::<HashMap<_, _>>();
    let eligible = tracks
        .iter()
        .filter(|t| {
            trace_spacing_candidate(t)
                && !trace_origin_land_contact(
                    originals
                        .get(t.id.as_str())
                        .expect("merged trace retains its source ID"),
                    pads,
                )
        })
        .collect::<Vec<_>>();
    for (i, t) in eligible.iter().enumerate() {
        for u in &eligible[i + 1..] {
            if t.layer != u.layer || !parallel_overlap(t, u) {
                continue;
            }
            let gap = measure::stroke_pair(
                t.a,
                t.b,
                t.width,
                u.a,
                u.b,
                u.width,
                measure::StrokeKernel::ClosestWitness,
            )
            .gap
            .canvas();
            if gap > EPS {
                if category
                    .search_radius_mm
                    .is_some_and(|r| gap / 10. > r + EPS)
                    || trace_bend_sliver(t, u, sources)
                    || trace_round_bend_origin(t, u, sources, pads, vias)
                    || trace_facing_land_covered(t, u, pads, &region_contains)
                {
                    continue;
                }
                category.measure(
                    gap,
                    &t.layer,
                    t.id.clone(),
                    Some(u.id.clone()),
                    IssueLocation::default()
                        .with_trace(&t.id)
                        .with_point(t.a[0], t.a[1]),
                );
            }
        }
    }
}
pub(crate) fn parallel_overlap(t: &Track, u: &Track) -> bool {
    let v = [t.b[0] - t.a[0], t.b[1] - t.a[1]];
    let w = [u.b[0] - u.a[0], u.b[1] - u.a[1]];
    let lv = v[0].hypot(v[1]);
    let lw = w[0].hypot(w[1]);
    if (v[0] * w[1] - v[1] * w[0]).abs() > 1e-6 * lv * lw {
        return false;
    }
    let p = ((u.a[0] - t.a[0]) * v[0] + (u.a[1] - t.a[1]) * v[1]) / lv;
    let q = ((u.b[0] - t.a[0]) * v[0] + (u.b[1] - t.a[1]) * v[1]) / lv;
    p.min(q).max(0.) < p.max(q).min(lv) - EPS
}
fn bounds(p: &[[f64; 2]]) -> [f64; 4] {
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for q in p {
        b[0] = b[0].min(q[0]);
        b[1] = b[1].min(q[1]);
        b[2] = b[2].max(q[0]);
        b[3] = b[3].max(q[1]);
    }
    b
}
fn bbox_gap(a: [f64; 4], b: [f64; 4]) -> f64 {
    (a[0] - b[2])
        .max(b[0] - a[2])
        .max(0.)
        .hypot((a[1] - b[3]).max(b[1] - a[3]).max(0.))
}
fn polygon_gap(a: &[[f64; 2]], b: &[[f64; 2]]) -> f64 {
    let mut d = f64::INFINITY;
    for i in 0..a.len() {
        for j in 0..b.len() {
            d = d.min(segment_gap(
                a[i],
                a[(i + 1) % a.len()],
                b[j],
                b[(j + 1) % b.len()],
            ));
        }
    }
    d
}
pub(crate) fn region_gap(a: &crate::board::MaskRegion, b: &crate::board::MaskRegion) -> f64 {
    std::iter::once(&a.outline)
        .chain(&a.holes)
        .flat_map(|x| {
            std::iter::once(&b.outline)
                .chain(&b.holes)
                .map(move |y| polygon_gap(x, y))
        })
        .fold(f64::INFINITY, f64::min)
}

pub(crate) fn measure_silk_clearances(
    categories: &mut [Category],
    [a, b]: [[f64; 2]; 2],
    width: f64,
    layer: &str,
    id: &str,
    electrical: &[&(GerberFlash, bool)],
    holes: &[DrillFeature],
) {
    let loc = IssueLocation::default().with_point(a[0], a[1]);
    // A stroke can be near several lands/holes. Selecting only its nearest
    // neighbor silently loses other measured pairs in the vendor result.
    for (p, back) in electrical {
        if p.plated || *back == (layer == "back_silkscreen") {
            categories[11].measure(
                measure::land_stroke_gap::<Copper, Silkscreen>(Land::from_pad(p), a, b, width)
                    .canvas()
                    .max(0.),
                layer,
                id.into(),
                Some(pad_label(p)),
                loc.clone(),
            );
        }
    }
    for h in holes {
        categories[12].measure(
            measure::land_stroke_gap::<Drill, Silkscreen>(h.land, a, b, width)
                .canvas()
                .max(0.),
            layer,
            id.into(),
            Some(h.label.clone()),
            loc.clone(),
        );
    }
}

pub(crate) fn compare(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> ComparisonReport {
    let pads = collect_part_pad_flashes(project, library);
    compare_geometry(project, library, &pads)
}
pub(crate) fn compare_geometry(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    pads: &[(GerberFlash, bool)],
) -> ComparisonReport {
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(project).expect("serializable project"));
    // Include the resolved library, not only a footprint name or pad bounds.
    let ordered_library: BTreeMap<_, _> = library.iter().collect();
    hash.update(serde_json::to_vec(&ordered_library).expect("serializable footprint library"));
    for (p, back) in pads {
        hash.update(
            serde_json::to_vec(&serde_json::json!([
                p.component_path,
                p.refdes,
                p.pin,
                p.net,
                p.cx,
                p.cy,
                p.w,
                p.h,
                p.angle,
                p.shape,
                p.roundrect_rratio,
                p.plated,
                p.npth,
                p.hole_width,
                p.hole_height,
                p.hole_angle,
                back
            ]))
            .expect("serializable pad geometry"),
        );
    }
    let mut c=vec![
        Category::new("trace_spacing","routing","配線間隔",Some(Ranges::mil(4.,6.,8.)),"外層の平行線。描画方向・SMDランド接触と両端の45度接続を合成試験で校正。ランド／正銅箔に隠れる対向側面、45度接続の重なり量、ビア端点に対する90度接続の描画方向を合成試験で照合。幅広線は観測した線幅範囲だけ補正。未試験の線幅／重なり境界・同距離での表示選択等は近似。"),
        Category::new("trace_width","routing","配線幅",Some(Ranges::mil_inclusive(4.,5.,8.)),"外層の結合済み配線。合成試験で4/5 milちょうどを下側の判定に含むことを確認。"),
        Category::new("pad_spacing","routing","パッド間隔",Some(Ranges::mil(4.,6.,8.)),"外層の部品ランドとビア銅箔。重複フラッシュと測定経路が銅箔で遮られる組を除外。小角丸ランドの矩形相当認識は観測範囲の近似。39条件で0.40mmの表示と0.45mmの除外を確認、検索の厳密境界は未検証。"),
        Category::new("pth_trace","routing","めっき穴対配線",Some(Ranges::mil(7.,9.,12.)),"外層。ビア・部品PTHの穴縁から配線銅縁まで。通常の穴接続部分は除外。"),
        Category::new("annular_ring","routing","環状幅",Some(Ranges::mil_inclusive(4.,6.,8.)),"比較用の汎用4/6 mil判定。境界値を下側に含む。0.20 mmの表示・0.30 mmの除外を確認、検索上限の厳密値は未検証。実製造の最小値とは別。"),
        Category::new("tht_smd","routing","THT対SMD",Some(Ranges::mm(2.03,3.05)),"丸穴PTHとSMDのランド銅縁間。長穴の認識は比較未対応。境界は実画面の表示精度。"),
        Category::new("via_pad","routing","ビア対パッド",Some(Ranges::mm(0.10,0.15)),"穴縁からパッド由来の開口縁まで。完全に含まれる穴の工程確認は製造判定で管理。境界は実画面の表示精度。"),
        Category::new("mask_bridge","mask","レジストブリッジ",Some(Ranges::mil(4.,6.,8.)),"実形状の開口を合成し、別々の開口領域の最小間隔を測定。"),
        Category::new("mask_trace","mask","開口対隣接配線",Some(Ranges::mil(3.,6.,8.)),"試験照合済みの丸角・長円開口と平行な配線側面／丸銅箔。ネット名による除外なし。短い幅広線・開口の対象認識には近似が残る。対象外を合格としない。"),
        Category::new("mask_segments","mask","複数セグメントの開口",None,"明示的な多角形開口の形状複雑度。パッドマクロ認識はJLCDFMと異なる場合がある。"),
        Category::new("negative_mask","mask","負のレジスト拡張",None,"1:1開口は負の拡張としない。生成規則でパッドを包含する開口を確認。外部の0mm丸め警告は再現しない。"),
        Category::new("silk_pad","silk","シルク対パッド",Some(Ranges::mil(5.,7.,10.)),"最終出力のシルク線分と実ランド形状。"),
        Category::new("silk_hole","silk","シルク対穴",Some(Ranges::mil(5.,7.,10.)),"最終出力のシルク線分と丸穴/長穴の実輪郭。"),
        Category::new("silk_width","silk","シルク線幅",Some(Ranges::mil_inclusive(4.,6.,8.)),"パッド/開口でクリップ済みの最終シルク。合成試験で4/6 milちょうどを下側の判定に含むことを確認。"),
        Category::new("slot_width","drill","めっき長穴幅",Some(Ranges::mil(24.,32.,40.)),"長穴の短径を測定。JLCPCB多層の実製造最小幅0.35mmとは別の比較値。"),
        Category::new("pth_spacing","drill","部品PTH穴間隔",Some(Ranges::mil(7.,8.,10.)),"部品の丸穴と長穴。ビア同士の穴間隔DRCとは別。"),
        Category::new("via_pth","drill","ビア対部品PTH",Some(Ranges::mil(40.,44.,48.)),"穴縁同士の間隔。部品PTHとビアを混同しない。"),
        Category::new("trace_edge","routing","配線対基板端",Some(Ranges::mil(6.,8.,10.)),"外層の銅縁と実基板外形。"),
        Category::new("pad_edge","routing","パッド対基板端",Some(Ranges::mil(5.,8.,16.)),"パッドの実輪郭と基板外形。"),
    ];
    // These are declared candidate windows, not acceptance limits. Results
    // outside them are not claimed checked; native DRC still scans all copper.
    for (idx, radius) in [
        (0, 10. * MIL),
        (2, 0.4),
        (3, 0.5),
        (4, 10. * MIL),
        (5, 10.),
        (6, 0.5),
        (7, 0.3),
        (8, 8. * MIL),
        (11, 10. * MIL),
        (12, 10. * MIL),
        (15, 10. * MIL),
        (16, 1.5),
        (17, 1.),
        (18, 1.),
    ] {
        c[idx].search_radius_mm = Some(radius);
    }
    // The routing and silk coupons retain 0.2539/0.25 mm but omit 0.254 mm.
    // Annular-ring's exact window boundary remains an inferred common window.
    for idx in [0, 4, 11, 12, 15] {
        c[idx].search_radius_inclusive = false;
    }
    let tracks = merge_tracks(project);
    let pours = crate::common::pour_geometry::resolved_copper_regions(project, library);
    evaluate_trace_spacing(
        &tracks,
        &raw_outer_tracks(project),
        pads,
        &project.board.vias,
        |layer, q| {
            pours
                .iter()
                .any(|r| r.layer == layer && r.contains_anchor(q[0], q[1]))
        },
        &mut c[0],
    );
    for t in &tracks {
        let loc = IssueLocation::default()
            .with_trace(&t.id)
            .with_point(t.a[0], t.a[1]);
        c[1].measure(t.width, &t.layer, t.id.clone(), None, loc);
    }
    let electrical: Vec<_> = pads.iter().filter(|(p, _)| !p.npth).collect();
    for (p, back) in &electrical {
        let expansion =
            crate::board::part_mask_expansion(&project.board, p.component_path.as_deref());
        let land = Land::from_pad(p);
        let label = pad_label(p);
        let loc = pad_location(p);
        if p.plated {
            for layer in ["front_copper", "back_copper"] {
                c[4].measure(
                    ring(p),
                    layer,
                    label.clone(),
                    Some("component drill".into()),
                    loc.clone(),
                );
            }
            if (p.hole_width - p.hole_height).abs() > EPS {
                c[14].measure(
                    p.hole_width.min(p.hole_height),
                    "plated_drill",
                    label.clone(),
                    None,
                    loc.clone(),
                );
            }
        } else {
            let opening = expanded(land, expansion);
            for v in &project.board.vias {
                let measurement =
                    measure::land_round::<MaskOpening, Drill>(opening, [v.x, v.y], v.drill);
                if measurement.contained(EPS) {
                    continue;
                }
                c[6].measure(
                    measurement.signed_gap().canvas().max(0.),
                    side(*back),
                    v.id.clone(),
                    Some(label.clone()),
                    IssueLocation::default()
                        .with_via(&v.id)
                        .with_point(v.x, v.y),
                );
            }
            for (q, _) in electrical
                .iter()
                .filter(|(q, _)| q.plated && (q.hole_width - q.hole_height).abs() < EPS)
            {
                c[5].measure(
                    measure::land_gap::<Copper, Copper>(land, Land::from_pad(q))
                        .canvas()
                        .max(0.),
                    side(*back),
                    pad_label(q),
                    Some(label.clone()),
                    loc.clone(),
                );
            }
        }
    }
    // JLCDFM keeps separately emitted strokes distinct for mask recognition;
    // collinear merging changes the connected-stem coupon's classification.
    let mask_tracks = raw_outer_tracks(project);
    let (mask_comparison_scope, reference_checks) =
        mask::evaluate(project, library, pads, &mask_tracks, &mut c[8]);
    let components: Vec<_> = electrical
        .iter()
        .filter(|(p, _)| p.plated && p.hole_width > 0. && p.hole_height > 0.)
        .collect();
    let mut holes: Vec<DrillFeature> = pads
        .iter()
        .filter(|(p, _)| (p.plated || p.npth) && p.hole_width > 0. && p.hole_height > 0.)
        .map(|(p, _)| DrillFeature {
            land: hole(p),
            label: pad_label(p),
            location: pad_location(p),
            plated: p.plated && !p.npth,
            net: p.net.clone(),
        })
        .collect();
    for v in &project.board.vias {
        let loc = IssueLocation::default()
            .with_via(&v.id)
            .with_point(v.x, v.y);
        for layer in ["front_copper", "back_copper"] {
            c[4].measure(
                measure::via_annular_width(v.diameter, v.drill).canvas(),
                layer,
                v.id.clone(),
                Some("via drill".into()),
                loc.clone(),
            );
        }
        for (p, _) in &components {
            c[16].measure(
                measure::land_round::<Drill, Drill>(hole(p), [v.x, v.y], v.drill)
                    .signed_gap()
                    .canvas(),
                "plated_drill",
                v.id.clone(),
                Some(pad_label(p)),
                loc.clone(),
            );
        }
        holes.push(DrillFeature {
            land: Land::new(v.x, v.y, v.drill, v.drill, "circle", 0., 0.),
            label: v.id.clone(),
            location: loc,
            plated: true,
            net: v.net_name.clone(),
        });
    }
    for (i, (p, _)) in components.iter().enumerate() {
        for (q, _) in &components[i + 1..] {
            c[15].measure(
                measure::land_gap::<Drill, Drill>(hole(p), hole(q)).canvas(),
                "plated_drill",
                pad_label(p),
                Some(pad_label(q)),
                pad_location(p),
            );
        }
    }
    let filled = crate::common::pour_geometry::with_board_copper(project, pads, &pours);
    copper::evaluate_pads(project, pads, pours, &mut c[2]);
    for h in holes.iter().filter(|h| h.plated) {
        for t in &tracks {
            let gap = measure::land_stroke_gap::<Drill, Copper>(h.land, t.a, t.b, t.width).canvas();
            if gap > EPS && gap <= 5.0 + EPS {
                if h.net.is_some() && h.net == t.net {
                    // The actual short corridor must be copper-filled. Merely
                    // sharing a net or a distant island is not sufficient.
                    let (a, b) = h.land.line_pair((t.a[0], t.a[1]), (t.b[0], t.b[1]));
                    let bridge = core_rs::BoardTrace {
                        bulge: 0.0,
                        id: String::new(),
                        x1: a.0,
                        y1: a.1,
                        x2: b.0,
                        y2: b.1,
                        width: 0.002,
                        layer: t.layer.clone(),
                        net_name: t.net.clone(),
                    };
                    if filled.iter().any(|r| {
                        r.layer == t.layer
                            && Some(&r.net_name) == h.net.as_ref()
                            && r.covers_trace(&bridge)
                    }) {
                        continue;
                    }
                }
                c[3].measure(
                    gap,
                    &t.layer,
                    h.label.clone(),
                    Some(t.id.clone()),
                    h.location.clone(),
                );
            }
        }
    }
    // Mask union uses true rounded contours and explicit windows; bounding-box
    // masks would create false bridges at rounded corners and compound pads.
    for back in [false, true] {
        let mut openings: Vec<_> = pads
            .iter()
            .filter(|(p, b)| p.plated || *b == back)
            .map(|(p, _)| crate::board::MaskOpening::Polygon {
                points: expanded(
                    Land::from_pad(p),
                    crate::board::part_mask_expansion(&project.board, p.component_path.as_deref()),
                )
                .contour(0.),
            })
            .collect();
        for g in &project.board.mask_graphics {
            let physical = crate::common::board_artwork::physical_layer(
                project,
                g.owner_part_id.as_deref(),
                &format!("{}_mask", g.side),
            );
            if physical != if back { "back_mask" } else { "front_mask" } {
                continue;
            }
            if let Some(points) = crate::common::board_artwork::mask_points(project, library, g) {
                if g.filled {
                    openings.push(crate::board::MaskOpening::Polygon {
                        points: points.clone(),
                    });
                } else {
                    for ab in points.windows(2) {
                        openings.push(crate::board::MaskOpening::Polygon {
                            points: crate::common::board_artwork::capsule(ab[0], ab[1], g.width),
                        });
                    }
                }
                if points.len() > 4 {
                    c[9].warning(
                        mask_side(back),
                        g.id.clone(),
                        IssueLocation::default().with_point(points[0][0], points[0][1]),
                    );
                }
            }
        }
        for text in project.board.texts.iter().filter(|t| !t.hidden) {
            let layer = crate::common::board_artwork::physical_layer(
                project,
                text.owner_part_id.as_deref(),
                &text.layer,
            );
            if layer != if back { "back_mask" } else { "front_mask" } {
                continue;
            }
            for stroke in crate::common::board_artwork::text_strokes(project, library, text) {
                for ab in stroke.points.windows(2) {
                    openings.push(crate::board::MaskOpening::Polygon {
                        points: crate::common::board_artwork::capsule(ab[0], ab[1], stroke.width),
                    });
                }
            }
        }
        let regions = crate::common::board_artwork::mask_union(&openings);
        let boxes: Vec<_> = regions.iter().map(|r| bounds(&r.outline)).collect();
        for (i, r) in regions.iter().enumerate() {
            for (j, q) in regions[i + 1..].iter().enumerate() {
                let j = i + j + 1;
                if bbox_gap(boxes[i], boxes[j]) > 3.0 + EPS {
                    continue;
                }
                let gap = region_gap(r, q);
                c[7].measure(
                    gap,
                    mask_side(back),
                    format!("mask island {}", i + 1),
                    Some(format!("mask island {}", j + 1)),
                    IssueLocation::default().with_point(r.outline[0][0], r.outline[0][1]),
                );
            }
        }
    }
    c[10].coverage = if project
        .board
        .soldermask_expansion
        .is_some_and(|e| !e.is_finite() || e < 0.)
    {
        "unavailable"
    } else {
        "model_invariant"
    }
    .into();
    let resolved = resolve_board_pads(project, library);
    for s in crate::board::build_board_silk(project, library, &resolved) {
        let layer = if s.side == "back" {
            "back_silkscreen"
        } else {
            "front_silkscreen"
        };
        c[13].measure(
            s.width,
            layer,
            s.part_id.clone(),
            None,
            s.points
                .first()
                .map(|p| IssueLocation::default().with_point(p[0], p[1]))
                .unwrap_or_default(),
        );
        for segment in s.points.windows(2) {
            measure_silk_clearances(
                &mut c,
                [segment[0], segment[1]],
                s.width,
                layer,
                &s.part_id,
                &electrical,
                &holes,
            );
        }
    }
    if let Some(outline) = board_outline_polygon(&project.board) {
        for t in &tracks {
            let inside = point_in_polygon(t.a[0], t.a[1], &outline)
                && point_in_polygon(t.b[0], t.b[1], &outline);
            let d = (0..outline.len())
                .map(|i| segment_gap(t.a, t.b, outline[i], outline[(i + 1) % outline.len()]))
                .fold(f64::INFINITY, f64::min)
                - t.width / 2.;
            c[17].measure(
                if inside { d } else { -d.abs() },
                &t.layer,
                t.id.clone(),
                None,
                IssueLocation::default()
                    .with_trace(&t.id)
                    .with_point(t.a[0], t.a[1]),
            );
        }
        for (p, back) in &electrical {
            let land = Land::from_pad(p);
            let inside = point_in_polygon(p.cx, p.cy, &outline);
            let d = (0..outline.len())
                .map(|i| {
                    measure::land_stroke_gap::<Copper, BoardEdge>(
                        land,
                        outline[i],
                        outline[(i + 1) % outline.len()],
                        0.,
                    )
                    .canvas()
                })
                .fold(f64::INFINITY, f64::min);
            c[18].measure(
                if inside { d } else { -d.abs() },
                side(*back),
                pad_label(p),
                None,
                pad_location(p),
            );
        }
    } else {
        c[17].coverage = "unavailable".into();
        c[18].coverage = "unavailable".into();
    }
    for (id, group, label, note) in [
        (
            "acute_corner",
            "routing",
            "鋭角",
            "最終銅合成のJLCDFM固有認識は未対応。製造判定側の鋭角検査を継続。",
        ),
        (
            "bga_pad",
            "routing",
            "BGAパッド",
            "パッケージ認識と独自の注意喚起条件は未検証。",
        ),
        (
            "via_in_pad",
            "routing",
            "パッド内ビア",
            "JLCDFMの対象認識は未検証。POFV工程確認は製造判定に必ず残す。",
        ),
        (
            "fiducial",
            "routing",
            "フィデューシャル",
            "JLCDFM固有の認識条件は未検証。",
        ),
        (
            "dangling_trace",
            "routing",
            "未接続配線端",
            "JLCDFM固有のプリミティブ連結条件は未対応。電気DRCは独立して継続。",
        ),
        (
            "dangling_via",
            "drill",
            "未接続ビア",
            "実接続層数の製造判定を使用。JLCDFM互換の対象認識は未検証。",
        ),
        (
            "missing_pth",
            "drill",
            "PTH欠落",
            "パッドとドリルのGerber認識照合は未対応。既存ドリル出力ゲートを継続。",
        ),
        (
            "short_slot",
            "drill",
            "短い長穴",
            "JLCDFM固有の短穴条件は未検証。長穴幅の段階判定は対応。",
        ),
    ] {
        c.push(Category::unavailable(id, group, label, note));
    }
    ComparisonReport{profile:"JLCDFM Built-in system rules (observed 2026-11-03; primitive calibration v12; approximate)",project_id:project.id.clone(),
        color_silk_problems:project.board.color_silk.as_ref().map(|s|s.problems(project.board.layer_count)),
        input_sha256:format!("{:x}",hash.finalize()),approximate:true,affects_fabrication_gate:false,sample_limit_per_layer:SAMPLE_LIMIT,
        dedicated_mask_graphics:project.board.mask_graphics.len(),mask_comparison_scope,reference_checks,notes:vec![
            "比較値はJLCPCBの製造最小値・発注承認とは異なります。製造判定とPOFV確認は独立して保持します。".into(),
            "Danger/Warning/Goodは実画面の閾値。JLCDFMの非公開な対象認識・重複排除まで同一ではありません。".into(),
            "各項目/層で低い値から50件を表示し、表示件数と計測件数を分けます。未対応を合格0件として扱いません。".into(),
            "JLCDFMでは同一Gerberの再解析で同距離候補の表示順・上限内の採用対象が変わる例を確認。判定・距離・対象認識・表示選択を分けて照合し、同値候補は省略分も確認できます。".into(),
            "近傍距離は比較側の検索範囲です。範囲外や内層を合格とみなさず、電気DRCで別途検査します。".into(),
            "既存の64ケース・64件表示上限試験に加え、配線・穴・レジスト・シルク96条件をJLCDFMで解析。配線間隔0.254 mmの除外、線幅/環状幅の境界包含、丸銅箔の側面/角認識を校正。全項目の一致を意味しません。".into(),
            "ランド間隔は追加39条件で対象の有無・判定・距離を照合。0.40mmを含み0.45mmを除く範囲まで観察し、ビア銅箔と重複フラッシュ、同層の測定経路を遮る銅箔を比較に反映。厳密な検索境界と一般の複合形状認識は未確定です。".into(),
            "穴間隔・シルク対穴の閾値ちょうどには未一致が残ります。丸め表示だけから内部距離や境界判定を断定しません。環状幅の検索上限と一般的な斜め方向の丸銅箔認識も近似です。".into(),
            "合成/任意図形の開口はJLCDFMの物体認識と未照合。参考距離候補はDanger/Warning/Goodや製造ブロックへ加算しません。未検証は合格でも修正必須でもありません。".into(),
        ],categories:c.into_iter().map(Category::finish).collect()}
}

pub(crate) async fn compare_board(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let project = {
        let projects = state.projects.read().await;
        projects.get(&id).cloned()
    };
    let Some(project) = project else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    let library = state.project_footprints(&project).await;
    match tokio::task::spawn_blocking(move || compare(&project, &library)).await {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: format!("DFM comparison failed: {error}"),
            }),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_rs::{BoardTrace, BoardVia};
    fn pad(pin: &str, x: f64, y: f64) -> GerberFlash {
        GerberFlash {
            angle: 0.,
            refdes: "U1".into(),
            component_path: Some("/top/c/u1".into()),
            pin: pin.into(),
            net: Some(pin.into()),
            mechanical: false,
            cx: x,
            cy: y,
            w: 4.,
            h: 4.,
            shape: "roundrect".into(),
            roundrect_rratio: 0.25,
            plated: false,
            npth: false,
            hole_width: 0.,
            hole_height: 0.,
            hole_angle: 0.,
        }
    }
    fn track(id: &str, a: [f64; 2], b: [f64; 2]) -> BoardTrace {
        BoardTrace {
            bulge: 0.0,
            id: id.into(),
            x1: a[0],
            y1: a[1],
            x2: b[0],
            y2: b[1],
            width: 1.5,
            layer: "front_copper".into(),
            net_name: Some(id.into()),
        }
    }
    fn category<'a>(r: &'a ComparisonReport, id: &str) -> &'a Category {
        r.categories.iter().find(|c| c.id == id).unwrap()
    }
    #[test]
    fn observed_mil_bands_have_exact_boundaries_and_do_not_change_gate() {
        let b = Ranges::mil(4., 6., 8.);
        assert_eq!(b.band(0.10), Band::Danger);
        assert_eq!(b.band(0.1016), Band::Warning);
        assert_eq!(b.band(0.1524), Band::Good);
        assert_eq!(b.observed_mil, Some([4., 6., 8.]));
        assert_eq!(Ranges::mm(2.03, 3.05).band(2.5), Band::Warning);
        let p = Project::new("bands");
        let before = serde_json::to_value(&p).unwrap();
        let r = compare(&p, &HashMap::new());
        assert!(!r.affects_fabrication_gate);
        assert!(r.approximate);
        assert_eq!(serde_json::to_value(&p).unwrap(), before);
    }
    #[test]
    fn per_layer_worst_fifty_preserves_uncapped_counts() {
        let mut c = Category::new(
            "test",
            "routing",
            "test",
            Some(Ranges::mil(4., 6., 8.)),
            "test",
        );
        for layer in ["front_copper", "back_copper"] {
            for i in 0..70 {
                c.measure(
                    i as f64 / 100.,
                    layer,
                    format!("v{i}"),
                    None,
                    IssueLocation::default(),
                );
            }
        }
        let c = c.finish();
        assert_eq!(c.total.as_ref().unwrap().danger, 140);
        assert_eq!(c.displayed.as_ref().unwrap().danger, 100);
        assert_eq!(c.layers.len(), 2);
        assert!(c
            .layers
            .iter()
            .all(|l| l.measured_count == 70 && l.samples.len() == 50 && l.truncated));
        assert!(c.layers.iter().all(|l| l.samples[0].value_mm == Some(0.)));
    }
    #[test]
    fn equal_measurements_on_distinct_physical_locations_are_retained() {
        let mut c = Category::new(
            "test",
            "routing",
            "test",
            Some(Ranges::mil(4., 6., 8.)),
            "test",
        );
        c.measure(
            1.,
            "front_copper",
            "same pin".into(),
            None,
            IssueLocation::default().with_point(0., 0.),
        );
        c.measure(
            1.,
            "front_copper",
            "same pin".into(),
            None,
            IssueLocation::default().with_point(20., 0.),
        );
        assert_eq!(c.finish().total.unwrap().danger, 2);
    }
    #[test]
    fn display_cap_exposes_omitted_exact_ties_without_changing_counts() {
        let mut c = Category::new(
            "test",
            "mask",
            "test",
            Some(Ranges::mil(3., 6., 8.)),
            "test",
        );
        for i in 0..48 {
            c.measure(
                1.,
                "front_mask",
                format!("warning{i}"),
                None,
                IssueLocation::default(),
            );
        }
        for i in 0..4 {
            c.measure(
                1.75,
                "front_mask",
                format!("tie{i}"),
                None,
                IssueLocation::default(),
            );
        }
        // Same displayed 0.18 mm is insufficient: this physically different
        // measurement must not enter the exact numerical tie cohort.
        c.measure(
            1.7500001,
            "front_mask",
            "near".into(),
            None,
            IssueLocation::default(),
        );
        let c = c.finish();
        assert_eq!(
            c.total.unwrap(),
            Counts {
                danger: 0,
                warning: 48,
                good: 5
            }
        );
        assert_eq!(
            c.displayed.unwrap(),
            Counts {
                danger: 0,
                warning: 48,
                good: 2
            }
        );
        let l = &c.layers[0];
        let t = l.display_cutoff_tie.as_ref().unwrap();
        assert_eq!(
            (t.eligible_count, t.shown_count, t.omitted_count),
            (4, 2, 2)
        );
        assert_eq!(t.candidates.len(), 4);
        assert!(!t.candidates_truncated);
        assert!(t.candidates.iter().all(|m| m.object_a.starts_with("tie")));
        assert_eq!(l.samples.len(), 50);
    }
    #[test]
    fn cutoff_tie_reports_its_own_bounded_candidate_list() {
        let mut c = Category::new(
            "test",
            "mask",
            "test",
            Some(Ranges::mil(3., 6., 8.)),
            "test",
        );
        for i in 0..150 {
            c.measure(
                1.75,
                "front_mask",
                format!("p{i}"),
                None,
                IssueLocation::default(),
            );
        }
        let c = c.finish();
        let t = c.layers[0].display_cutoff_tie.as_ref().unwrap();
        assert_eq!(
            (t.eligible_count, t.shown_count, t.omitted_count),
            (150, 50, 100)
        );
        assert_eq!(t.candidates.len(), 50);
        assert!(t.candidates_truncated);
        assert_eq!(c.total.unwrap().good, 150);
    }
    #[test]
    fn physical_parallel_lines_merge_without_counting_corners_or_centrelines() {
        let mut p = Project::new("lines");
        p.board.traces = vec![
            track("a", [0., 0.], [10., 0.]),
            track("b", [10., 0.], [20., 0.]),
            track("c", [0., 2.5], [20., 2.5]),
            track("corner", [30., -20.], [30., 20.]),
        ];
        p.board.traces[1].net_name = Some("a".into());
        assert_eq!(merge_tracks(&p).len(), 3);
        let r = compare(&p, &HashMap::new());
        let c = category(&r, "trace_spacing");
        assert_eq!(
            c.total,
            Some(Counts {
                danger: 1,
                warning: 0,
                good: 0
            })
        );
        assert!((c.layers[0].samples[0].value_mm.unwrap() - 0.10).abs() < 1e-12);
    }
    #[test]
    fn separated_collinear_spans_keep_distinct_source_ids() {
        let mut p = Project::new("spans");
        p.board.traces = vec![
            track("a", [0., 0.], [10., 0.]),
            track("b", [20., 0.], [30., 0.]),
        ];
        p.board.traces[1].net_name = Some("a".into());
        let t = merge_tracks(&p);
        assert_eq!(t.len(), 2);
        assert_ne!(t[0].id, t[1].id);
    }
    #[test]
    fn via_and_slot_bands_are_not_manufacturer_acceptance_limits() {
        let mut p = Project::new("drills");
        p.board.layer_count = 8;
        p.board.vias.push(BoardVia {
            id: "vip".into(),
            x: 100.,
            y: 100.,
            diameter: 3.5,
            drill: 2.,
            net_name: Some("N".into()),
            stack: None,
        });
        let mut slot = pad("SH", 0., 0.);
        slot.plated = true;
        slot.w = 12.;
        slot.h = 24.;
        slot.hole_width = 6.;
        slot.hole_height = 17.;
        slot.hole_angle = 90.;
        let r = compare_geometry(&p, &HashMap::new(), &[(slot, false)]);
        assert_eq!(
            category(&r, "annular_ring")
                .displayed
                .as_ref()
                .unwrap()
                .danger,
            2
        );
        assert_eq!(
            category(&r, "annular_ring")
                .displayed
                .as_ref()
                .unwrap()
                .good,
            0 // The 0.30-mm slot ring is outside the comparison window.
        );
        assert_eq!(
            category(&r, "slot_width")
                .displayed
                .as_ref()
                .unwrap()
                .danger,
            1
        );
        assert!(!r.affects_fabrication_gate);
        assert!((hole(&pad("probe", 0., 0.)).x).abs() < EPS);
    }
    #[test]
    fn rounded_mask_corners_are_not_axis_aligned_bounding_boxes() {
        let p = Project::new("mask-corners");
        let pads = vec![(pad("1", 0., 0.), false), (pad("2", 4.6, 4.6), false)];
        let mut p = p;
        p.board.soldermask_expansion = Some(0.);
        let r = compare_geometry(&p, &HashMap::new(), &pads);
        let c = category(&r, "mask_bridge");
        assert_eq!(
            c.total,
            Some(Counts {
                danger: 0,
                warning: 0,
                good: 1
            })
        );
        assert!(c.layers[0].samples[0].value_mm.unwrap() > 0.16);
    }
    #[test]
    fn overlapping_compound_windows_merge_and_one_to_one_is_not_negative() {
        let mut p = Project::new("compound");
        p.board.soldermask_expansion = Some(0.);
        let pads = vec![(pad("1", 0., 0.), false), (pad("1", 2., 0.), false)];
        let r = compare_geometry(&p, &HashMap::new(), &pads);
        assert_eq!(category(&r, "mask_bridge").total, Some(Counts::default()));
        assert_eq!(category(&r, "negative_mask").total, Some(Counts::default()));
        assert_eq!(category(&r, "negative_mask").coverage, "model_invariant");
    }
    #[test]
    fn unavailable_checks_are_never_reported_as_zero_passes() {
        let r = compare(&Project::new("coverage"), &HashMap::new());
        let c = category(&r, "bga_pad");
        assert_eq!(c.coverage, "unavailable");
        assert!(c.total.is_none());
        assert!(c.displayed.is_none());
        assert!(
            category(&r, "trace_edge").total.is_none(),
            "missing outline must be unavailable"
        );
    }
    #[test]
    fn rotated_slots_use_the_actual_major_axis() {
        let mut p = pad("slot", 20., 30.);
        p.hole_width = 6.;
        p.hole_height = 17.;
        p.hole_angle = 90.;
        let h = hole(&p);
        assert!(h.point_sdf(20., 38.) < 0.);
        assert!(h.point_sdf(28., 30.) > 0.);
    }
    #[test]
    fn mask_bridge_measures_hole_boundaries_inside_a_compound_region() {
        let ring = crate::board::MaskRegion {
            outline: vec![[0., 0.], [20., 0.], [20., 20.], [0., 20.]],
            holes: vec![vec![[5., 5.], [15., 5.], [15., 15.], [5., 15.]]],
        };
        let island = crate::board::MaskRegion {
            outline: vec![[6., 6.], [8., 6.], [8., 8.], [6., 8.]],
            holes: vec![],
        };
        assert!((region_gap(&ring, &island) - 1.).abs() < EPS);
    }
    #[test]
    fn nonplated_holes_are_not_plated_clearance_samples() {
        let mut p = Project::new("npth");
        p.board.traces = vec![track("near", [0., 4.], [20., 4.])];
        let mut h = pad("peg", 10., 0.);
        h.npth = true;
        h.hole_width = 6.;
        h.hole_height = 6.;
        let r = compare_geometry(&p, &HashMap::new(), &[(h, false)]);
        assert_eq!(category(&r, "pth_trace").total, Some(Counts::default()));
    }
    #[test]
    fn copper_filled_local_corridor_is_not_a_separate_hole_to_track_gap() {
        let mut p = Project::new("filled-hole");
        let mut t = track("near", [0., 3.], [20., 3.]);
        t.net_name = Some("N".into());
        p.board.traces.push(t);
        p.board.vias.push(BoardVia {
            id: "v".into(),
            x: 0.,
            y: 0.,
            diameter: 4.,
            drill: 2.,
            net_name: Some("N".into()),
            stack: None,
        });
        let r = compare(&p, &HashMap::new());
        assert_eq!(category(&r, "pth_trace").total.as_ref().unwrap().danger, 1);
        p.board.zones.push(core_rs::BoardZone {
            id: "fill".into(),
            layer: "front_copper".into(),
            net_name: "N".into(),
            outline: vec![[-10., -10.], [30., -10.], [30., 10.], [-10., 10.]],
            clearance: 0.,
            edge_clearance: 0.,
            thermal_relief: false,
            spoke_width: 2.,
        });
        let r = compare(&p, &HashMap::new());
        assert_eq!(category(&r, "pth_trace").total, Some(Counts::default()));
    }

    fn mask_window(id: &str, side: &str, points: Vec<[f64; 2]>) -> core_rs::BoardMaskGraphic {
        core_rs::BoardMaskGraphic {
            id: id.into(),
            side: side.into(),
            owner_part_id: None,
            points,
            filled: true,
            width: 0.,
        }
    }
    fn mask_test_board() -> (Project, GerberFlash) {
        let mut p = Project::new("mask-recognition");
        p.board.soldermask_expansion = Some(0.);
        let mut land = pad("1", 0., 0.);
        land.w = 3.5;
        land.h = 3.5;
        land.shape = "circle".into();
        p.board
            .traces
            .push(track("foreign", [-4., 3.75], [4., 3.75]));
        (p, land)
    }
    #[test]
    fn enclosing_authored_region_does_not_create_phantom_flash_warning() {
        let (mut p, land) = mask_test_board();
        p.board.mask_graphics.push(mask_window(
            "arbitrary-name",
            "front",
            Land::new(0., 0., 5., 5., "circle", 0., 0.).contour(0.),
        ));
        let original = serde_json::to_value(&p).unwrap();
        let r = compare_geometry(&p, &HashMap::new(), &[(land, false)]);
        assert_eq!(
            r.mask_comparison_scope
                .overlapping_aperture_windows_unverified,
            1
        );
        assert_eq!(category(&r, "mask_trace").total, Some(Counts::default()));
        let reference = &r.reference_checks[0];
        assert_eq!(reference.total_candidates, 1);
        assert!((reference.minimum_gap_mm.unwrap() - 0.05).abs() < 1e-7);
        assert_eq!(
            reference.layers[0].samples[0].mapped_pad.as_deref(),
            Some("U1.1")
        );
        assert!(!reference.affects_fabrication_gate && !reference.automatic_reroute_required);
        assert!(!r.mask_comparison_scope.external_object_match_verified);
        let sample = serde_json::to_value(&reference.layers[0].samples[0]).unwrap();
        assert!(sample.get("band").is_none() && sample.get("severity").is_none());
        assert_eq!(serde_json::to_value(&p).unwrap(), original);
    }
    #[test]
    fn disjoint_or_opposite_side_region_keeps_valid_single_aperture_measurement() {
        for (side, offset) in [("front", 20.), ("back", 0.)] {
            let (mut p, land) = mask_test_board();
            p.board.mask_graphics.push(mask_window(
                "window",
                side,
                Land::new(offset, offset, 5., 5., "circle", 0., 0.).contour(0.),
            ));
            let r = compare_geometry(&p, &HashMap::new(), &[(land, false)]);
            assert_eq!(
                r.mask_comparison_scope
                    .overlapping_aperture_windows_unverified,
                0
            );
            assert_eq!(
                category(&r, "mask_trace").total.as_ref().unwrap().warning,
                1
            );
            assert_eq!(r.reference_checks[0].total_candidates, 0);
        }
    }
    #[test]
    fn partial_overlap_is_also_unverified_instead_of_using_an_internal_flash_edge() {
        let (mut p, land) = mask_test_board();
        p.board.mask_graphics.push(mask_window(
            "partial",
            "front",
            vec![[1., -1.], [5., -1.], [5., 1.], [1., 1.]],
        ));
        p.board.traces[0] = track("foreign", [3., 2.5], [7., 2.5]);
        let r = compare_geometry(&p, &HashMap::new(), &[(land, false)]);
        assert_eq!(
            r.mask_comparison_scope
                .overlapping_aperture_windows_unverified,
            1
        );
        assert_eq!(category(&r, "mask_trace").total, Some(Counts::default()));
        assert_eq!(r.reference_checks[0].total_candidates, 1);
        assert!((r.reference_checks[0].minimum_gap_mm.unwrap() - 0.075).abs() < 1e-7);
    }
    #[test]
    fn compound_same_pin_region_uses_export_merge_and_is_not_two_flash_warnings() {
        let mut p = Project::new("compound-region");
        p.board.soldermask_expansion = Some(0.);
        p.board.traces.push(track("foreign", [-4., 3.5], [6., 3.5]));
        let r = compare_geometry(
            &p,
            &HashMap::new(),
            &[(pad("1", 0., 0.), false), (pad("1", 2., 0.), false)],
        );
        assert_eq!(r.mask_comparison_scope.compound_pad_groups, 1);
        assert_eq!(r.mask_comparison_scope.region_windows, 1);
        assert_eq!(r.mask_comparison_scope.single_aperture_windows, 0);
        assert_eq!(category(&r, "mask_trace").total, Some(Counts::default()));
        assert_eq!(r.reference_checks[0].total_candidates, 1);
        assert_eq!(
            r.reference_checks[0].layers[0].samples[0].source_kind,
            "compound_pad_region"
        );
    }
    #[test]
    fn mapped_same_net_region_is_not_a_foreign_trace_candidate() {
        let (mut p, land) = mask_test_board();
        p.board.traces[0].net_name = land.net.clone();
        p.board.mask_graphics.push(mask_window(
            "same-net",
            "front",
            Land::new(0., 0., 5., 5., "circle", 0., 0.).contour(0.),
        ));
        let r = compare_geometry(&p, &HashMap::new(), &[(land, false)]);
        assert_eq!(r.reference_checks[0].total_candidates, 0);
        assert_eq!(
            r.mask_comparison_scope
                .overlapping_aperture_windows_unverified,
            1
        );
    }
    #[test]
    fn unmapped_mask_region_overlap_is_preserved_as_ungraded_geometry() {
        let mut p = Project::new("unmapped-region");
        p.board.traces.push(track("foreign", [-1., 0.], [1., 0.]));
        p.board.mask_graphics.push(mask_window(
            "unmapped",
            "front",
            vec![[-3., -3.], [3., -3.], [3., 3.], [-3., 3.]],
        ));
        let r = compare_geometry(&p, &HashMap::new(), &[]);
        let reference = &r.reference_checks[0];
        assert_eq!(reference.total_candidates, 1);
        assert_eq!(reference.minimum_gap_mm, Some(0.));
        assert!(reference.layers[0].samples[0].mapped_pad.is_none());
        assert_eq!(reference.classification, "reference_geometry_only");
        assert!(!reference.affects_fabrication_gate && !reference.automatic_reroute_required);
    }

    /// Replays a frozen project + its pinned footprints, without opening a DB or
    /// creating/restoring a live project. The exact exported files bind geometry.
    #[test]
    fn pad_spacing_uses_physical_copper_instead_of_schematic_net_equality() {
        let mut p = Project::new("pad-via-copper");
        let mut land = pad("1", 0., 0.);
        land.w = 5.6;
        land.h = 6.2;
        land.roundrect_rratio = 0.25;
        p.board.vias.push(BoardVia {
            id: "via".into(),
            x: 5.55,
            y: 0.,
            diameter: 3.5,
            drill: 2.,
            net_name: land.net.clone(),
            stack: None,
        });
        let r = compare_geometry(&p, &HashMap::new(), &[(land.clone(), false)]);
        assert_eq!(
            category(&r, "pad_spacing").total.as_ref().unwrap().danger,
            1
        );
        // An unlabeled physical bridge must suppress the geometry-only slit,
        // even if the schematic labels differ; native electrical DRC is separate.
        p.board.vias[0].net_name = Some("different".into());
        let mut t = track("bridge", [0., 0.], [5.55, 0.]);
        t.width = 1.5;
        t.net_name = None;
        p.board.traces.push(t);
        let r = compare_geometry(&p, &HashMap::new(), &[(land, false)]);
        assert_eq!(category(&r, "pad_spacing").total, Some(Counts::default()));
        assert!(!r.affects_fabrication_gate);
    }

    #[test]
    fn coincident_bga_pad_and_via_are_one_emitted_pad_object() {
        let mut p = Project::new("coincident-copper");
        let mut land = pad("1", 0., 0.);
        land.w = 3.5;
        land.h = 3.5;
        land.shape = "circle".into();
        for (id, x) in [("vip", 0.), ("neighbor", 6.)] {
            p.board.vias.push(BoardVia {
                id: id.into(),
                x,
                y: 0.,
                diameter: 3.5,
                drill: 2.,
                net_name: None,
                stack: None,
            });
        }
        let r = compare_geometry(&p, &HashMap::new(), &[(land, false)]);
        let c = category(&r, "pad_spacing");
        assert_eq!(
            c.total,
            Some(Counts {
                danger: 0,
                warning: 0,
                good: 2
            })
        );
        assert_eq!(c.layers.len(), 2);
    }

    #[test]
    fn larger_round_pad_retains_the_observed_corner_in_pad_spacing() {
        let mut p = Project::new("round-pad-witness");
        let mut land = pad("1", 0., 0.);
        land.w = 8.;
        land.h = 9.5;
        land.roundrect_rratio = 0.25;
        p.board.vias.push(BoardVia {
            id: "via".into(),
            x: 7.25,
            y: 4.4,
            diameter: 3.5,
            drill: 2.,
            net_name: None,
            stack: None,
        });
        let r = compare_geometry(&p, &HashMap::new(), &[(land, false)]);
        let c = category(&r, "pad_spacing");
        assert_eq!(
            c.total,
            Some(Counts {
                danger: 0,
                warning: 0,
                good: 1
            })
        );
        assert!((c.layers[0].samples[0].value_mm.unwrap() - 0.17531808983532438).abs() < 1e-9);
    }

    #[test]
    fn routing_coupon_matches_all_spacing_and_width_bands() {
        let mut p = Project::new("routing-coupon");
        for (i, gap) in [
            0.07, 0.1015, 0.1016, 0.1017, 0.1523, 0.1524, 0.1525, 0.2031, 0.2032, 0.2033, 0.25,
            0.2539, 0.254, 0.2541, 0.3, 0.5,
        ]
        .into_iter()
        .enumerate()
        {
            let x = 80. + (i % 6) as f64 * 160.;
            let y = 80. + (i / 6) as f64 * 160.;
            for (k, yy) in [y, y + (0.15 + gap) * 10.].into_iter().enumerate() {
                let mut t = track(&format!("gap{}-{k}", i + 1), [x - 20., yy], [x + 20., yy]);
                t.width = 1.5;
                p.board.traces.push(t);
            }
        }
        for (i, width) in [0.07, 0.1015, 0.1016, 0.12, 0.127, 0.15, 0.2, 0.21]
            .into_iter()
            .enumerate()
        {
            let x = 80. + ((i + 16) % 6) as f64 * 160.;
            let y = 80. + ((i + 16) / 6) as f64 * 160.;
            let mut t = track(&format!("width{}", i + 17), [x - 20., y], [x + 20., y]);
            t.width = width * 10.;
            p.board.traces.push(t);
        }
        let r = compare(&p, &HashMap::new());
        assert_eq!(
            category(&r, "trace_spacing").total,
            Some(Counts {
                danger: 2,
                warning: 3,
                good: 7
            })
        );
        assert_eq!(
            category(&r, "trace_width").total,
            Some(Counts {
                danger: 3,
                warning: 2,
                good: 35
            })
        );
        let samples = &category(&r, "trace_spacing").layers[0].samples;
        assert!(samples.iter().all(|m| m.value_mm.unwrap() < 0.254));
        assert!(samples
            .iter()
            .any(|m| (m.value_mm.unwrap() - 0.2539).abs() < 1e-9));
        assert!(!r.affects_fabrication_gate);
    }

    #[test]
    fn calibrated_width_boundaries_and_clearance_windows_stay_separate() {
        for (id, limits) in [
            ("trace_width", [4., 5., 8.]),
            ("annular_ring", [4., 6., 8.]),
            ("silk_width", [4., 6., 8.]),
        ] {
            let range = Ranges::mil_inclusive(limits[0], limits[1], limits[2]);
            assert_eq!(range.band(limits[0] * MIL), Band::Danger, "{id}");
            assert_eq!(range.band(limits[1] * MIL), Band::Warning, "{id}");
            assert_eq!(range.band(limits[1] * MIL + 0.0001), Band::Good, "{id}");
        }
        let r = compare(&Project::new("windows"), &HashMap::new());
        for id in ["trace_spacing", "silk_pad", "silk_hole", "pth_spacing"] {
            let template = category(&r, id);
            let mut c = Category::new(id, "test", "test", template.ranges, "");
            c.search_radius_mm = template.search_radius_mm;
            c.search_radius_inclusive = template.search_radius_inclusive;
            for (i, gap) in [0.25, 0.2539, 0.254, 0.2541, 0.5].into_iter().enumerate() {
                c.measure(
                    gap * 10.,
                    "test",
                    i.to_string(),
                    None,
                    IssueLocation::default(),
                );
            }
            assert_eq!(c.points.len(), 2, "{id}");
        }
    }

    #[test]
    fn silk_keeps_each_nearby_pad_and_hole_instead_of_only_nearest() {
        let mut r = compare(&Project::new("silk-neighbors"), &HashMap::new());
        let mut p1 = pad("1", 0., 0.);
        p1.w = 4.;
        p1.h = 4.;
        let mut p2 = pad("2", 8., 0.);
        p2.w = 4.;
        p2.h = 4.;
        let pads = [(p1, false), (p2, false)];
        let electrical = pads.iter().collect::<Vec<_>>();
        let holes = [0., 8.]
            .into_iter()
            .enumerate()
            .map(|(i, x)| DrillFeature {
                land: Land::new(x, 0., 3., 3., "circle", 0., 0.),
                label: format!("hole{i}"),
                location: IssueLocation::default(),
                plated: true,
                net: None,
            })
            .collect::<Vec<_>>();
        measure_silk_clearances(
            &mut r.categories,
            [[-2., 4.75], [10., 4.75]],
            1.5,
            "front_silkscreen",
            "silk",
            &electrical,
            &holes,
        );
        let c = category(&r, "silk_pad");
        assert_eq!(c.points.len(), 2);
        assert!(c
            .points
            .iter()
            .all(|m| (m.value_mm.unwrap() - 0.2).abs() < 1e-9));
        assert_eq!(category(&r, "silk_hole").points.len(), 2);
        measure_silk_clearances(
            &mut r.categories,
            [[-2., 0.], [10., 0.]],
            1.5,
            "front_silkscreen",
            "overlap",
            &electrical,
            &holes,
        );
        assert!(category(&r, "silk_pad")
            .points
            .iter()
            .filter(|m| m.object_a == "overlap")
            .all(|m| m.value_mm == Some(0.) && m.band == Band::Danger));
    }

    #[test]
    fn raw_silk_coupon_preserves_observed_bands_and_exposes_boundary_gaps() {
        // Raw emitted Gerber strokes, intentionally before the production
        // exporter's clipping; the external coupon used these exact strokes.
        let mut r = compare(&Project::new("raw-silk"), &HashMap::new());
        let widths = [0.05, 0.1015, 0.1016, 0.12, 0.127, 0.15, 0.1524, 0.2];
        for (i, w) in widths.into_iter().enumerate() {
            r.categories[13].measure(
                w * 10.,
                "front_silkscreen",
                format!("w{i}"),
                None,
                IssueLocation::default(),
            );
        }
        let gaps = [0.1, 0.1269, 0.127, 0.15, 0.1777, 0.1778, 0.25, 0.254];
        let mut pads = vec![];
        let mut holes = vec![];
        let mut strokes = vec![];
        for (i, g) in gaps.into_iter().enumerate() {
            let x = i as f64 * 160.;
            let mut p = pad(&format!("p{i}"), x, 0.);
            p.w = 12.;
            p.h = 8.;
            p.roundrect_rratio = 0.125;
            pads.push((p, false));
            strokes.push(([x - 5., 4. + 0.75 + g * 10.], [x + 5., 4. + 0.75 + g * 10.]));
            let x = x + 1600.;
            let mut p = pad(&format!("h{i}"), x, 0.);
            p.w = 6.;
            p.h = 6.;
            p.shape = "circle".into();
            p.plated = true;
            p.hole_width = 3.;
            p.hole_height = 3.;
            pads.push((p, false));
            holes.push(DrillFeature {
                land: Land::new(x, 0., 3., 3., "circle", 0., 0.),
                label: format!("h{i}"),
                location: IssueLocation::default(),
                plated: true,
                net: None,
            });
            strokes.push((
                [x - 5., 1.5 + 0.75 + g * 10.],
                [x + 5., 1.5 + 0.75 + g * 10.],
            ));
        }
        let electrical = pads.iter().collect::<Vec<_>>();
        for (i, (a, b)) in strokes.into_iter().enumerate() {
            r.categories[13].measure(
                1.5,
                "front_silkscreen",
                format!("s{i}"),
                None,
                IssueLocation::default(),
            );
            measure_silk_clearances(
                &mut r.categories,
                [a, b],
                1.5,
                "front_silkscreen",
                &format!("s{i}"),
                &electrical,
                &holes,
            );
        }
        let silk = r.categories.remove(13).finish();
        assert_eq!(
            silk.total,
            Some(Counts {
                danger: 3,
                warning: 20,
                good: 1
            })
        );
        // The vendor's exact-limit pad and hole clearances differ. Preserve
        // these known gaps rather than silently fitting its rounded labels.
        let pad = r.categories.remove(11).finish();
        assert_eq!(
            pad.total,
            Some(Counts {
                danger: 10,
                warning: 3,
                good: 2
            })
        ); // vendor 10/4/1
        let hole = r.categories.remove(11).finish();
        assert_eq!(
            hole.total,
            Some(Counts {
                danger: 2,
                warning: 3,
                good: 2
            })
        ); // vendor 3/3/1
    }

}
