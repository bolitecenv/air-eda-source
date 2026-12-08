// Common geometric primitives shared by the router, DRC, and gerber export.
use core_rs::Board;

/// Map a footprint-local point to part-local coordinates after flip + rotation
/// about the footprint centre. Mirrors `transformFootprintPoint` in the frontend.
pub fn transform_footprint_point(
    width: f64,
    height: f64,
    rotation: f64,
    flipped: bool,
    lx: f64,
    ly: f64,
) -> (f64, f64) {
    let cx = width / 2.0;
    let cy = height / 2.0;
    let mx = if flipped { width - lx } else { lx };
    let dx = mx - cx;
    let dy = ly - cy;
    let rad = rotation.to_radians();
    let cos = rad.cos();
    let sin = rad.sin();
    (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos)
}

/// Chain the `board_outline` segments into a closed polygon. Falls back to the
/// bounding box of all outline endpoints if the segments don't form a clean loop.
pub fn board_outline_polygon(board: &Board) -> Option<Vec<[f64; 2]>> {
    if let Some(outline) = &board.outline {
        return outline.polygon().ok();
    }
    let mut segs: Vec<((f64, f64), (f64, f64))> = board
        .traces
        .iter()
        .filter(|t| t.layer == "board_outline")
        .map(|t| ((t.x1, t.y1), (t.x2, t.y2)))
        .collect();
    if segs.is_empty() {
        return None;
    }
    let eps = 0.5;
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < eps && (a.1 - b.1).abs() < eps;

    let mut poly: Vec<(f64, f64)> = vec![segs[0].0, segs[0].1];
    segs.remove(0);
    while !segs.is_empty() {
        let last = *poly.last().unwrap();
        if let Some(idx) = segs
            .iter()
            .position(|(a, b)| near(*a, last) || near(*b, last))
        {
            let (a, b) = segs.remove(idx);
            let next = if near(a, last) { b } else { a };
            if near(next, poly[0]) {
                break;
            }
            poly.push(next);
        } else {
            break;
        }
    }

    // A clean loop needs >=3 verts; else fall back to the bounding box.
    if poly.len() >= 3 {
        Some(poly.into_iter().map(|(x, y)| [x, y]).collect())
    } else {
        let mut b = GerberBounds::default();
        for t in board.traces.iter().filter(|t| t.layer == "board_outline") {
            b.add(t.x1, t.y1);
            b.add(t.x2, t.y2);
        }
        Some(vec![
            [b.min_x, b.min_y],
            [b.max_x, b.min_y],
            [b.max_x, b.max_y],
            [b.min_x, b.max_y],
        ])
    }
}

#[derive(Default)]
pub struct GerberBounds {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
    pub seen: bool,
}

impl GerberBounds {
    pub fn add(&mut self, x: f64, y: f64) {
        if !self.seen {
            self.min_x = x;
            self.min_y = y;
            self.max_x = x;
            self.max_y = y;
            self.seen = true;
        } else {
            self.min_x = self.min_x.min(x);
            self.min_y = self.min_y.min(y);
            self.max_x = self.max_x.max(x);
            self.max_y = self.max_y.max(y);
        }
    }
}

pub use route_preview_rs::geometry::{
    point_in_polygon, point_segment_distance, segment_rect_distance, segment_segment_distance,
    segments_intersect,
};

pub use route_preview_rs::geometry::point_polygon_boundary_distance;

/// Minimum distance from segment a-b to a closed polygon's boundary edges.
pub fn segment_polygon_boundary_distance(a: (f64, f64), b: (f64, f64), poly: &[[f64; 2]]) -> f64 {
    let n = poly.len();
    let mut best = f64::INFINITY;
    for i in 0..n {
        let c = (poly[i][0], poly[i][1]);
        let d = (poly[(i + 1) % n][0], poly[(i + 1) % n][1]);
        best = best.min(segment_segment_distance(a, b, c, d));
    }
    best
}

/// Shortest distance from a point (px,py) to an axis-aligned rectangle edge.
/// ≤ 0 if the point is inside the rectangle.
pub fn point_rect_distance(px: f64, py: f64, cx: f64, cy: f64, hw: f64, hh: f64) -> f64 {
    let (x0, y0, x1, y1) = (cx - hw, cy - hh, cx + hw, cy + hh);
    if px >= x0 && px <= x1 && py >= y0 && py <= y1 {
        return 0.0;
    }
    let dx = (px - x1).max(x0 - px).max(0.0);
    let dy = (py - y1).max(y0 - py).max(0.0);
    dx.hypot(dy)
}

/// Closest points (on the first shape, on the second) for DRC reports. They
/// mirror the distance functions above, which stay the authority for gaps.
pub type PointPair = ((f64, f64), (f64, f64));

/// Only equal-axis round pads are circles. Keep the existing conservative
/// rectangle treatment for ovals and other shapes until they have exact models.
pub fn is_circular_pad(round: bool, hw: f64, hh: f64) -> bool {
    round && (hw - hh).abs() < 1e-9
}

pub fn point_copper_pad_distance(
    px: f64,
    py: f64,
    cx: f64,
    cy: f64,
    hw: f64,
    hh: f64,
    round: bool,
) -> f64 {
    if is_circular_pad(round, hw, hh) {
        ((px - cx).hypot(py - cy) - hw).max(0.0)
    } else {
        point_rect_distance(px, py, cx, cy, hw, hh)
    }
}

pub fn segment_copper_pad_distance(
    a: (f64, f64),
    b: (f64, f64),
    cx: f64,
    cy: f64,
    hw: f64,
    hh: f64,
    round: bool,
) -> f64 {
    if is_circular_pad(round, hw, hh) {
        (point_segment_distance(cx, cy, a.0, a.1, b.0, b.1) - hw).max(0.0)
    } else {
        segment_rect_distance(a, b, cx, cy, hw, hh)
    }
}

pub fn closest_point_on_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-9 {
        return a;
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len_sq).clamp(0.0, 1.0);
    (a.0 + t * dx, a.1 + t * dy)
}

pub fn closest_points_segment_segment(
    a: (f64, f64),
    b: (f64, f64),
    c: (f64, f64),
    d: (f64, f64),
) -> PointPair {
    if segments_intersect(a, b, c, d) {
        let (r, s) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
        let denom = r.0 * s.1 - r.1 * s.0;
        let t = ((c.0 - a.0) * s.1 - (c.1 - a.1) * s.0) / denom;
        let hit = (a.0 + t * r.0, a.1 + t * r.1);
        return (hit, hit);
    }
    let candidates = [
        (a, closest_point_on_segment(a, c, d)),
        (b, closest_point_on_segment(b, c, d)),
        (closest_point_on_segment(c, a, b), c),
        (closest_point_on_segment(d, a, b), d),
    ];
    candidates
        .into_iter()
        .min_by(|x, y| {
            let dx = (x.0 .0 - x.1 .0).hypot(x.0 .1 - x.1 .1);
            let dy = (y.0 .0 - y.1 .0).hypot(y.0 .1 - y.1 .1);
            dx.total_cmp(&dy)
        })
        .unwrap()
}

pub fn closest_points_segment_rect(
    a: (f64, f64),
    b: (f64, f64),
    cx: f64,
    cy: f64,
    hw: f64,
    hh: f64,
) -> PointPair {
    let (x0, y0, x1, y1) = (cx - hw, cy - hh, cx + hw, cy + hh);
    for p in [a, b] {
        if p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1 {
            return (p, p);
        }
    }
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    (0..4)
        .map(|i| closest_points_segment_segment(a, b, corners[i], corners[(i + 1) % 4]))
        .min_by(|x, y| {
            let dx = (x.0 .0 - x.1 .0).hypot(x.0 .1 - x.1 .1);
            let dy = (y.0 .0 - y.1 .0).hypot(y.0 .1 - y.1 .1);
            dx.total_cmp(&dy)
        })
        .unwrap()
}

pub fn closest_points_segment_polygon_boundary(
    a: (f64, f64),
    b: (f64, f64),
    poly: &[[f64; 2]],
) -> Option<PointPair> {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let c = (poly[i][0], poly[i][1]);
            let d = (poly[(i + 1) % n][0], poly[(i + 1) % n][1]);
            closest_points_segment_segment(a, b, c, d)
        })
        .min_by(|x, y| {
            let dx = (x.0 .0 - x.1 .0).hypot(x.0 .1 - x.1 .1);
            let dy = (y.0 .0 - y.1 .0).hypot(y.0 .1 - y.1 .1);
            dx.total_cmp(&dy)
        })
}

/// Axis-aligned bounds `[min_x, min_y, max_x, max_y]` of a segment.
pub fn segment_box(a: [f64; 2], b: [f64; 2]) -> [f64; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[0].max(b[0]),
        a[1].max(b[1]),
    ]
}

/// Distance between two axis-aligned boxes: never more than the distance
/// between any two points inside them.
pub fn box_gap(a: [f64; 4], b: [f64; 4]) -> f64 {
    let dx = (b[0] - a[2]).max(a[0] - b[2]).max(0.0);
    let dy = (b[1] - a[3]).max(a[1] - b[3]).max(0.0);
    dx.hypot(dy)
}

/// Whether a lower bound on an edge gap proves two objects farther apart
/// than `required` with room to spare, so measuring them exactly could not
/// come out below it. Checks use it to skip far pairs without changing any
/// result. The 0.1 mm (1.0 canvas) margin dwarfs any floating-point
/// difference between the bound and the exact measurement; NaN proves nothing.
pub fn beyond_reach(lower_bound: f64, required: f64) -> bool {
    lower_bound > required.max(0.0) + 1.0
}

#[cfg(test)]
mod bound_tests {
    use super::*;

    #[test]
    fn box_gap_never_exceeds_the_segment_distance() {
        let mut seed = 11u64;
        let mut r = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 100.0
        };
        for _ in 0..20_000 {
            let (a, b, c, d) = ([r(), r()], [r(), r()], [r(), r()], [r(), r()]);
            let exact =
                segment_segment_distance((a[0], a[1]), (b[0], b[1]), (c[0], c[1]), (d[0], d[1]));
            assert!(box_gap(segment_box(a, b), segment_box(c, d)) <= exact + 1e-9);
            let exact = point_segment_distance(c[0], c[1], a[0], a[1], b[0], b[1]);
            assert!(box_gap(segment_box(a, b), [c[0], c[1], c[0], c[1]]) <= exact + 1e-9);
        }
        assert!(!beyond_reach(f64::NAN, 1.0));
        assert!(!beyond_reach(2.0, 1.0));
        assert!(beyond_reach(2.01, 1.0));
        assert!(beyond_reach(1.01, -3.0));
    }
}
