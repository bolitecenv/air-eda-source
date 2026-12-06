//! Join a pad to the coarser board grid with a short, clearance-checked escape.
//! The small local grid is anchored at the physical pad center on its own side.
use super::*;
use route_preview_rs::{grid::RouteGrid, CopperShape, Scene};
use std::collections::VecDeque;

pub(super) struct Access {
    pub cell: (usize, usize, usize),
    pub segments: Vec<(usize, Segment)>,
    pub via: Option<Point>,
}

impl Access {
    pub fn surface(cell: (usize, usize, usize), path: &[Point]) -> Self {
        let segments = path
            .windows(2)
            .filter(|p| distance(p[0], p[1]) > 1e-6)
            .map(|p| {
                (
                    cell.2,
                    Segment {
                        x1: p[0].0,
                        y1: p[0].1,
                        x2: p[1].0,
                        y2: p[1].1,
                    },
                )
            })
            .collect();
        Self {
            cell,
            segments,
            via: None,
        }
    }
}

fn local(shape: &CopperShape, gap: f64, origin: Point, radius: f64) -> bool {
    let (x0, y0, x1, y1) = shape.bounds();
    x0 - gap <= origin.0 + radius
        && x1 + gap >= origin.0 - radius
        && y0 - gap <= origin.1 + radius
        && y1 + gap >= origin.1 - radius
}

fn via_obstacles(
    project: &Project,
    pads: &[BoardPad],
    net: &str,
    origin: Point,
    radius: f64,
    diameter: f64,
    drill: f64,
) -> Vec<(CopperShape, f64)> {
    let rules = &project.design_rules;
    let mut out = Vec::new();
    let mut add = |shape: CopperShape, gap| {
        if local(&shape, gap, origin, radius) {
            out.push((shape, gap));
        }
    };
    for p in pads {
        add(
            CopperShape::pad(p.land().routing_land(), p.w, p.h),
            diameter / 2. + rules.min_via_pad_clearance,
        );
    }
    for t in &project.board.traces {
        let gap = if t.layer == "board_outline" {
            rules.min_edge_clearance
        } else if t.net_name.as_deref() != Some(net) && t.layer.ends_with("_copper") {
            rules.min_via_track_clearance
        } else {
            continue;
        };
        add(
            CopperShape::Capsule {
                a: (t.x1, t.y1),
                b: (t.x2, t.y2),
                r: t.width / 2.,
            },
            diameter / 2. + gap,
        );
    }
    for v in &project.board.vias {
        let p = (v.x, v.y);
        add(
            CopperShape::Capsule { a: p, b: p, r: 0. },
            ((diameter + v.diameter) / 2. + rules.min_via_clearance)
                .max((drill + v.drill) / 2. + rules.min_via_hole_clearance),
        );
    }
    out
}

pub(super) fn accesses(
    project: &Project,
    pads: &[BoardPad],
    pad: &BoardPad,
    net: &str,
    hard: &[RouteGrid],
    scenes: &[Scene],
    refine: bool,
) -> Vec<Access> {
    let (width, diameter, drill) = pour_stitch_geometry(project, net);
    let origin = center(pad);
    let top = if side(pad) == "back_copper" {
        hard.len() - 1
    } else {
        0
    };
    for (step, limit) in [
        ((width / 6.).clamp(0.15, 0.5), 96),
        ((width / 24.).clamp(0.06, 0.15), 192),
    ] {
        let half = ((diameter * 5. / step).ceil() as usize).clamp(12, limit);
        let window = SearchWindow { origin, step, half };
        let barrel = via_obstacles(project, pads, net, origin, window.radius(), diameter, drill);
        let sites = search_local(window, top, diameter, hard, scenes, &barrel);
        if !refine || !sites.is_empty() {
            return sites;
        }
    }
    Vec::new()
}

struct SearchWindow {
    origin: Point,
    step: f64,
    half: usize,
}

impl SearchWindow {
    fn radius(&self) -> f64 {
        self.half as f64 * self.step
    }
}

fn search_local(
    window: SearchWindow,
    top: usize,
    diameter: f64,
    hard: &[RouteGrid],
    scenes: &[Scene],
    barrel: &[(CopperShape, f64)],
) -> Vec<Access> {
    let radius = window.radius();
    let SearchWindow { origin, step, half } = window;
    let n = 2 * half + 1;
    let world = |id: usize| {
        (
            origin.0 + ((id % n) as f64 - half as f64) * step,
            origin.1 + ((id / n) as f64 - half as f64) * step,
        )
    };
    let field = &scenes[top];
    let nearby: Vec<_> = field
        .keepouts
        .iter()
        .filter(|(s, g)| local(s, *g, origin, radius + step))
        .collect();
    let clear = |a, b| {
        nearby
            .iter()
            .all(|(s, g)| s.distance_to_segment(a, b) >= *g - 1e-8)
    };
    let mut out = Vec::<Access>::new();
    let seed = half * n + half;
    let mut parent = vec![usize::MAX; n * n];
    parent[seed] = seed;
    let mut queue = VecDeque::from([seed]);
    while let Some(id) = queue.pop_front() {
        let p = world(id);
        for l in std::iter::once(top).chain((0..hard.len()).filter(|&l| l != top)) {
            let grid = &hard[l];
            let (c, r) = grid.cell_of(p.0, p.1);
            let target = grid.center(c, r);
            if grid.is_blocked(c, r)
                || distance(p, target) > grid.cell
                || out.iter().any(|entry| {
                    entry.cell.2 == l
                        && distance(grid.center(entry.cell.0, entry.cell.1), target)
                            < diameter * 1.5
                })
            {
                continue;
            }
            if out.iter().filter(|a| a.cell.2 == l).count() >= 3 {
                continue;
            }
            if l != top
                && barrel
                    .iter()
                    .any(|(shape, gap)| shape.distance_to_point(p) < *gap + 0.02)
            {
                continue;
            }
            if !scenes[l].segment_is_clear(p, target) {
                continue;
            }
            let mut chain = vec![p];
            let mut cur = id;
            while cur != seed {
                cur = parent[cur];
                chain.push(world(cur));
            }
            chain.reverse();
            // Pull the short escape taut, retaining only bends needed to clear copper.
            let mut path = vec![origin];
            let mut at = 0;
            while at + 1 < chain.len() {
                let next = (at + 1..chain.len())
                    .rev()
                    .find(|&i| clear(chain[at], chain[i]))
                    .unwrap_or(at + 1);
                path.push(chain[next]);
                at = next;
            }
            let mut entry = Access::surface((c, r, top), &path);
            entry.cell.2 = l;
            if l != top {
                entry.via = Some(p);
            }
            if distance(p, target) > 1e-6 {
                entry.segments.push((
                    l,
                    Segment {
                        x1: p.0,
                        y1: p.1,
                        x2: target.0,
                        y2: target.1,
                    },
                ));
            }
            out.push(entry);
        }
        if out.len() == 3 * hard.len() {
            break;
        }
        let x = id % n;
        let y = id / n;
        for (dx, dy) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ] {
            let (Some(xx), Some(yy)) = (x.checked_add_signed(dx), y.checked_add_signed(dy)) else {
                continue;
            };
            if xx >= n || yy >= n {
                continue;
            }
            let next = yy * n + xx;
            if parent[next] != usize::MAX {
                continue;
            }
            if clear(p, world(next)) {
                parent[next] = id;
                queue.push_back(next);
            }
        }
    }
    out
}

