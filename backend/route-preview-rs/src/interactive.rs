//! Manual route search extracted from board.rs. Native and WASM use identical
//! grid resolution, pad escapes, A* tie-breaking and partial-route selection.
use crate::astar::{rrr_astar, simplify_cells};
use crate::geometry::*;
use crate::grid::{LayerGrid, RouteGrid};
use crate::{quick_leg, Scene, Segment};

#[derive(Debug, Clone, Copy)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
#[derive(Debug, Clone)]
pub struct Leg {
    pub start: Point,
    pub end: Point,
    pub start_pad_rect: Option<(f64, f64, f64, f64)>,
    pub start_is_pad: bool,
    pub end_is_pad: bool,
    pub end_on_copper: bool,
}
const INTERACTIVE_GOAL_RELAX: f64 = 30.0;

pub fn route_leg(scene: &Scene, resolved: &mut Leg) -> Option<Vec<Segment>> {
    if let Some(segments) = quick_leg(
        scene,
        (resolved.start.x, resolved.start.y),
        (resolved.end.x, resolved.end.y),
    ) {
        return Some(segments);
    }
    let mut apart = resolved.clone();
    let separate = route_on(scene, &mut apart, true, false);
    if let Some((segments, true)) = &separate {
        *resolved = apart;
        return Some(segments.clone());
    }
    let mut through = resolved.clone();
    match route_on(scene, &mut through, false, false) {
        Some((segments, true)) => {
            *resolved = through;
            Some(segments)
        }
        other => match separate {
            Some((segments, _)) => {
                *resolved = apart;
                Some(segments)
            }
            None => other.map(|(segments, _)| {
                *resolved = through;
                segments
            }),
        },
    }
}

/// Block, on the leg's grid, the band where a track centred there would
/// overlap this net's own tracks on the layer, except close to the leg's two
/// ends, where it has to leave and meet them.
fn block_own_copper(scene: &Scene, resolved: &Leg, grid: &mut RouteGrid) {
    let ends = [
        (resolved.start.x, resolved.start.y),
        (resolved.end.x, resolved.end.y),
    ];
    for trace in &scene.own_copper {
        let band = trace.radius;
        let exempt = band + 2.0 * grid.cell;
        let (c0, r0) = grid.cell_of(
            trace.a.0.min(trace.b.0) - band,
            trace.a.1.min(trace.b.1) - band,
        );
        let (c1, r1) = grid.cell_of(
            trace.a.0.max(trace.b.0) + band,
            trace.a.1.max(trace.b.1) + band,
        );
        for r in r0..=r1 {
            for c in c0..=c1 {
                let (x, y) = grid.center(c, r);
                if ends
                    .iter()
                    .any(|end| (end.0 - x).hypot(end.1 - y) <= exempt)
                {
                    continue;
                }
                if point_segment_distance(x, y, trace.a.0, trace.a.1, trace.b.0, trace.b.1) < band {
                    grid.set(c, r, true);
                }
            }
        }
    }
}

/// One routing attempt. Returns the leg and whether it reaches its target.
pub fn route_on(
    scene: &Scene,
    resolved: &mut Leg,
    avoid_own_copper: bool,
    require_complete: bool,
) -> Option<(Vec<Segment>, bool)> {
    let grid = build_interactive_grid(scene, resolved);
    route_on_grid(scene, resolved, avoid_own_copper, require_complete, grid)
}

/// A bulk search evaluates many legs. Coarsen its grid to bound A* memory
/// while retaining the interactive router's physical endpoint and clearance checks.
pub fn complete_power_leg(
    scene: &Scene,
    start: (f64, f64),
    end: (f64, f64),
) -> Option<Vec<Segment>> {
    let mut leg = Leg {
        start: Point {
            x: start.0,
            y: start.1,
        },
        end: Point { x: end.0, y: end.1 },
        start_pad_rect: None,
        start_is_pad: true,
        end_is_pad: true,
        end_on_copper: true,
    };
    let grid = build_bounded_grid(scene, &leg, 160_000);
    route_on_grid(scene, &mut leg, false, true, grid)
        .and_then(|(segments, complete)| complete.then_some(segments))
}

fn route_on_grid(
    scene: &Scene,
    resolved: &mut Leg,
    avoid_own_copper: bool,
    require_complete: bool,
    mut hard: RouteGrid,
) -> Option<(Vec<Segment>, bool)> {
    let obstacles = scene;
    if avoid_own_copper {
        block_own_copper(scene, resolved, &mut hard);
    }
    let hard = hard;
    let start_point = (resolved.start.x, resolved.start.y);
    let end_point = (resolved.end.x, resolved.end.y);
    let start_is_pad = resolved.start_is_pad;
    let end_is_pad = resolved.end_is_pad;
    let start_pad_rect = resolved.start_pad_rect;
    // Every way out of each pad end that clears the copper, best-facing first.
    // The first direction alone can open into a pocket the other end cannot
    // be reached from, which used to drop a pad the cursor was right on.
    let escapes = |pad: (f64, f64), towards: (f64, f64)| -> Vec<Option<Vec<(f64, f64)>>> {
        if hard.is_blocked_at(pad.0, pad.1) {
            pad_escapes(&hard, obstacles, pad, towards)
                .into_iter()
                .map(Some)
                .collect()
        } else {
            vec![None]
        }
    };
    let start_options = if start_is_pad {
        escapes(start_point, end_point)
    } else {
        vec![None]
    };
    if start_options.is_empty() {
        // Boxed in on every side by copper it may not touch.
        return None;
    }
    let end_options = if end_is_pad {
        escapes(end_point, start_point)
    } else {
        vec![None]
    };
    let cell_of_stub = |stub: &Option<Vec<(f64, f64)>>, fallback: (f64, f64)| match stub {
        Some(points) => hard.cell_of_exact(*points.last().expect("an escape ends at a grid cell")),
        None => hard.cell_of(fallback.0, fallback.1),
    };
    // A free-space end on an obstacle moves to the nearest free cell first.
    let cursor_cell = hard.cell_of(end_point.0, end_point.1);
    if require_complete && !end_is_pad && hard.is_blocked(cursor_cell.0, cursor_cell.1) {
        return None;
    }
    let mut free_goal = cursor_cell;
    if !end_is_pad && hard.is_blocked(free_goal.0, free_goal.1) {
        let radius = (INTERACTIVE_GOAL_RELAX / hard.cell).ceil() as usize;
        if let Some(free) = nearest_free_cell(
            &hard,
            free_goal,
            hard.cell_of(start_point.0, start_point.1),
            radius,
        ) {
            free_goal = free;
        }
    }

    struct Plan {
        start_stub: Option<Vec<(f64, f64)>>,
        start: (usize, usize),
        end_stub: Option<Vec<(f64, f64)>>,
        goal: (usize, usize),
        complete: bool,
        miss: f64,
        path: Option<Vec<(usize, usize, usize)>>,
    }
    let grid = LayerGrid::from_hard(std::slice::from_ref(&hard));
    let mut best: Option<Plan> = None;
    for start_stub in start_options {
        let start = cell_of_stub(&start_stub, start_point);
        if hard.is_blocked(start.0, start.1) {
            continue;
        }
        // A* can prove the common reachable case directly. Flood-fill only
        // when normal interactive routing needs the best partial endpoint.
        let goals: Vec<_> = if end_is_pad {
            end_options
                .iter()
                .map(|stub| (stub.clone(), cell_of_stub(stub, end_point)))
                .collect()
        } else {
            vec![(None, free_goal)]
        };
        for (end_stub, goal) in goals {
            if hard.is_blocked(goal.0, goal.1) {
                continue;
            }
            if let Some(path) = rrr_astar(
                &grid,
                &[(start.0, start.1, 0)],
                goal,
                &[true],
                0,
                &[],
                &[],
                6.0,
            ) {
                best = Some(Plan {
                    start_stub: start_stub.clone(),
                    start,
                    end_stub,
                    goal,
                    complete: true,
                    miss: 0.0,
                    path: Some(path),
                });
                break;
            }
        }
        if best.is_some() {
            break;
        }
        if require_complete {
            continue;
        }
        let reach = reachable_cells(&hard, start);
        let reached = |cell: (usize, usize)| reach[cell.1 * hard.cols + cell.0];
        let complete = if end_is_pad {
            end_options
                .iter()
                .map(|stub| (stub.clone(), cell_of_stub(stub, end_point)))
                .find(|(_, goal)| reached(*goal))
        } else {
            reached(free_goal).then_some((None, free_goal))
        };
        if let Some((end_stub, goal)) = complete {
            best = Some(Plan {
                start_stub,
                start,
                end_stub,
                goal,
                complete: true,
                miss: 0.0,
                path: None,
            });
            break;
        }
        // Walled off from the cursor: run as close to it as the copper allows,
        // provided that gets the leg out of its own pad at all.
        let target = if end_is_pad { cursor_cell } else { free_goal };
        let near = nearest_reached_cell(&hard, &reach, target);
        let miss = cell_distance(near, target);
        let better = best
            .as_ref()
            .is_none_or(|plan| !plan.complete && miss < plan.miss);
        let leaves_pad = start_pad_rect.is_none_or(|(cx, cy, hw, hh)| {
            let (x, y) = hard.center(near.0, near.1);
            (x - cx).abs() > hw || (y - cy).abs() > hh
        });
        if near != start && better && leaves_pad {
            best = Some(Plan {
                start_stub,
                start,
                end_stub: None,
                goal: near,
                complete: false,
                miss,
                path: None,
            });
        }
    }
    let plan = best?;
    let start = plan.start;
    let goal = plan.goal;
    let start_escape = plan.start_stub;
    let end_escape = plan.end_stub;
    if !plan.complete {
        // The leg ends short of the pad or copper it was aimed at: not a
        // completion.
        resolved.end_is_pad = false;
        resolved.end_on_copper = false;
    }
    // A free-space end sits on the grid cell it was routed to: the cursor is
    // only intent, and ending exactly on it left a sliver of a last segment.
    if !plan.complete || (!end_is_pad && !resolved.end_on_copper) {
        let (x, y) = hard.center(goal.0, goal.1);
        resolved.end = Point { x, y };
    }
    let complete = plan.complete;
    let path = match plan.path {
        Some(path) => path,
        None => rrr_astar(
            &grid,
            &[(start.0, start.1, 0)],
            goal,
            &[true],
            0,
            &[],
            &[],
            6.0,
        )?,
    };
    let cells: Vec<(usize, usize)> = path.iter().map(|(c, r, _)| (*c, *r)).collect();
    let mut points = Vec::with_capacity(cells.len() + 6);
    match &start_escape {
        Some(stub) => points.extend(stub.iter().copied()),
        None => points.push((resolved.start.x, resolved.start.y)),
    }
    points.extend(
        simplify_cells(&cells)
            .into_iter()
            .map(|(c, r)| grid.center(c, r)),
    );
    match &end_escape {
        Some(stub) => points.extend(stub.iter().rev().copied()),
        None => points.push((resolved.end.x, resolved.end.y)),
    }
    points.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6);
    remove_collinear_points(&mut points);
    // A free-space end is only where the cursor was: a last step of a cell
    // or two past the final corner is a sliver, so the leg ends at the corner.
    if !end_is_pad && !resolved.end_on_copper && points.len() >= 3 {
        let (a, b) = (points[points.len() - 2], points[points.len() - 1]);
        if (b.0 - a.0).hypot(b.1 - a.1) <= 2.0 * hard.cell + 1e-9 {
            points.pop();
            resolved.end = Point { x: a.0, y: a.1 };
        }
    }
    // The candidate is offered only if every segment keeps the rules'
    // clearance from the real copper; the grid is a search aid, not the check.
    if !points
        .windows(2)
        .all(|pair| obstacles.segment_is_clear(pair[0], pair[1]))
    {
        return None;
    }
    Some((
        points
            .windows(2)
            .map(|pair| Segment {
                bulge: 0.0,
                x1: pair[0].0,
                y1: pair[0].1,
                x2: pair[1].0,
                y2: pair[1].1,
            })
            .collect(),
        complete,
    ))
}

/// Cell size of the interactive leg's grid (0.05 mm), and how far past the
/// two ends it reaches (8 mm). A fine, local grid lets a track use a gap the
/// rules allow; the board-wide autorouter grid is 0.2 mm with conservative
/// halos and used to refuse gaps that were plainly wide enough.
const INTERACTIVE_CELL: f64 = 0.5;
const INTERACTIVE_WINDOW: f64 = 80.0;
const INTERACTIVE_MAX_CELLS: usize = 3_000_000;

/// The grid one interactive leg is routed on: a window around its two ends,
/// each cell blocked exactly when a track centred there would break a
/// clearance. Moves between cell centres can pass a little nearer an
/// obstacle than either centre, so every keepout is widened by the largest
/// such shortfall (half a cell diagonal).
fn grid_layout(scene: &Scene, resolved: &Leg, max_cells: usize) -> (f64, f64, f64, f64, f64) {
    let (sx, sy, ex, ey) = (
        resolved.start.x,
        resolved.start.y,
        resolved.end.x,
        resolved.end.y,
    );
    let (mut min_x, mut min_y) = (
        sx.min(ex) - INTERACTIVE_WINDOW,
        sy.min(ey) - INTERACTIVE_WINDOW,
    );
    let (mut max_x, mut max_y) = (
        sx.max(ex) + INTERACTIVE_WINDOW,
        sy.max(ey) + INTERACTIVE_WINDOW,
    );
    let outline = &scene.outline;
    if let Some(outline) = &outline {
        let (ox0, oy0, ox1, oy1) = outline.iter().fold(
            (
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ),
            |(a, b, c, d), p| (a.min(p[0]), b.min(p[1]), c.max(p[0]), d.max(p[1])),
        );
        min_x = min_x.max(ox0);
        min_y = min_y.max(oy0);
        max_x = max_x.min(ox1);
        max_y = max_y.min(oy1);
    }
    let mut cell = INTERACTIVE_CELL;
    while ((max_x - min_x) / cell) * ((max_y - min_y) / cell) > max_cells as f64 {
        cell *= 2.0;
    }
    // Put a cell centre exactly on the start. Otherwise every leg opened with
    // a sliver from the start to the nearest centre, and a run that should
    // have carried straight on from a track sat a fraction of a cell beside it.
    if sx >= min_x && sy >= min_y {
        min_x = sx - ((sx - min_x) / cell).floor() * cell;
        min_y = sy - ((sy - min_y) / cell).floor() * cell;
    }
    (min_x, min_y, max_x, max_y, cell)
}

pub fn empty_interactive_grid(scene: &Scene, resolved: &Leg) -> RouteGrid {
    let (min_x, min_y, max_x, max_y, cell) = grid_layout(scene, resolved, INTERACTIVE_MAX_CELLS);
    RouteGrid::new(min_x, min_y, max_x, max_y, cell)
}

pub fn build_interactive_grid(scene: &Scene, resolved: &Leg) -> RouteGrid {
    build_bounded_grid(scene, resolved, INTERACTIVE_MAX_CELLS)
}

pub fn build_bounded_grid(scene: &Scene, resolved: &Leg, max_cells: usize) -> RouteGrid {
    let (min_x, min_y, max_x, max_y, cell) =
        grid_layout(scene, resolved, max_cells.clamp(1, INTERACTIVE_MAX_CELLS));
    let mut grid = RouteGrid::new(min_x, min_y, max_x, max_y, cell);
    let outline = &scene.outline;
    let slack = cell * std::f64::consts::FRAC_1_SQRT_2;
    for (shape, gap) in &scene.keepouts {
        let reach = gap + slack;
        let (x0, y0, x1, y1) = shape.bounds();
        if x1 + reach < min_x || x0 - reach > max_x || y1 + reach < min_y || y0 - reach > max_y {
            continue;
        }
        let (c0, r0) = grid.cell_of(x0 - reach, y0 - reach);
        let (c1, r1) = grid.cell_of(x1 + reach, y1 + reach);
        for r in r0..=r1 {
            for c in c0..=c1 {
                if !grid.is_blocked(c, r) && shape.distance_to_point(grid.center(c, r)) < reach {
                    grid.set(c, r, true);
                }
            }
        }
    }
    if let Some(outline) = &outline {
        let edge = scene.edge + slack;
        for r in 0..grid.rows {
            for c in 0..grid.cols {
                if grid.is_blocked(c, r) {
                    continue;
                }
                let (px, py) = grid.center(c, r);
                if !point_in_polygon(px, py, outline)
                    || point_polygon_boundary_distance(px, py, outline) < edge
                {
                    grid.set(c, r, true);
                }
            }
        }
    }
    grid
}

/// Stubs out of the pad at `pad`, one per direction that has one: straight
/// along an axis, then onto the centre of the first free grid cell. Axes
/// pointing towards `towards` come first. Each stub starts at the pad centre;
/// a direction whose stub cannot clear the surrounding copper within a few
/// millimetres is left out.
pub fn pad_escapes(
    grid: &RouteGrid,
    obstacles: &Scene,
    pad: (f64, f64),
    towards: (f64, f64),
) -> Vec<Vec<(f64, f64)>> {
    let mut found = Vec::new();
    const REACH: f64 = 30.0;
    const STEP: f64 = 0.5;
    let mut directions = [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)];
    directions.sort_by(|a: &(f64, f64), b: &(f64, f64)| {
        let score = |d: &(f64, f64)| d.0 * (towards.0 - pad.0) + d.1 * (towards.1 - pad.1);
        score(b).total_cmp(&score(a))
    });
    for (dx, dy) in directions {
        let mut distance = STEP;
        while distance <= REACH {
            let out = (pad.0 + dx * distance, pad.1 + dy * distance);
            if !obstacles.segment_is_clear(pad, out) {
                // The stub only grows from here, so it stays blocked.
                break;
            }
            let cell = grid.cell_of(out.0, out.1);
            if !grid.is_blocked(cell.0, cell.1) {
                let centre = grid.center(cell.0, cell.1);
                // Run out level with the cell centre, then step across to it:
                // the stub stays straight and the jog onto the grid square.
                let aligned = if dx != 0.0 {
                    (centre.0, pad.1)
                } else {
                    (pad.0, centre.1)
                };
                if obstacles.segment_is_clear(pad, aligned)
                    && obstacles.segment_is_clear(aligned, centre)
                {
                    found.push(vec![pad, aligned, centre]);
                    break;
                }
            }
            distance += STEP;
        }
    }
    found
}

/// Drop vertices that sit on the straight line between their neighbours.
fn remove_collinear_points(points: &mut Vec<(f64, f64)>) {
    let mut index = 1;
    while index + 1 < points.len() {
        let (a, b, c) = (points[index - 1], points[index], points[index + 1]);
        let cross = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
        let forward = (b.0 - a.0) * (c.0 - b.0) + (b.1 - a.1) * (c.1 - b.1);
        if cross.abs() < 1e-9 && forward >= 0.0 {
            points.remove(index);
        } else {
            index += 1;
        }
    }
}

/// Which free cells can be reached from `start`, by the router's eight moves
/// with no diagonal squeezing between two blocked cells. Indexed row-major.
pub fn reachable_cells(grid: &RouteGrid, start: (usize, usize)) -> Vec<bool> {
    let index = |c: usize, r: usize| r * grid.cols + c;
    let mut seen = vec![false; grid.cols * grid.rows];
    if grid.is_blocked(start.0, start.1) {
        return seen;
    }
    let mut queue = std::collections::VecDeque::from([start]);
    seen[index(start.0, start.1)] = true;
    while let Some((c, r)) = queue.pop_front() {
        for (dc, dr) in [
            (1i64, 0i64),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ] {
            let nc = c as i64 + dc;
            let nr = r as i64 + dr;
            if nc < 0 || nr < 0 || nc >= grid.cols as i64 || nr >= grid.rows as i64 {
                continue;
            }
            let (nc, nr) = (nc as usize, nr as usize);
            if seen[index(nc, nr)] || grid.is_blocked(nc, nr) {
                continue;
            }
            if dc != 0 && dr != 0 && (grid.is_blocked(nc, r) || grid.is_blocked(c, nr)) {
                continue;
            }
            seen[index(nc, nr)] = true;
            queue.push_back((nc, nr));
        }
    }
    seen
}

pub fn cell_distance(a: (usize, usize), b: (usize, usize)) -> f64 {
    let dc = a.0 as f64 - b.0 as f64;
    let dr = a.1 as f64 - b.1 as f64;
    (dc * dc + dr * dr).sqrt()
}

/// The reached cell nearest `goal`.
pub fn nearest_reached_cell(
    grid: &RouteGrid,
    reach: &[bool],
    goal: (usize, usize),
) -> (usize, usize) {
    let mut best = ((0, 0), f64::INFINITY);
    for r in 0..grid.rows {
        for c in 0..grid.cols {
            if reach[r * grid.cols + c] {
                let distance = cell_distance((c, r), goal);
                if distance < best.1 {
                    best = ((c, r), distance);
                }
            }
        }
    }
    best.0
}

/// The free cell nearest `goal`, searched ring by ring out to `radius` cells.
/// Of equally near cells, the one closer to `start` wins, so a leg stops on
/// the near side of an obstacle rather than reaching round it.
pub fn nearest_free_cell(
    grid: &RouteGrid,
    goal: (usize, usize),
    start: (usize, usize),
    radius: usize,
) -> Option<(usize, usize)> {
    let distance = |a: (usize, usize), b: (usize, usize)| {
        let dc = a.0 as f64 - b.0 as f64;
        let dr = a.1 as f64 - b.1 as f64;
        dc * dc + dr * dr
    };
    let mut best: Option<((usize, usize), f64, f64)> = None;
    for ring in 1..=radius as i64 {
        for dr in -ring..=ring {
            for dc in -ring..=ring {
                if dc.abs() != ring && dr.abs() != ring {
                    continue;
                }
                let c = goal.0 as i64 + dc;
                let r = goal.1 as i64 + dr;
                if c < 0 || r < 0 || c >= grid.cols as i64 || r >= grid.rows as i64 {
                    continue;
                }
                let cell = (c as usize, r as usize);
                if grid.is_blocked(cell.0, cell.1) {
                    continue;
                }
                let to_goal = distance(cell, goal);
                let to_start = distance(cell, start);
                let better = best.is_none_or(|(_, best_goal, best_start)| {
                    to_goal < best_goal - 1e-9
                        || ((to_goal - best_goal).abs() <= 1e-9 && to_start < best_start)
                });
                if better {
                    best = Some((cell, to_goal, to_start));
                }
            }
        }
        // A ring's corners lie farther out than the next ring's edge
        // midpoints, so look on until no nearer cell can remain.
        if let Some((_, best_goal, _)) = best {
            if ((ring + 1) * (ring + 1)) as f64 > best_goal {
                break;
            }
        }
    }
    best.map(|(cell, _, _)| cell)
}
