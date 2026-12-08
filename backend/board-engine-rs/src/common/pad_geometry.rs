//! Exact rotated rectangular-core + round-radius lands (canvas coordinates).
use super::footprint::GerberFlash;
use super::geometry::{closest_points_segment_rect, closest_points_segment_segment};
#[derive(Clone, Copy)]
pub struct Land {
    pub x: f64,
    pub y: f64,
    pub hx: f64,
    pub hy: f64,
    pub r: f64,
    pub angle: f64,
    pub right_triangle: bool,
}
impl Land {
    pub fn routing_land(self) -> route_preview_rs::land::Land {
        route_preview_rs::land::Land {
            x: self.x,
            y: self.y,
            hx: self.hx,
            hy: self.hy,
            r: self.r,
            angle: self.angle,
            right_triangle: self.right_triangle,
        }
    }
    pub fn new(x: f64, y: f64, w: f64, h: f64, shape: &str, rr: f64, angle: f64) -> Self {
        let (w, h, r) = match shape {
            "circle" => {
                let d = w.min(h);
                (d, d, d / 2.)
            }
            "oval" => (w, h, w.min(h) / 2.),
            "roundrect" => (w, h, w.min(h) * rr.clamp(0., 0.5)),
            _ => (w, h, 0.),
        };
        Self {
            x,
            y,
            hx: w / 2. - r,
            hy: h / 2. - r,
            r,
            angle,
            right_triangle: shape == "right_triangle",
        }
    }
    pub fn from_pad(p: &GerberFlash) -> Self {
        Self::new(p.cx, p.cy, p.w, p.h, &p.shape, p.roundrect_rratio, p.angle)
    }
    pub fn local(self, p: (f64, f64)) -> (f64, f64) {
        self.routing_land().local(p)
    }
    pub fn world(self, p: (f64, f64)) -> (f64, f64) {
        let (s, c) = self.angle.to_radians().sin_cos();
        (self.x + p.0 * c - p.1 * s, self.y + p.0 * s + p.1 * c)
    }
    pub fn world_half_extents(self) -> (f64, f64) {
        let (s, c) = self.angle.to_radians().sin_cos();
        (
            c.abs() * self.hx + s.abs() * self.hy + self.r,
            s.abs() * self.hx + c.abs() * self.hy + self.r,
        )
    }
    pub fn point_sdf(self, x: f64, y: f64) -> f64 {
        self.routing_land().point_sdf(x, y)
    }
    fn segment_core_pair(self, a: (f64, f64), b: (f64, f64)) -> ((f64, f64), (f64, f64)) {
        let (a, b) = (self.local(a), self.local(b));
        if !self.right_triangle {
            return closest_points_segment_rect(a, b, 0., 0., self.hx, self.hy);
        }
        let land = self.routing_land();
        for p in [a, b] {
            if land.inside_triangle(p.0, p.1) {
                return (p, p);
            }
        }
        let v = land.triangle_vertices();
        (0..3)
            .map(|i| closest_points_segment_segment(a, b, v[i], v[(i + 1) % 3]))
            .min_by(|(p, q), (r, s)| {
                (p.0 - q.0)
                    .hypot(p.1 - q.1)
                    .total_cmp(&(r.0 - s.0).hypot(r.1 - s.1))
            })
            .unwrap()
    }
    pub fn line_pair(self, a: (f64, f64), b: (f64, f64)) -> ((f64, f64), (f64, f64)) {
        let (p, q) = self.segment_core_pair(a, b);
        let d = (p.0 - q.0).hypot(p.1 - q.1);
        let q = if d > self.r && d > 1e-12 {
            (
                q.0 + (p.0 - q.0) * self.r / d,
                q.1 + (p.1 - q.1) * self.r / d,
            )
        } else {
            p
        };
        (self.world(p), self.world(q))
    }
    pub fn line_gap(self, a: [f64; 2], b: [f64; 2], width: f64) -> f64 {
        let (p, q) = self.segment_core_pair(a.into(), b.into());
        (p.0 - q.0).hypot(p.1 - q.1) - self.r - width / 2.
    }
    pub fn contour(self, expansion: f64) -> Vec<[f64; 2]> {
        if self.right_triangle {
            let vertices = self.routing_land().triangle_vertices();
            let expansion = expansion + self.r;
            if expansion == 0. {
                return vertices.map(|p| self.world(p).into()).to_vec();
            }
            if expansion > 0. {
                // Sweep the radius between successive outward edge normals.
                let mut points = Vec::new();
                let normal = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).atan2(b.1 - a.1);
                for i in 0..3 {
                    let vertex = vertices[i];
                    let start = normal(vertices[(i + 2) % 3], vertex);
                    let sweep = (normal(vertex, vertices[(i + 1) % 3]) - start)
                        .rem_euclid(std::f64::consts::TAU);
                    let steps = (sweep / std::f64::consts::FRAC_PI_2 * 64.).ceil() as usize;
                    for j in 0..=steps {
                        let (sin, cos) = (start + sweep * j as f64 / steps as f64).sin_cos();
                        points.push(
                            self.world((vertex.0 + expansion * cos, vertex.1 + expansion * sin))
                                .into(),
                        );
                    }
                }
                return points;
            }
            // Offset each supporting line. A negative inset beyond the inradius
            // consumes the entire triangle.
            let hyp = self.hx.hypot(self.hy);
            if expansion <= -(self.hx + self.hy - hyp) {
                return vec![];
            }
            let points = [
                (vertices[0].0 - expansion, vertices[0].1 - expansion),
                (
                    vertices[1].0 + expansion * (hyp + self.hx) / self.hy,
                    vertices[1].1 - expansion,
                ),
                (
                    vertices[2].0 - expansion,
                    vertices[2].1 + expansion * (hyp + self.hy) / self.hx,
                ),
            ];
            return points.map(|p| self.world(p).into()).to_vec();
        }
        let (hx, hy, r) = if self.r > 0. {
            (self.hx, self.hy, self.r + expansion)
        } else {
            (self.hx + expansion, self.hy + expansion, 0.)
        };
        if r == 0. {
            return [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)]
                .map(|p| {
                    let p = self.world(p);
                    [p.0, p.1]
                })
                .to_vec();
        }
        let mut out = vec![];
        for (sx, sy, start) in [
            (1., 1., 0.),
            (-1., 1., 90.),
            (-1., -1., 180.),
            (1., -1., 270.),
        ] {
            for i in 0..=64 {
                let a = (start + i as f64 * 90. / 64.).to_radians();
                let p = self.world((sx * hx + r * a.cos(), sy * hy + r * a.sin()));
                out.push([p.0, p.1]);
            }
        }
        out
    }
    pub fn core_corners(self) -> [(f64, f64); 4] {
        [
            (-self.hx, -self.hy),
            (self.hx, -self.hy),
            if self.right_triangle {
                (-self.hx, self.hy)
            } else {
                (self.hx, self.hy)
            },
            (-self.hx, self.hy),
        ]
        .map(|p| self.world(p))
    }
    pub fn gap(self, b: Self) -> f64 {
        if !self.right_triangle
            && !b.right_triangle
            && self.angle.abs() < 1e-9
            && b.angle.abs() < 1e-9
        {
            return ((self.x - b.x).abs() - self.hx - b.hx)
                .max(0.)
                .hypot(((self.y - b.y).abs() - self.hy - b.hy).max(0.))
                - self.r
                - b.r;
        }
        let a = self.core_corners();
        let c = b.core_corners();
        let inside = |s: Self, p: (f64, f64)| {
            let (x, y) = s.local(p);
            if s.right_triangle {
                return s.routing_land().inside_triangle(x, y);
            }
            x.abs() <= s.hx + 1e-9 && y.abs() <= s.hy + 1e-9
        };
        if a.iter().any(|p| inside(b, *p)) || c.iter().any(|p| inside(self, *p)) {
            return -self.r - b.r;
        }
        let mut gap = f64::INFINITY;
        for i in 0..4 {
            for j in 0..4 {
                let (p, q) =
                    closest_points_segment_segment(a[i], a[(i + 1) % 4], c[j], c[(j + 1) % 4]);
                gap = gap.min((p.0 - q.0).hypot(p.1 - q.1));
            }
        }
        gap - self.r - b.r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn triangular_land_preserves_the_empty_corner_for_routes_pours_and_clearance() {
        for angle in [0., 90., 170., -35.] {
            let land = Land::new(8., 16., 6., 8., "right_triangle", 0., angle);
            let tip = land.world((3., 4.));
            let inside = land.world((-1., -1.));
            assert!((land.point_sdf(tip.0, tip.1) - 4.8).abs() < 1e-9);
            assert!(land.point_sdf(inside.0, inside.1) < 0.);
            let obstacle = route_preview_rs::CopperShape::pad(land.routing_land(), 6., 8.);
            assert!((obstacle.distance_to_point(tip) - 4.8).abs() < 1e-9);
            assert!((obstacle.distance_to_segment(tip, tip) - 4.8).abs() < 1e-9);
            assert!(obstacle.distance_to_segment(tip, inside).abs() < 1e-9);
            let via = Land::new(tip.0, tip.1, 2., 2., "circle", 0., 0.);
            assert!((land.gap(via) - 3.8).abs() < 1e-9);
            assert!((land.line_gap(tip.into(), tip.into(), 2.) - 3.8).abs() < 1e-9);
            let a = land.world((0., -8.));
            let b = land.world((0., 8.));
            assert!(land.line_gap(a.into(), b.into(), 0.).abs() < 1e-9);
            assert_eq!(land.contour(0.).len(), 3);
            for [x, y] in land.contour(0.5) {
                assert!((land.point_sdf(x, y) - 0.5).abs() < 1e-9);
            }
        }
    }
    #[test]
    fn rotated_rectangle_has_true_point_segment_and_land_clearance() {
        let p = Land::new(0., 0., 20., 4., "rect", 0., 45.);
        assert!(p.point_sdf(7., 7.) < 0.);
        assert!(p.point_sdf(8., 0.) > 2.);
        assert!(p.line_gap([7., 6.], [7., 8.], 0.) <= 0.);
        let (a, b) = p.line_pair((10., 0.), (10., 2.));
        assert!(((a.0 - b.0).hypot(a.1 - b.1) - p.line_gap([10., 0.], [10., 2.], 0.)).abs() < 1e-9);
        let q = Land::new(12., 0., 2., 2., "rect", 0., 0.);
        assert!(p.gap(q) > 3.);
        let inner = Land::new(0., 0., 1., 1., "rect", 0., 15.);
        assert!(p.gap(inner) <= 0.);
        let points = p.contour(0.5);
        assert_eq!(points.len(), 4);
        assert!(points.iter().all(|p| p[0].is_finite()));
    }
    #[test]
    fn roundrect_and_oval_rotate_signed_distance_without_bounding_box_contacts() {
        for shape in ["oval", "roundrect"] {
            let p = Land::new(0., 0., 20., 6., shape, 0.2, 30.);
            let a = p.world((10., 3.));
            assert!(p.point_sdf(a.0, a.1) > 0.);
            let c = p.world((9., 0.));
            assert!(p.point_sdf(c.0, c.1) < 0.);
        }
    }
}
