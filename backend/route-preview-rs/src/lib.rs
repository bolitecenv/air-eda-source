//! Existing manual-route geometry and grid search, shared by native API and WASM.
//! No I/O, project mutations, threads or browser-specific geometry implementation.
use serde::{Deserialize, Serialize};
pub mod astar;
pub mod bezier;
pub mod bus;
pub mod copper;
pub mod curve;
pub mod drag;
pub mod endpoints;
pub mod geometry;
pub mod grid;
pub mod interactive;
pub mod land;
pub mod layers;
pub mod via_clearance;
use geometry::*;
#[cfg(target_arch = "wasm32")]
mod wasm;
pub const ENGINE_BUILD: &str = env!("ROUTE_PREVIEW_BUILD");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Segment {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub bulge: f64,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}
fn is_zero(value: &f64) -> bool { *value == 0. }
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct OwnCopper {
    pub a: (f64, f64),
    pub b: (f64, f64),
    pub radius: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scene {
    pub keepouts: Vec<(CopperShape, f64)>,
    pub outline: Option<Vec<[f64; 2]>>,
    pub edge: f64,
    pub own_copper: Vec<OwnCopper>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    #[serde(default)]
    pub curve: Option<curve::Curve>,
    #[serde(default)]
    pub width: f64,
    pub engine_build: String,
    pub start: (f64, f64),
    pub start_pad_rect: Option<(f64, f64, f64, f64)>,
    pub scene: Scene,
    /// Same-net pads in native resolver order (including virtual anchors).
    #[serde(default)]
    pub pads: Vec<endpoints::Pad>,
    #[serde(default)]
    pub layer: String,
    /// Same-net vias and active-layer traces for local endpoint resolution.
    #[serde(default)]
    pub copper: endpoints::Copper,
    /// Single-via clearance obstacle scene for live preview & endpoint checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_clearance: Option<via_clearance::ViaClearanceScene>,
}
impl Snapshot {
    pub fn preview(&self, x: f64, y: f64) -> Option<Vec<Segment>> {
        if self.engine_build != ENGINE_BUILD || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let pad = endpoints::nearest_target_pad(
            self.pads.iter(),
            self.start,
            x,
            y,
            |p| (p.x, p.y),
            |p| p.land,
            |p| endpoints::supports_layer(&p.side, p.plated, &self.layer),
        );
        // Select the closest same-net pad first. Never skip a wrong-layer pad
        // in favour of a more distant valid one.
        if pad.is_some_and(|p| !endpoints::supports_layer(&p.side, p.plated, &self.layer)) {
            return Some(vec![]);
        }
        let copper = if pad.is_none() {
            self.copper.snap(self.start, (x, y))
        } else {
            None
        };
        let end = pad
            .map(|p| (p.x, p.y))
            .or_else(|| copper.as_ref().map(|(point, _)| *point))
            .unwrap_or((x, y));
        // Native keepouts exempt pads at physical endpoints. Traces and vias are capsules.
        let mut scene = std::borrow::Cow::Borrowed(&self.scene);
        if let Some(pad) = pad.filter(|p| p.physical) {
            let excluded = |shape: &CopperShape| match *shape {
                CopperShape::Triangle(l) => (l.x - pad.x).hypot(l.y - pad.y) < 1e-6,
                CopperShape::Rect { cx, cy, .. } => (cx - pad.x).hypot(cy - pad.y) < 1e-6,
                CopperShape::Capsule { .. } => false,
            };
            if scene.keepouts.iter().any(|(shape, _)| excluded(shape)) {
                scene
                    .to_mut()
                    .keepouts
                    .retain(|(shape, _)| !excluded(shape));
            }
        }
        if let Some(curve::Curve::Bezier { handles }) = self.curve {
            return Some(curve::bezier(&scene, self.width, self.start, end, handles).unwrap_or_default());
        }
        if let Some(curve::Curve::Arc { sweep_deg }) = self.curve {
            return Some(curve::arc(&scene, self.width, self.start, end, sweep_deg).unwrap_or_default());
        }
        let finish = |path| Some(curve::finish(&scene, self.width, self.curve, path).unwrap_or_default());
        if let Some(path) = quick_leg(&scene, self.start, end) {
            return finish(path);
        }
        let mut leg = interactive::Leg {
            start: interactive::Point {
                x: self.start.0,
                y: self.start.1,
            },
            end: interactive::Point { x: end.0, y: end.1 },
            start_pad_rect: self.start_pad_rect,
            start_is_pad: self.start_pad_rect.is_some(),
            end_is_pad: pad.is_some(),
            end_on_copper: copper.is_some(),
        };
        // Keep the native grid resolution; an oversized browser search goes
        // to the API rather than silently changing its geometry or precision.
        let grid = interactive::empty_interactive_grid(&scene, &leg);
        if grid.cols.saturating_mul(grid.rows) > 500_000 {
            return None;
        }
        drop(grid);
        // An exhausted search is a handled, empty preview, not a reason to
        // repeat the same expensive search on the server.
        finish(interactive::route_leg(&scene, &mut leg).unwrap_or_default())
    }

    pub fn check_via(&self, x: f64, y: f64) -> Option<via_clearance::ViaClearanceViolation> {
        if self.engine_build != ENGINE_BUILD || !x.is_finite() || !y.is_finite() {
            return None;
        }
        self.via_clearance
            .as_ref()?
            .check(x, y, self.scene.outline.as_deref())
    }

    /// Preview route segments while clamping/stopping the endpoint at the nearest
    /// via-clearance-legal boundary when placing a via at `(x, y)` would violate
    /// copper, drill, or edge clearances.
    pub fn preview_for_via(&self, x: f64, y: f64) -> Option<Vec<Segment>> {
        if self.engine_build != ENGINE_BUILD || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let base = self.preview(x, y)?;
        let Some(vc) = self.via_clearance.as_ref() else {
            return Some(base);
        };
        let outline = self.scene.outline.as_deref();
        if let Some(last) = base.last() {
            if vc.is_clear(last.x2, last.y2, outline) {
                return Some(base);
            }
        }

        const VIA_CLAMP_MARGIN: f64 = 0.02;
        let try_route = |tx: f64, ty: f64| -> Option<(Vec<Segment>, f64)> {
            let cand = self.preview(tx, ty)?;
            let last = cand.last()?;
            if !vc.is_clear(last.x2, last.y2, outline) {
                return None;
            }
            let dist = (last.x2 - x).hypot(last.y2 - y);
            (dist <= 30.0).then_some((cand, dist))
        };

        let mut best: Option<(Vec<Segment>, f64)> = None;
        let mut consider = |candidate: Option<(Vec<Segment>, f64)>| {
            if let Some((segs, dist)) = candidate {
                let replace = best.as_ref().is_none_or(|(_, best_dist)| dist < *best_dist);
                if replace {
                    best = Some((segs, dist));
                }
            }
        };

        // Candidate A: walk backwards along the raw route polyline to stop right before
        // entering the forbidden via-clearance zone.
        'walk_base: for seg in base.iter().rev() {
            let dx = seg.x2 - seg.x1;
            let dy = seg.y2 - seg.y1;
            let len = dx.hypot(dy);
            if len < 1e-6 {
                continue;
            }
            let steps = (len / 1.0).ceil() as usize;
            let mut prev_t = 1.0_f64;
            for step in 1..=steps {
                let t = (1.0 - step as f64 / steps as f64).max(0.0);
                let px = seg.x1 + dx * t;
                let py = seg.y1 + dy * t;
                if vc.is_clear_with_margin(px, py, outline, VIA_CLAMP_MARGIN) {
                    let (mut lo_t, mut hi_t) = (t, prev_t);
                    for _ in 0..6 {
                        let mid = 0.5 * (lo_t + hi_t);
                        let mx = seg.x1 + dx * mid;
                        let my = seg.y1 + dy * mid;
                        if vc.is_clear_with_margin(mx, my, outline, VIA_CLAMP_MARGIN) {
                            lo_t = mid;
                        } else {
                            hi_t = mid;
                        }
                    }
                    consider(try_route(seg.x1 + dx * lo_t, seg.y1 + dy * lo_t));
                    break 'walk_base;
                }
                prev_t = t;
            }
        }

        // Candidate B: concentric ring slide around cursor `(x, y)` to hug/glide
        // along diagonal or curved obstacle boundaries (tracks, pads, edges).
        let mut clear_points: Vec<(f64, f64, f64)> = Vec::new();
        let mut first_clear_ring: Option<usize> = None;
        for r in 1..=25_usize {
            if first_clear_ring.is_some_and(|first| r > first + 1) {
                break;
            }
            let rf = r as f64;
            let n = (8 * r).clamp(16, 48);
            for k in 0..n {
                let angle = (k as f64) * std::f64::consts::TAU / (n as f64);
                let cx = x + rf * angle.cos();
                let cy = y + rf * angle.sin();
                if vc.is_clear_with_margin(cx, cy, outline, VIA_CLAMP_MARGIN) {
                    if first_clear_ring.is_none() {
                        first_clear_ring = Some(r);
                    }
                    let start_dist = (cx - self.start.0).hypot(cy - self.start.1);
                    clear_points.push((cx, cy, start_dist));
                }
            }
        }
        clear_points.sort_by(|a, b| {
            let da = (a.0 - x).hypot(a.1 - y);
            let db = (b.0 - x).hypot(b.1 - y);
            da.total_cmp(&db).then_with(|| a.2.total_cmp(&b.2))
        });
        for &(cx, cy, _) in clear_points.iter().take(6) {
            let (mut clear_pt, mut blocked_pt) = ((cx, cy), (x, y));
            for _ in 0..6 {
                let mx = 0.5 * (clear_pt.0 + blocked_pt.0);
                let my = 0.5 * (clear_pt.1 + blocked_pt.1);
                if vc.is_clear_with_margin(mx, my, outline, VIA_CLAMP_MARGIN) {
                    clear_pt = (mx, my);
                } else {
                    blocked_pt = (mx, my);
                }
            }
            consider(try_route(clear_pt.0, clear_pt.1));
        }

        if let Some((segs, _)) = best {
            Some(segs)
        } else {
            Some(Vec::new())
        }
    }
}

pub fn quick_leg(scene: &Scene, start: (f64, f64), end: (f64, f64)) -> Option<Vec<Segment>> {
    quick_leg_candidates_with_exempt(scene, start, end, |_, _| false)
        .into_iter()
        .next()
}

/// Enumerate all valid octilinear/orthogonal quick candidates (up to 4 orientations),
/// permitting `<= 1.0` segments only when `terminal_exempt(a, b)` confirms they lie
/// wholly inside same-net terminal copper.
pub fn quick_leg_candidates_with_exempt<F>(
    scene: &Scene,
    start: (f64, f64),
    end: (f64, f64),
    terminal_exempt: F,
) -> Vec<Vec<Segment>>
where
    F: Fn((f64, f64), (f64, f64)) -> bool,
{
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    if dx.hypot(dy) < 1e-6 {
        return Vec::new();
    }
    let diagonal = dx.abs().min(dy.abs());
    let corners = [
        (
            start.0 + dx.signum() * diagonal,
            start.1 + dy.signum() * diagonal,
        ),
        (
            end.0 - dx.signum() * diagonal,
            end.1 - dy.signum() * diagonal,
        ),
        (end.0, start.1),
        (start.0, end.1),
    ];
    let mut candidates: Vec<Vec<(f64, f64)>> = corners
        .iter()
        .map(|corner| vec![start, *corner, end])
        .collect();
    let residual = dx.abs().min(dy.abs()).min((dx.abs() - dy.abs()).abs());
    let angle = dy.atan2(dx).to_degrees().rem_euclid(45.0);
    let dev = angle.min(45.0 - angle);
    if residual > 1e-6 && residual <= 0.1 + 1e-9 && dev <= 0.45 {
        candidates.push(vec![start, end]);
    }
    leg_through_candidates_with_exempt(scene, start, end, candidates, terminal_exempt)
}

pub fn leg_through(
    scene: &Scene,
    start: (f64, f64),
    end: (f64, f64),
    candidates: Vec<Vec<(f64, f64)>>,
) -> Option<Vec<Segment>> {
    leg_through_candidates_with_exempt(scene, start, end, candidates, |_, _| false)
        .into_iter()
        .next()
}

pub fn leg_through_candidates_with_exempt<F>(
    scene: &Scene,
    start: (f64, f64),
    end: (f64, f64),
    candidates: Vec<Vec<(f64, f64)>>,
    terminal_exempt: F,
) -> Vec<Vec<Segment>>
where
    F: Fn((f64, f64), (f64, f64)) -> bool,
{
    let mut out: Vec<Vec<Segment>> = Vec::new();
    for mut points in candidates {
        points.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6);
        if points.len() < 2 {
            continue;
        }
        if points.len() > 2
            && points.windows(2).any(|p| {
                (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1) <= 1.0 + 1e-9
                    && !terminal_exempt(p[0], p[1])
            })
        {
            continue;
        }
        let a_is_end = |pt: (f64, f64)| {
            (pt.0 - start.0).hypot(pt.1 - start.1) < 1e-6
                || (pt.0 - end.0).hypot(pt.1 - end.1) < 1e-6
        };
        let valid = points.windows(2).all(|pair| {
            let (a, b) = (pair[0], pair[1]);
            scene.segment_is_clear(a, b)
                && scene.segment_clears_outline(a, b)
                && segment_clears_own_copper(scene.own_copper.iter().copied(), a, b, |_, _, _| {
                    (a_is_end(a), a_is_end(b))
                })
        });
        if valid {
            let segs: Vec<Segment> = points
                .windows(2)
                .map(|pair| Segment {
                    bulge: 0.0,
                    x1: pair[0].0,
                    y1: pair[0].1,
                    x2: pair[1].0,
                    y2: pair[1].1,
                })
                .collect();
            let duplicate = out.iter().any(|existing| {
                existing.len() == segs.len()
                    && existing.iter().zip(&segs).all(|(u, v)| {
                        (u.x1 - v.x1).hypot(u.y1 - v.y1) < 1e-6
                            && (u.x2 - v.x2).hypot(u.y2 - v.y2) < 1e-6
                    })
            });
            if !duplicate {
                out.push(segs);
            }
        }
    }
    out
}

/// One piece of foreign copper, as its real outline.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum CopperShape {
    Triangle(land::Land),
    /// Axis-aligned rectangle: centre and half extents.
    Rect { cx: f64, cy: f64, hw: f64, hh: f64 },
    /// A segment swept by a radius: a track or a via (zero length).
    Capsule {
        a: (f64, f64),
        b: (f64, f64),
        r: f64,
    },
}

impl CopperShape {
    pub fn pad(land: land::Land, w: f64, h: f64) -> Self {
        if land.right_triangle {
            Self::Triangle(land)
        } else {
            Self::Rect {
                cx: land.x,
                cy: land.y,
                hw: w / 2.,
                hh: h / 2.,
            }
        }
    }

    /// Distance from a point to the copper's edge (0 inside it).
    pub fn distance_to_point(&self, p: (f64, f64)) -> f64 {
        match *self {
            CopperShape::Triangle(l) => l.point_sdf(p.0, p.1).max(0.),
            CopperShape::Rect { cx, cy, hw, hh } => {
                let dx = ((p.0 - cx).abs() - hw).max(0.0);
                let dy = ((p.1 - cy).abs() - hh).max(0.0);
                dx.hypot(dy)
            }
            CopperShape::Capsule { a, b, r } => {
                (geometry::point_segment_distance(p.0, p.1, a.0, a.1, b.0, b.1) - r).max(0.0)
            }
        }
    }

    /// Distance from a segment to the copper's edge (0 if they touch).
    pub fn distance_to_segment(&self, p: (f64, f64), q: (f64, f64)) -> f64 {
        match *self {
            CopperShape::Triangle(l) => {
                let (p, q) = (l.local(p), l.local(q));
                if l.inside_triangle(p.0, p.1) || l.inside_triangle(q.0, q.1) {
                    return 0.;
                }
                let v = l.triangle_vertices();
                (0..3)
                    .map(|i| segment_segment_distance(p, q, v[i], v[(i + 1) % 3]))
                    .fold(f64::INFINITY, f64::min)
            }
            CopperShape::Rect { cx, cy, hw, hh } => segment_rect_distance(p, q, cx, cy, hw, hh),
            CopperShape::Capsule { a, b, r } => (segment_segment_distance(p, q, a, b) - r).max(0.0),
        }
    }

    pub fn bounds(&self) -> (f64, f64, f64, f64) {
        match *self {
            CopperShape::Triangle(l) => {
                let (sin, cos) = l.angle.to_radians().sin_cos();
                let (hw, hh) = (
                    cos.abs() * l.hx + sin.abs() * l.hy,
                    sin.abs() * l.hx + cos.abs() * l.hy,
                );
                (l.x - hw, l.y - hh, l.x + hw, l.y + hh)
            }
            CopperShape::Rect { cx, cy, hw, hh } => (cx - hw, cy - hh, cx + hw, cy + hh),
            CopperShape::Capsule { a, b, r } => (
                a.0.min(b.0) - r,
                a.1.min(b.1) - r,
                a.0.max(b.0) + r,
                a.1.max(b.1) + r,
            ),
        }
    }
}

pub fn keepouts_clear_segment(keepouts: &[(CopperShape, f64)], p: (f64, f64), q: (f64, f64)) -> bool {
    keepouts
        .iter()
        .all(|(shape, gap)| shape.distance_to_segment(p, q) >= gap - 1e-6)
}

pub fn outline_clear_segment(
    outline: Option<&[[f64; 2]]>,
    edge: f64,
    a: (f64, f64),
    b: (f64, f64),
) -> bool {
    let Some(poly) = outline else {
        return true;
    };
    point_in_polygon(a.0, a.1, poly)
        && point_in_polygon(b.0, b.1, poly)
        && (0..poly.len()).all(|i| {
            let p = poly[i];
            let q = poly[(i + 1) % poly.len()];
            segment_segment_distance(a, b, (p[0], p[1]), (q[0], q[1])) >= edge - 1e-6
        })
}

impl Scene {
    pub fn segment_is_clear(&self, p: (f64, f64), q: (f64, f64)) -> bool {
        keepouts_clear_segment(&self.keepouts, p, q)
    }

    pub fn segment_clears_outline(&self, a: (f64, f64), b: (f64, f64)) -> bool {
        outline_clear_segment(self.outline.as_deref(), self.edge, a, b)
    }
}

/// True when segment `a..b` avoids colliding with same-net tracks except at
/// allowed departing ends determined by `trim_ends(da, db, radius)`.
pub fn segment_clears_own_copper<I, F>(
    own_copper: I,
    a: (f64, f64),
    b: (f64, f64),
    trim_ends: F,
) -> bool
where
    I: IntoIterator<Item = OwnCopper>,
    F: Fn(f64, f64, f64) -> (bool, bool),
{
    let length = (b.0 - a.0).hypot(b.1 - a.1);
    for old in own_copper {
        let radius = old.radius;
        if segment_segment_distance(a, b, old.a, old.b) >= radius - 1e-6 {
            continue;
        }
        let da = point_segment_distance(a.0, a.1, old.a.0, old.a.1, old.b.0, old.b.1);
        let db = point_segment_distance(b.0, b.1, old.a.0, old.a.1, old.b.0, old.b.1);
        let (trim_a, trim_b) = trim_ends(da, db, radius);
        if !trim_a && !trim_b {
            return false;
        }
        let trim = (2.0 * radius + 1.0).min(length);
        let from = if trim_a { trim } else { 0.0 };
        let to = if trim_b { trim } else { 0.0 };
        if from + to >= length {
            let a_departs_cleanly =
                from > 0.0 && da <= radius + 1e-6 && db >= length - da - 1e-3 && db > da + 1e-6;
            let b_departs_cleanly =
                to > 0.0 && db <= radius + 1e-6 && da >= length - db - 1e-3 && da > db + 1e-6;
            if !(a_departs_cleanly ^ b_departs_cleanly) {
                return false;
            }
            continue;
        }
        let p = (
            a.0 + (b.0 - a.0) * from / length,
            a.1 + (b.1 - a.1) * from / length,
        );
        let q = (
            b.0 - (b.0 - a.0) * to / length,
            b.1 - (b.1 - a.1) * to / length,
        );
        if segment_segment_distance(p, q, old.a, old.b) < radius - 1e-6 {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::via_clearance::{ViaCheckPad, ViaCheckTrace, ViaClearanceScene};

    fn rect_land(cx: f64, cy: f64, w: f64, h: f64) -> land::Land {
        land::Land {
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
    fn preview_for_via_clamps_to_boundary_and_avoids_0603_gap() {
        // R8 pads at x=92 and x=108 (width 7.5, height 9.0 -> inner gap [95.75 .. 104.25]).
        // Route starts far above at (92, 50) -> moving cursor into (100, 100) must clamp
        // outside the forbidden pad/gap zone so check_via(last.x2, last.y2) is None.
        let r8_1 = rect_land(92.0, 100.0, 7.5, 9.0);
        let r8_2 = rect_land(108.0, 100.0, 7.5, 9.0);
        let scene = Scene {
            keepouts: vec![
                (
                    CopperShape::Rect {
                        cx: 92.0,
                        cy: 100.0,
                        hw: 3.75,
                        hh: 4.5,
                    },
                    2.5,
                ),
                (
                    CopperShape::Rect {
                        cx: 108.0,
                        cy: 100.0,
                        hw: 3.75,
                        hh: 4.5,
                    },
                    2.5,
                ),
            ],
            outline: Some(vec![[0.0, 0.0], [200.0, 0.0], [200.0, 200.0], [0.0, 200.0]]),
            edge: 4.0,
            own_copper: vec![],
        };
        let snap = Snapshot {
            curve: None,
            width: 1.,
            engine_build: ENGINE_BUILD.into(),
            start: (92.0, 50.0),
            start_pad_rect: None,
            scene,
            pads: vec![],
            layer: "front_copper".into(),
            copper: endpoints::Copper::default(),
            via_clearance: Some(ViaClearanceScene {
                via_diameter: 6.0,
                via_drill: 3.0,
                layer_count: 2,
                min_layer: 0,
                max_layer: 1,
                edge_clearance: 3.0,
                min_via_hole_clearance: 2.0,
                same_net_hole_clearance: None,
                min_hole_clearance: None,
                pads: vec![
                    ViaCheckPad {
                        land: r8_1,
                        same_net: true,
                        plated: false,
                        side: "front".into(),
                        clearance: 1.5,
                        label: Some("R8.1".into()),
                    },
                    ViaCheckPad {
                        land: r8_2,
                        same_net: false,
                        plated: false,
                        side: "front".into(),
                        clearance: 2.0,
                        label: Some("R8.2".into()),
                    },
                ],
                traces: vec![ViaCheckTrace {
                    x1: 20.0,
                    y1: 80.0,
                    x2: 60.0,
                    y2: 80.0,
                    width: 2.0,
                    layer_index: 0,
                    clearance: 2.0,
                    label: Some("CLK".into()),
                }],
                vias: vec![],
            }),
        };

        // Open space: exact match with preview().
        let open_via = snap.preview_for_via(92.0, 70.0).unwrap();
        let open_raw = snap.preview(92.0, 70.0).unwrap();
        assert_eq!(open_via.len(), open_raw.len());
        assert!((open_via.last().unwrap().x2 - 92.0).abs() < 1e-6);
        assert!((open_via.last().unwrap().y2 - 70.0).abs() < 1e-6);

        // Cursor aimed into R8 inter-pad gap (100, 100): clamped away from (100, 100) to a via-clear position.
        assert!(snap.check_via(100.0, 100.0).is_some());
        let r8_via = snap.preview_for_via(100.0, 100.0).unwrap();
        let r8_end = r8_via.last().expect("should clamp near R8 gap");
        assert!(
            snap.check_via(r8_end.x2, r8_end.y2).is_none(),
            "clamped endpoint {:?} must be via-clear",
            (r8_end.x2, r8_end.y2)
        );
        assert!(
            (r8_end.x2 - 100.0).hypot(r8_end.y2 - 100.0) > 0.5,
            "expected endpoint moved out of R8 violation center, got {:?}",
            (r8_end.x2, r8_end.y2)
        );

        // Cursor aimed near foreign track at y=80 (40, 77): stops at y <= 74.0 (track half 1 + via r 3 + clr 2 = 6).
        let trk_via = snap.preview_for_via(40.0, 77.0).unwrap();
        let trk_end = trk_via.last().expect("should clamp before foreign track");
        assert!(snap.check_via(trk_end.x2, trk_end.y2).is_none());
        assert!(trk_end.y2 <= 74.05, "expected clamped y <= 74.0 before foreign track, got {}", trk_end.y2);

        // Cursor aimed beyond board top edge (92, 1.0): stops at edge clearance (y >= 6.0).
        let edge_via = snap.preview_for_via(92.0, 1.0).unwrap();
        let edge_end = edge_via.last().expect("should clamp before board edge");
        assert!(snap.check_via(edge_end.x2, edge_end.y2).is_none());
        assert!(edge_end.y2 >= 5.99);
    }
}
