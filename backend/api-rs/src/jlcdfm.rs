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

mod copper;
mod mask;

const EPS: f64 = 1e-7;
const SAMPLE_LIMIT: usize = 50;
const MIL: f64 = 0.0254;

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
    fn add(&mut self, b: Band) {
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
    fn mil(a: f64, b: f64, c: f64) -> Self {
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
fn display_cutoff_tie(points: &[Measurement]) -> Option<DisplayCutoffTie> {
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
    points: Vec<Measurement>,
}
impl Category {
    fn new(id: &str, group: &str, label: &str, ranges: Option<Ranges>, note: &str) -> Self {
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
    fn finish(mut self) -> Self {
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
fn side(back: bool) -> &'static str {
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
fn pad_label(p: &GerberFlash) -> String {
    format!("{}.{}", p.refdes, p.pin)
}
fn pad_location(p: &GerberFlash) -> IssueLocation {
    IssueLocation::default().with_point(p.cx, p.cy)
}
fn expanded(mut l: Land, e: f64) -> Land {
    if l.r > 0. || l.right_triangle {
        l.r += e;
    } else {
        l.hx += e;
        l.hy += e;
    }
    l
}
fn hole(p: &GerberFlash) -> Land {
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
fn ring(p: &GerberFlash) -> f64 {
    measure::component_annular_width(p).canvas()
}
#[derive(Clone)]
struct Track {
    id: String,
    layer: String,
    width: f64,
    a: [f64; 2],
    b: [f64; 2],
    net: Option<String>,
}
struct DrillFeature {
    land: Land,
    label: String,
    location: IssueLocation,
    plated: bool,
    net: Option<String>,
}
fn raw_outer_tracks(project: &Project) -> Vec<Track> {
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
fn merge_tracks(project: &Project) -> Vec<Track> {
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
fn segment_gap(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> f64 {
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

fn evaluate_trace_spacing(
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
fn parallel_overlap(t: &Track, u: &Track) -> bool {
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
fn region_gap(a: &crate::board::MaskRegion, b: &crate::board::MaskRegion) -> f64 {
    std::iter::once(&a.outline)
        .chain(&a.holes)
        .flat_map(|x| {
            std::iter::once(&b.outline)
                .chain(&b.holes)
                .map(move |y| polygon_gap(x, y))
        })
        .fold(f64::INFINITY, f64::min)
}

fn measure_silk_clearances(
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
fn compare_geometry(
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

