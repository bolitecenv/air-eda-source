//! The wires the schematic editor actually draws.
//!
//! A net is drawn as a star of straight connections from its first pin to each
//! of the others (`useSchematicController`), and each of those is then routed
//! orthogonally around the symbols on the sheet (`netRouting.ts`). Operators
//! can override a route, and those overrides live in the project layout — this
//! reproduces the same polylines server-side so the checker sees the drawing.

use super::layout::BoundsBox;
use core_rs::WireRoute;

pub const SCHEMATIC_GRID: f64 = 20.0;
/// Clearance kept between a wire and a symbol while routing.
const OBSTACLE_MARGIN: f64 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// One straight pin-to-pin connection before it is routed.
#[derive(Debug, Clone)]
pub struct NetLine {
    /// Stable key of the drawn wire, e.g. "VCC-1".
    pub key: String,
    pub name: String,
    /// Pins the line connects, as the netlist names them.
    pub from_pin: String,
    pub to_pin: String,
    pub start: Point,
    pub end: Point,
}

/// A routed wire: the polyline the editor draws for one net line.
#[derive(Debug, Clone)]
pub struct RoutedWire {
    pub key: String,
    pub name: String,
    /// True when `points` came straight from `SchematicLayout.wires`, rather
    /// than being a legacy netlist route.  Consumers must draw authored lines
    /// as-is: snapping their ends back onto a moving symbol would mutate the
    /// drawing without a ChangeSet.
    pub authored: bool,
    pub from_pin: String,
    pub to_pin: String,
    pub points: Vec<Point>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RouteMode {
    Hvh,
    Vhv,
}

fn snap(value: f64) -> f64 {
    (value / SCHEMATIC_GRID).round() * SCHEMATIC_GRID
}

fn route_points(start: Point, end: Point, mode: RouteMode, mid: f64) -> Vec<Point> {
    match mode {
        RouteMode::Hvh => vec![
            start,
            Point { x: mid, y: start.y },
            Point { x: mid, y: end.y },
            end,
        ],
        RouteMode::Vhv => vec![
            start,
            Point { x: start.x, y: mid },
            Point { x: end.x, y: mid },
            end,
        ],
    }
}

/// Turn a run the operator clicked out — the pin it started at, the corners
/// they pressed, and where it ends — into horizontal and vertical runs.
///
/// A waypoint says "the wire goes through here", not "the wire runs straight to
/// here": joining the points as given draws diagonals, which a schematic never
/// has. Each leg gets at most one elbow, and leaves perpendicular to the way
/// the previous leg arrived, so the run keeps turning instead of doubling back
/// over itself. The first leg has nothing to turn away from and takes its
/// longer axis first.
///
/// The server uses this for both transient previews and canonical stored wires,
/// so the UI never has to derive a second routing geometry.
pub fn orthogonal_run_through(points: &[Point]) -> Vec<Point> {
    if points.len() < 2 {
        return points.to_vec();
    }

    let mut out = vec![points[0]];
    let mut last_was_horizontal: Option<bool> = None;

    for to in &points[1..] {
        let from = *out.last().expect("out is seeded with the first point");
        let dx = to.x - from.x;
        let dy = to.y - from.y;
        let straight_x = dx.abs() <= f64::EPSILON;
        let straight_y = dy.abs() <= f64::EPSILON;

        if straight_x && straight_y {
            continue;
        }
        if straight_x || straight_y {
            out.push(*to);
            last_was_horizontal = Some(straight_y);
            continue;
        }

        let horizontal_first = match last_was_horizontal {
            None => dx.abs() >= dy.abs(),
            Some(was_horizontal) => !was_horizontal,
        };
        out.push(if horizontal_first {
            Point { x: to.x, y: from.y }
        } else {
            Point { x: from.x, y: to.y }
        });
        out.push(*to);
        last_was_horizontal = Some(!horizontal_first);
    }

    out
}

/// Canonical form for an authored wire supplied by an interaction client.  The
/// sheet owns the electrical geometry: clients may express intent as points,
/// but the stored path is always grid-aligned and orthogonalized here.
pub fn canonicalize_authored_wire(points: &[Point]) -> Vec<Point> {
    let snapped = points
        .iter()
        .map(|point| Point {
            x: snap(point.x),
            y: snap(point.y),
        })
        .collect::<Vec<_>>();
    orthogonal_run_through(&snapped)
}

fn intersects_horizontal(y: f64, x1: f64, x2: f64, box_: &BoundsBox, margin: f64) -> bool {
    let min_x = x1.min(x2);
    let max_x = x1.max(x2);
    y >= box_.top - margin
        && y <= box_.bottom + margin
        && max_x >= box_.left - margin
        && min_x <= box_.right + margin
}

fn intersects_vertical(x: f64, y1: f64, y2: f64, box_: &BoundsBox, margin: f64) -> bool {
    let min_y = y1.min(y2);
    let max_y = y1.max(y2);
    x >= box_.left - margin
        && x <= box_.right + margin
        && max_y >= box_.top - margin
        && min_y <= box_.bottom + margin
}

fn path_intersects_boxes(points: &[Point], boxes: &[BoundsBox], margin: f64) -> bool {
    for window in points.windows(2) {
        let (a, b) = (window[0], window[1]);
        for box_ in boxes {
            let hit = if (a.y - b.y).abs() < f64::EPSILON {
                intersects_horizontal(a.y, a.x, b.x, box_, margin)
            } else {
                intersects_vertical(a.x, a.y, b.y, box_, margin)
            };
            if hit {
                return true;
            }
        }
    }
    false
}

fn path_length(points: &[Point]) -> f64 {
    points
        .windows(2)
        .map(|window| (window[1].x - window[0].x).abs() + (window[1].y - window[0].y).abs())
        .sum()
}

/// Route one net line, honouring an operator override when there is one.
/// Mirrors `buildOrthogonalNetPath`.
pub fn route_net_line(
    line: &NetLine,
    boxes: &[BoundsBox],
    override_: Option<&WireRoute>,
) -> Vec<Point> {
    let start = override_
        .and_then(|route| route.start.as_ref())
        .map(|point| Point {
            x: point.x,
            y: point.y,
        })
        .unwrap_or(line.start);
    let end = override_
        .and_then(|route| route.end.as_ref())
        .map(|point| Point {
            x: point.x,
            y: point.y,
        })
        .unwrap_or(line.end);

    if let Some(route) = override_ {
        if !route.waypoints.is_empty() {
            let mut points = vec![start];
            points.extend(route.waypoints.iter().map(|point| Point {
                x: point.x,
                y: point.y,
            }));
            points.push(end);
            return orthogonal_run_through(&points);
        }
        let mode = if route.mode == "vhv" {
            RouteMode::Vhv
        } else {
            RouteMode::Hvh
        };
        return route_points(start, end, mode, route.mid);
    }

    // A symbol the wire starts or ends inside is not an obstacle to it: every
    // wire has to reach into its own pins.
    let blocking: Vec<BoundsBox> = boxes
        .iter()
        .copied()
        .filter(|box_| !box_.contains(start.x, start.y) && !box_.contains(end.x, end.y))
        .collect();

    let near_vertical_same_side = (start.x - end.x).abs() < 12.0 && (start.y - end.y).abs() > 56.0;

    struct Candidate {
        mode: RouteMode,
        mid: f64,
        preference: u8,
    }
    let mut candidates: Vec<Candidate> = Vec::new();

    let x_mid_base = snap(start.x + (end.x - start.x) / 2.0);
    let x_candidates: Vec<f64> = if near_vertical_same_side {
        [-100.0, -160.0, -60.0, 80.0, 140.0, 0.0]
            .iter()
            .map(|offset| snap(start.x + offset))
            .collect()
    } else {
        [0.0, 80.0, -80.0, 160.0, -160.0]
            .iter()
            .map(|offset| snap(x_mid_base + offset))
            .collect()
    };
    for x_mid in x_candidates {
        candidates.push(Candidate {
            mode: RouteMode::Hvh,
            mid: x_mid,
            preference: if near_vertical_same_side && x_mid < start.x {
                0
            } else {
                1
            },
        });
    }

    let y_mid_base = snap(start.y + (end.y - start.y) / 2.0);
    for offset in [0.0, 80.0, -80.0, 140.0, -140.0] {
        candidates.push(Candidate {
            mode: RouteMode::Vhv,
            mid: snap(y_mid_base + offset),
            preference: 2,
        });
    }

    let mut scored: Vec<(bool, u8, f64, Vec<Point>)> = candidates
        .into_iter()
        .map(|candidate| {
            let points = route_points(start, end, candidate.mode, candidate.mid);
            let blocked = path_intersects_boxes(&points, &blocking, OBSTACLE_MARGIN);
            let score = path_length(&points);
            (blocked, candidate.preference, score, points)
        })
        .collect();

    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.cmp(&b.1))
            .then(a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
    });

    scored
        .into_iter()
        .next()
        .map(|(_, _, _, points)| points)
        .unwrap_or_else(|| vec![start, end])
}

#[cfg(test)]
mod tests {
    use super::{canonicalize_authored_wire, Point};

    #[test]
    fn canonicalize_authored_wire_snaps_and_orthogonalizes_the_client_draft() {
        assert_eq!(
            canonicalize_authored_wire(&[Point { x: 1.0, y: 1.0 }, Point { x: 49.0, y: 41.0 },]),
            vec![
                Point { x: 0.0, y: 0.0 },
                Point { x: 40.0, y: 0.0 },
                Point { x: 40.0, y: 40.0 },
            ],
        );
    }
}
