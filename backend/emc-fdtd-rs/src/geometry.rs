//! Planar polygons in PCB millimetres: union of the adapter's triangles,
//! boundary-inclusive point tests, distances, offsets and intersections.
//! Replaces the shapely calls of the former Python preprocessing.
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::simplify::SimplifyShape;
use i_overlay::float::single::SingleFloatOverlay;
use i_overlay::mesh::float::outline::offset::OutlineOffset;
use i_overlay::mesh::float::style::{LineJoin, OutlineStyle};

pub type Pt = [f64; 2];
pub type Ring = Vec<Pt>;
/// Outer ring first, then holes.
pub type Poly = Vec<Ring>;

/// Points within this distance (mm) of a boundary count as on it, as the
/// former `buffer(1e-9)` did.
pub const TOL: f64 = 1e-9;

pub fn union(rings: &[Ring]) -> Vec<Poly> {
    if rings.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Poly> = rings.to_vec().simplify_shape(FillRule::NonZero);
    for p in &mut out {
        p.retain(|r| r.len() >= 3);
    }
    out.retain(|p| !p.is_empty());
    out
}

pub fn union_polys(polys: &[Poly]) -> Vec<Poly> {
    let rings: Vec<Ring> = polys.iter().flatten().cloned().collect();
    union(&rings)
}

pub fn intersection(a: &[Poly], b: &[Poly]) -> Vec<Poly> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let a: Vec<Ring> = a.iter().flatten().cloned().collect();
    let b: Vec<Ring> = b.iter().flatten().cloned().collect();
    a.overlay(&b, OverlayRule::Intersect, FillRule::NonZero)
}

pub fn difference(a: &[Poly], b: &[Poly]) -> Vec<Poly> {
    if a.is_empty() {
        return Vec::new();
    }
    let ar: Vec<Ring> = a.iter().flatten().cloned().collect();
    if b.is_empty() {
        return union(&ar);
    }
    let br: Vec<Ring> = b.iter().flatten().cloned().collect();
    ar.overlay(&br, OverlayRule::Difference, FillRule::NonZero)
}

/// The region within `d` of the polygon (round joins, 64 segments per turn).
pub fn offset(p: &Poly, d: f64) -> Vec<Poly> {
    let style = OutlineStyle::new(d).line_join(LineJoin::Round(2. * std::f64::consts::PI / 64.));
    vec![p.clone()].outline(&style)
}

pub fn ring_area(r: &Ring) -> f64 {
    let n = r.len();
    let mut s = 0.;
    for i in 0..n {
        let (a, b) = (r[i], r[(i + 1) % n]);
        s += a[0] * b[1] - b[0] * a[1];
    }
    s / 2.
}

pub fn area(p: &Poly) -> f64 {
    let mut out = 0.;
    for (i, r) in p.iter().enumerate() {
        let a = ring_area(r).abs();
        out += if i == 0 { a } else { -a };
    }
    out
}

pub fn total_area(ps: &[Poly]) -> f64 {
    ps.iter().map(area).sum()
}

pub fn bounds(p: &Poly) -> [f64; 4] {
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for q in p.iter().flatten() {
        b[0] = b[0].min(q[0]);
        b[1] = b[1].min(q[1]);
        b[2] = b[2].max(q[0]);
        b[3] = b[3].max(q[1]);
    }
    b
}

pub fn bounds_all(ps: &[Poly]) -> Option<[f64; 4]> {
    let mut out: Option<[f64; 4]> = None;
    for p in ps {
        let b = bounds(p);
        out = Some(match out {
            None => b,
            Some(o) => [
                o[0].min(b[0]),
                o[1].min(b[1]),
                o[2].max(b[2]),
                o[3].max(b[3]),
            ],
        });
    }
    out
}

fn edges(p: &Poly) -> impl Iterator<Item = (Pt, Pt)> + '_ {
    p.iter()
        .flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])))
}

/// Strict interior test (even-odd over all rings).
pub fn contains(p: &Poly, q: Pt) -> bool {
    let mut inside = false;
    for (a, b) in edges(p) {
        if (a[1] > q[1]) != (b[1] > q[1]) {
            let x = a[0] + (q[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if x > q[0] {
                inside = !inside;
            }
        }
    }
    inside
}

fn segment_point_distance(a: Pt, b: Pt, q: Pt) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = dx * dx + dy * dy;
    let t = if l > 0. {
        (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / l).clamp(0., 1.)
    } else {
        0.
    };
    (a[0] + t * dx - q[0]).hypot(a[1] + t * dy - q[1])
}

pub fn boundary_distance(p: &Poly, q: Pt) -> f64 {
    edges(p)
        .map(|(a, b)| segment_point_distance(a, b, q))
        .fold(f64::INFINITY, f64::min)
}

/// Inside or on the boundary (within `TOL`).
pub fn covers(p: &Poly, q: Pt) -> bool {
    contains(p, q) || boundary_distance(p, q) <= TOL
}

fn cross(o: Pt, a: Pt, b: Pt) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

fn segments_cross(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let (d1, d2) = (cross(c, d, a), cross(c, d, b));
    let (d3, d4) = (cross(a, b, c), cross(a, b, d));
    ((d1 > 0. && d2 < 0.) || (d1 < 0. && d2 > 0.)) && ((d3 > 0. && d4 < 0.) || (d3 < 0. && d4 > 0.))
}

/// Distance between two polygons (0 when they touch or overlap).
pub fn distance(a: &Poly, b: &Poly) -> f64 {
    if a.is_empty() || b.is_empty() {
        return f64::INFINITY;
    }
    if contains(a, b[0][0]) || contains(b, a[0][0]) {
        return 0.;
    }
    let ea: Vec<(Pt, Pt)> = edges(a).collect();
    let eb: Vec<(Pt, Pt)> = edges(b).collect();
    let bb = bounds(b);
    let mut best = f64::INFINITY;
    for &(p, q) in &ea {
        // Cheap reject against b's box once we have a candidate.
        let lo = [p[0].min(q[0]), p[1].min(q[1])];
        let hi = [p[0].max(q[0]), p[1].max(q[1])];
        let gap = (bb[0] - hi[0])
            .max(lo[0] - bb[2])
            .max(0.)
            .hypot((bb[1] - hi[1]).max(lo[1] - bb[3]).max(0.));
        if gap >= best {
            continue;
        }
        for &(r, s) in &eb {
            if segments_cross(p, q, r, s) {
                return 0.;
            }
            let d = segment_point_distance(p, q, r)
                .min(segment_point_distance(p, q, s))
                .min(segment_point_distance(r, s, p))
                .min(segment_point_distance(r, s, q));
            best = best.min(d);
        }
    }
    best
}

/// Boundary-inclusive membership along horizontal lines: the closed x
/// intervals of `y = const` that lie inside a polygon set or within `TOL`
/// of its boundary.
pub struct Scan {
    edges: Vec<(Pt, Pt)>,
    pub bounds: [f64; 4],
}

impl Scan {
    pub fn new(polys: &[Poly]) -> Self {
        let edges: Vec<(Pt, Pt)> = polys.iter().flat_map(edges).collect();
        let bounds = bounds_all(polys).unwrap_or([0., 0., -1., -1.]);
        Self { edges, bounds }
    }
    pub fn intervals(&self, y: f64) -> Vec<(f64, f64)> {
        if y < self.bounds[1] - TOL || y > self.bounds[3] + TOL {
            return Vec::new();
        }
        let mut xs = Vec::new();
        let mut out = Vec::new();
        for &(a, b) in &self.edges {
            if (a[1] <= y && y < b[1]) || (b[1] <= y && y < a[1]) {
                xs.push(a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]));
            }
            // The part of the edge within the tolerance band.
            let (ylo, yhi) = (a[1].min(b[1]), a[1].max(b[1]));
            if y >= ylo - TOL && y <= yhi + TOL {
                let at = |t: f64| a[0] + t * (b[0] - a[0]);
                let (x0, x1) = if (b[1] - a[1]).abs() <= f64::EPSILON {
                    (a[0].min(b[0]), a[0].max(b[0]))
                } else {
                    let t0 = ((y - TOL - a[1]) / (b[1] - a[1])).clamp(0., 1.);
                    let t1 = ((y + TOL - a[1]) / (b[1] - a[1])).clamp(0., 1.);
                    (at(t0).min(at(t1)), at(t0).max(at(t1)))
                };
                out.push((x0 - TOL, x1 + TOL));
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for pair in xs.chunks(2) {
            if pair.len() == 2 {
                out.push((pair[0] - TOL, pair[1] + TOL));
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<(f64, f64)> = Vec::new();
        for (a, b) in out {
            match merged.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        merged
    }
}

pub fn inside(intervals: &[(f64, f64)], x: f64) -> bool {
    let k = intervals.partition_point(|iv| iv.1 < x);
    k < intervals.len() && intervals[k].0 <= x
}

#[cfg(test)]
mod tests {
    use super::*;
    fn square(x: f64, y: f64, s: f64) -> Ring {
        vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]]
    }
    #[test]
    fn union_keeps_holes_and_islands() {
        // A frame of four rectangles and a separate island.
        let rings = vec![
            vec![[0., 0.], [3., 0.], [3., 1.], [0., 1.]],
            vec![[0., 2.], [3., 2.], [3., 3.], [0., 3.]],
            vec![[0., 0.], [1., 0.], [1., 3.], [0., 3.]],
            vec![[2., 0.], [3., 0.], [3., 3.], [2., 3.]],
            square(5., 5., 1.),
        ];
        let u = union(&rings);
        assert_eq!(u.len(), 2);
        let frame = u.iter().find(|p| p.len() == 2).unwrap();
        assert!((area(frame) - 8.).abs() < 1e-9);
        assert!(!contains(frame, [1.5, 1.5]));
        assert!(contains(frame, [0.5, 1.5]));
        assert!(covers(frame, [1., 1.5]));
    }
    #[test]
    fn scan_includes_boundaries() {
        let s = Scan::new(&union(&[square(0., 0., 1.)]));
        assert!(inside(&s.intervals(1.), 0.5), "top edge");
        assert!(inside(&s.intervals(0.), 1.), "corner");
        assert!(inside(&s.intervals(0.5), 0.), "left edge");
        assert!(!inside(&s.intervals(0.5), 1.01));
        assert!(s.intervals(1.01).is_empty());
    }
    #[test]
    fn distances_and_offsets() {
        let a = union(&[square(0., 0., 1.)]).remove(0);
        let b = union(&[square(1.5, 0., 1.)]).remove(0);
        assert!((distance(&a, &b) - 0.5).abs() < 1e-12);
        let near = intersection(&offset(&a, 0.5), &offset(&b, 0.5));
        let bb = bounds_all(&near).unwrap();
        assert!(
            (bb[0] - 1.).abs() < 1e-6 && (bb[2] - 1.5).abs() < 1e-6,
            "{bb:?}"
        );
        // The rounded corners meet at y = −√(0.5² − 0.25²) below the squares.
        let y = (0.25f64 - 0.0625).sqrt();
        assert!(
            (bb[1] + y).abs() < 2e-3 && (bb[3] - 1. - y).abs() < 2e-3,
            "{bb:?}"
        );
    }
}
