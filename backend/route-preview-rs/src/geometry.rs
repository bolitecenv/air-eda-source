/// Distance from point p to segment a-b (canvas units).
pub fn point_segment_distance(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-9 {
        return (px - ax).hypot(py - ay);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len_sq).clamp(0.0, 1.0);
    (px - (ax + t * dx)).hypot(py - (ay + t * dy))
}

/// Do segments p1-p2 and p3-p4 intersect? (proper or touching).
pub fn segments_intersect(p1: (f64, f64), p2: (f64, f64), p3: (f64, f64), p4: (f64, f64)) -> bool {
    let d = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| {
        (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
    };
    let d1 = d(p3, p4, p1);
    let d2 = d(p3, p4, p2);
    let d3 = d(p1, p2, p3);
    let d4 = d(p1, p2, p4);
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

/// Minimum distance between two segments (0 if they cross).
pub fn segment_segment_distance(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> f64 {
    if segments_intersect(a, b, c, d) {
        return 0.0;
    }
    point_segment_distance(a.0, a.1, c.0, c.1, d.0, d.1)
        .min(point_segment_distance(b.0, b.1, c.0, c.1, d.0, d.1))
        .min(point_segment_distance(c.0, c.1, a.0, a.1, b.0, b.1))
        .min(point_segment_distance(d.0, d.1, a.0, a.1, b.0, b.1))
}

/// Distance from segment a-b to an axis-aligned rectangle centered at (cx,cy)
/// with half-extents hw,hh. 0 if the segment touches or enters the rectangle.
pub fn segment_rect_distance(
    a: (f64, f64),
    b: (f64, f64),
    cx: f64,
    cy: f64,
    hw: f64,
    hh: f64,
) -> f64 {
    let (x0, y0, x1, y1) = (cx - hw, cy - hh, cx + hw, cy + hh);
    // Endpoint inside rectangle?
    let inside = |p: (f64, f64)| p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1;
    if inside(a) || inside(b) {
        return 0.0;
    }
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    let mut best = f64::INFINITY;
    for i in 0..4 {
        let c = corners[i];
        let d = corners[(i + 1) % 4];
        best = best.min(segment_segment_distance(a, b, c, d));
    }
    best
}

/// Is point (px,py) inside the closed polygon (ray-casting)?
pub fn point_in_polygon(px: f64, py: f64, poly: &[[f64; 2]]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (poly[i][0], poly[i][1]);
        let (xj, yj) = (poly[j][0], poly[j][1]);
        if ((yi > py) != (yj > py)) && (px < (xj - xi) * (py - yi) / (yj - yi) + xi) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Minimum distance from point (px,py) to a closed polygon's boundary edges.
pub fn point_polygon_boundary_distance(px: f64, py: f64, poly: &[[f64; 2]]) -> f64 {
    let n = poly.len();
    let mut best = f64::INFINITY;
    for i in 0..n {
        let a = (poly[i][0], poly[i][1]);
        let b = (poly[(i + 1) % n][0], poly[(i + 1) % n][1]);
        best = best.min(point_segment_distance(px, py, a.0, a.1, b.0, b.1));
    }
    best
}
