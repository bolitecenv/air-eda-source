//! Exact board profiles. Coordinates use the PCB canvas (10 units = 1 mm, Y down).
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};
pub type Point = [f64; 2];
/// Shared tessellation bound for DRC, pours and rendered meshes: 0.1 µm.
pub const OUTLINE_CHORD_ERROR: f64 = 0.001;
const EPS: f64 = 1e-7;
const MAX_POINTS: usize = 8192;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BoardOutline {
    Circle { center: Point, radius: f64 },
    Polygon { vertices: Vec<OutlineVertex> },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutlineVertex {
    pub point: Point,
    #[serde(default)]
    pub corner: OutlineCorner,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutlineCorner {
    #[default]
    Sharp,
    /// Equal setbacks along both adjacent edges. For a rectangle this is C45°.
    Chamfer { size: f64 },
    /// True circular tangent arc; size is the radius, not the setback.
    Fillet { size: f64 },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OutlineEdge {
    Line {
        start: Point,
        end: Point,
    },
    Arc {
        start: Point,
        end: Point,
        center: Point,
        clockwise: bool,
    },
}
fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn scale(a: Point, s: f64) -> Point {
    [a[0] * s, a[1] * s]
}
fn length(a: Point) -> f64 {
    a[0].hypot(a[1])
}
fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn finite(p: Point) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() <= 100_000.)
}
fn turn(a: Point, b: Point, c: Point) -> f64 {
    cross(sub(b, a), sub(c, a))
}
fn intersects(a: Point, b: Point, c: Point, d: Point) -> bool {
    if a[0].max(b[0]) + EPS < c[0].min(d[0])
        || c[0].max(d[0]) + EPS < a[0].min(b[0])
        || a[1].max(b[1]) + EPS < c[1].min(d[1])
        || c[1].max(d[1]) + EPS < a[1].min(b[1])
    {
        return false;
    }
    let (ab_c, ab_d, cd_a, cd_b) = (turn(a, b, c), turn(a, b, d), turn(c, d, a), turn(c, d, b));
    ab_c * ab_d <= EPS && cd_a * cd_b <= EPS
}
fn simple(points: &[Point]) -> bool {
    let n = points.len();
    for i in 0..n {
        for j in i + 1..n {
            if j == i + 1 || (i == 0 && j == n - 1) {
                continue;
            }
            if intersects(
                points[i],
                points[(i + 1) % n],
                points[j],
                points[(j + 1) % n],
            ) {
                return false;
            }
        }
    }
    true
}
impl OutlineEdge {
    pub fn start(&self) -> Point {
        match self {
            Self::Line { start, .. } | Self::Arc { start, .. } => *start,
        }
    }
    pub fn end(&self) -> Point {
        match self {
            Self::Line { end, .. } | Self::Arc { end, .. } => *end,
        }
    }
    pub fn arc_angles(&self) -> Option<(f64, f64, f64)> {
        let Self::Arc {
            start,
            end,
            center,
            clockwise,
        } = self
        else {
            return None;
        };
        let a = (start[1] - center[1]).atan2(start[0] - center[0]);
        let b = (end[1] - center[1]).atan2(end[0] - center[0]);
        let sweep = if *clockwise {
            (b - a).rem_euclid(TAU)
        } else {
            -(a - b).rem_euclid(TAU)
        };
        Some((length(sub(*start, *center)), a, sweep))
    }
}
pub fn flatten_outline_edges(edges: &[OutlineEdge]) -> Result<Vec<Point>, String> {
    let mut result = Vec::new();
    for edge in edges {
        if let Some((r, a, sweep)) = edge.arc_angles() {
            let OutlineEdge::Arc { center, .. } = edge else {
                unreachable!()
            };
            let step = (2. * (1. - OUTLINE_CHORD_ERROR / r).clamp(-1., 1.).acos()).min(PI / 8.);
            let count = (sweep.abs() / step).ceil().max(1.) as usize;
            if result.len().saturating_add(count) > MAX_POINTS {
                return Err("Outline exceeds the curve precision budget".into());
            }
            for i in 0..count {
                let t = a + sweep * i as f64 / count as f64;
                result.push(add(*center, [r * t.cos(), r * t.sin()]));
            }
        } else {
            result.push(edge.start());
        }
    }
    Ok(result)
}
impl BoardOutline {
    pub fn rectangle(x: f64, y: f64, width: f64, height: f64, corner: OutlineCorner) -> Self {
        Self::Polygon {
            vertices: [
                [x, y],
                [x + width, y],
                [x + width, y + height],
                [x, y + height],
            ]
            .into_iter()
            .map(|point| OutlineVertex {
                point,
                corner: corner.clone(),
            })
            .collect(),
        }
    }
    fn build_edges(&self) -> Result<Vec<OutlineEdge>, String> {
        match self {
            Self::Circle { center, radius } => {
                if !finite(*center) || !radius.is_finite() || *radius <= EPS || *radius > 50_000. {
                    return Err(
                        "Circle needs a finite centre and a positive radius (maximum 5000 mm)"
                            .into(),
                    );
                }
                let right = add(*center, [*radius, 0.]);
                let left = add(*center, [-radius, 0.]);
                Ok(vec![
                    OutlineEdge::Arc {
                        start: right,
                        end: left,
                        center: *center,
                        clockwise: true,
                    },
                    OutlineEdge::Arc {
                        start: left,
                        end: right,
                        center: *center,
                        clockwise: true,
                    },
                ])
            }
            Self::Polygon { vertices } => {
                let n = vertices.len();
                if !(3..=64).contains(&n) || vertices.iter().any(|v| !finite(v.point)) {
                    return Err("Polygon needs 3–64 finite vertices".into());
                }
                let points = vertices.iter().map(|v| v.point).collect::<Vec<_>>();
                if !simple(&points) {
                    return Err("Outline must not self-intersect or touch itself".into());
                }
                let area: f64 = (0..n).map(|i| cross(points[i], points[(i + 1) % n])).sum();
                if area.abs() < EPS {
                    return Err("Outline must enclose a nonzero area".into());
                }
                let mut joins = Vec::new();
                let mut setbacks = Vec::new();
                for (i, v) in vertices.iter().enumerate() {
                    let prev = points[(i + n - 1) % n];
                    let next = points[(i + 1) % n];
                    let la = length(sub(prev, v.point));
                    let lb = length(sub(next, v.point));
                    if la < EPS || lb < EPS {
                        return Err("Adjacent vertices must be distinct".into());
                    }
                    let a = scale(sub(prev, v.point), 1. / la);
                    let b = scale(sub(next, v.point), 1. / lb);
                    let theta = (a[0] * b[0] + a[1] * b[1]).clamp(-1., 1.).acos();
                    let (distance, arc) = match v.corner {
                        OutlineCorner::Sharp => (0., None),
                        OutlineCorner::Chamfer { size } | OutlineCorner::Fillet { size } => {
                            if !size.is_finite()
                                || size <= EPS
                                || theta < EPS
                                || (PI - theta).abs() < EPS
                            {
                                return Err(format!(
                                    "Corner {} needs a positive C/R size and non-collinear edges",
                                    i + 1
                                ));
                            }
                            let distance = if matches!(v.corner, OutlineCorner::Fillet { .. }) {
                                size / (theta / 2.).tan()
                            } else {
                                size
                            };
                            let arc = if matches!(v.corner, OutlineCorner::Fillet { .. }) {
                                let bisector = scale(add(a, b), 1. / length(add(a, b)));
                                Some(add(v.point, scale(bisector, size / (theta / 2.).sin())))
                            } else {
                                None
                            };
                            (distance, arc)
                        }
                    };
                    let start = add(v.point, scale(a, distance));
                    let end = add(v.point, scale(b, distance));
                    setbacks.push(distance);
                    joins.push((start, end, arc, turn(prev, v.point, next) > 0.));
                }
                for i in 0..n {
                    if setbacks[i] + setbacks[(i + 1) % n]
                        > length(sub(points[i], points[(i + 1) % n])) + EPS
                    {
                        return Err(format!("Corner sizes overlap on edge {}", i + 1));
                    }
                }
                let mut edges = Vec::new();
                for i in 0..n {
                    let (start, end, center, clockwise) = joins[i];
                    if length(sub(start, end)) > EPS {
                        edges.push(if let Some(center) = center {
                            OutlineEdge::Arc {
                                start,
                                end,
                                center,
                                clockwise,
                            }
                        } else {
                            OutlineEdge::Line { start, end }
                        });
                    }
                    let next = joins[(i + 1) % n].0;
                    if length(sub(end, next)) > EPS {
                        edges.push(OutlineEdge::Line {
                            start: end,
                            end: next,
                        });
                    }
                }
                Ok(edges)
            }
        }
    }
    pub fn edges(&self) -> Result<Vec<OutlineEdge>, String> {
        let edges = self.build_edges()?;
        let points = flatten_outline_edges(&edges)?;
        if matches!(self, Self::Polygon { .. }) && !simple(&points) {
            return Err("Corner treatments intersect another outline edge".into());
        }
        Ok(edges)
    }
    pub fn validate(&self) -> Result<(), String> {
        self.edges().map(|_| ())
    }
    pub fn polygon(&self) -> Result<Vec<Point>, String> {
        flatten_outline_edges(&self.edges()?)
    }
    pub fn svg_path(&self) -> Result<String, String> {
        let edges = self.edges()?;
        let mut path = format!("M {} {}", edges[0].start()[0], edges[0].start()[1]);
        for edge in edges {
            match edge {
                OutlineEdge::Line { end, .. } => {
                    path.push_str(&format!(" L {} {}", end[0], end[1]))
                }
                OutlineEdge::Arc { end, clockwise, .. } => {
                    let (r, _, sweep) = edge.arc_angles().unwrap();
                    path.push_str(&format!(
                        " A {r} {r} 0 {} {} {} {}",
                        u8::from(sweep.abs() > PI + EPS),
                        u8::from(clockwise),
                        end[0],
                        end[1]
                    ));
                }
            }
        }
        path.push_str(" Z");
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn true_circle_roundtrips_and_is_closed_with_native_arcs() {
        let shape = BoardOutline::Circle {
            center: [100., 200.],
            radius: 50.,
        };
        let edges = shape.edges().unwrap();
        assert_eq!(edges.len(), 2);
        assert_eq!(edges[0].end(), edges[1].start());
        assert_eq!(edges[1].end(), edges[0].start());
        assert_eq!(
            serde_json::from_str::<BoardOutline>(&serde_json::to_string(&shape).unwrap()).unwrap(),
            shape
        );
        for point in shape.polygon().unwrap() {
            assert!((length(sub(point, [100., 200.])) - 50.).abs() < 1e-8);
        }
        assert_eq!(shape.svg_path().unwrap().matches(" A ").count(), 2);
    }
    #[test]
    fn selected_rectangular_corners_keep_exact_c_and_r_geometry() {
        let mut shape = BoardOutline::rectangle(0., 0., 100., 80., OutlineCorner::Sharp);
        let BoardOutline::Polygon { vertices } = &mut shape else {
            unreachable!()
        };
        vertices[0].corner = OutlineCorner::Chamfer { size: 10. };
        vertices[1].corner = OutlineCorner::Fillet { size: 20. };
        let edges = shape.edges().unwrap();
        assert!(matches!(
            edges[0],
            OutlineEdge::Line {
                start: [0., 10.],
                end: [10., 0.]
            }
        ));
        let arc = edges
            .iter()
            .find(|e| matches!(e, OutlineEdge::Arc { .. }))
            .unwrap();
        let (r, _, s) = arc.arc_angles().unwrap();
        assert!((r - 20.).abs() < 1e-8);
        assert!((s - PI / 2.).abs() < 1e-8);
        if let OutlineEdge::Arc { center, .. } = arc {
            assert!((center[0] - 80.).abs() < 1e-8 && (center[1] - 20.).abs() < 1e-8);
        }
    }
    #[test]
    fn concave_and_reversed_polygons_round_in_the_right_direction() {
        let points = [
            [0., 0.],
            [100., 0.],
            [100., 40.],
            [40., 40.],
            [40., 100.],
            [0., 100.],
        ];
        let shape = BoardOutline::Polygon {
            vertices: points
                .into_iter()
                .enumerate()
                .map(|(i, point)| OutlineVertex {
                    point,
                    corner: if i == 3 {
                        OutlineCorner::Fillet { size: 10. }
                    } else {
                        OutlineCorner::Sharp
                    },
                })
                .collect(),
        };
        let edges = shape.edges().unwrap();
        assert!(edges.iter().any(|e| matches!(
            e,
            OutlineEdge::Arc {
                clockwise: false,
                ..
            }
        )));
        let BoardOutline::Polygon { mut vertices } = shape else {
            unreachable!()
        };
        vertices.reverse();
        assert!(BoardOutline::Polygon { vertices }.validate().is_ok());
    }
    #[test]
    fn reject_open_degenerate_self_crossing_and_overlapping_corners() {
        for shape in [
            BoardOutline::Circle {
                center: [0., 0.],
                radius: 0.,
            },
            BoardOutline::rectangle(0., 0., 100., 80., OutlineCorner::Fillet { size: 60. }),
            BoardOutline::Polygon {
                vertices: [[0., 0.], [100., 100.], [0., 100.], [100., 0.]]
                    .into_iter()
                    .map(|point| OutlineVertex {
                        point,
                        corner: OutlineCorner::Sharp,
                    })
                    .collect(),
            },
        ] {
            assert!(shape.validate().is_err());
        }
    }
}
