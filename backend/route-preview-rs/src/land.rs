use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Land {
    pub x: f64,
    pub y: f64,
    pub hx: f64,
    pub hy: f64,
    pub r: f64,
    pub angle: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub right_triangle: bool,
}
impl Land {
    pub fn triangle_vertices(self) -> [(f64, f64); 3] {
        [
            (-self.hx, -self.hy),
            (self.hx, -self.hy),
            (-self.hx, self.hy),
        ]
    }
    pub fn inside_triangle(self, x: f64, y: f64) -> bool {
        x >= -self.hx && y >= -self.hy && self.hy * x + self.hx * y <= 0.
    }
    pub fn local(self, p: (f64, f64)) -> (f64, f64) {
        let (s, c) = self.angle.to_radians().sin_cos();
        let (x, y) = (p.0 - self.x, p.1 - self.y);
        (x * c + y * s, -x * s + y * c)
    }
    pub fn point_sdf(self, x: f64, y: f64) -> f64 {
        let (x, y) = self.local((x, y));
        if self.right_triangle {
            let vertices = self.triangle_vertices();
            let mut distance = f64::INFINITY;
            for i in 0..3 {
                let (a, b) = (vertices[i], vertices[(i + 1) % 3]);
                distance = distance.min(crate::geometry::point_segment_distance(
                    x, y, a.0, a.1, b.0, b.1,
                ));
            }
            return if self.inside_triangle(x, y) {
                -distance - self.r
            } else {
                distance - self.r
            };
        }
        let (dx, dy) = (x.abs() - self.hx, y.abs() - self.hy);
        dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - self.r
    }
}
