//! Try layer changes along the path when neither surface offers a complete leg.
use super::*;
use route_preview_rs::{
    astar::{rrr_astar, simplify_cells},
    grid::{LayerGrid, RouteGrid},
    interactive::{build_bounded_grid, pad_escapes, Leg, Point as GridPoint},
    Scene,
};

fn pad_access(hard: &RouteGrid, scene: &Scene, p: Point, towards: Point) -> Vec<Vec<Point>> {
    let (x, y) = hard.cell_of(p.0, p.1);
    let at = hard.center(x, y);
    if !hard.is_blocked(x, y) && scene.segment_is_clear(p, at) {
        return vec![vec![p, at]];
    }
    pad_escapes(hard, scene, p, towards)
}

pub(super) fn route(
    project: &mut Project,
    pads: &[BoardPad],
    a: &BoardPad,
    b: &BoardPad,
    net: &str,
    search: Search,
) -> bool {
    let (width, diameter, drill) = pour_stitch_geometry(project, net);
    let names = if search == Search::InnerLayers {
        copper_layers(project.board.layer_count)
    } else {
        copper_layers(2)
    };
    let start = center(a);
    let end = center(b);
    let leg = Leg {
        start: GridPoint {
            x: start.0,
            y: start.1,
        },
        end: GridPoint { x: end.0, y: end.1 },
        start_pad_rect: None,
        start_is_pad: true,
        end_is_pad: true,
        end_on_copper: true,
    };
    let scenes: Vec<_> = names
        .iter()
        .map(|layer| routing_scene(project, pads, net, width, layer))
        .collect();
    let hard = scenes
        .iter()
        .map(|scene| build_bounded_grid(scene, &leg, 200_000 / names.len()))
        .collect::<Vec<_>>();
    let mut grid = LayerGrid::from_hard(&hard);
    let mut via_grid = RouteGrid {
        cell: grid.cell,
        min_x: grid.min_x,
        min_y: grid.min_y,
        cols: grid.cols,
        rows: grid.rows,
        blocked: vec![false; grid.cols * grid.rows],
    };
    let rules = &project.design_rules;
    for p in pads {
        let band = diameter + 2. * rules.min_via_pad_clearance;
        via_grid.block_rect(p.cx, p.cy, p.w + band, p.h + band);
    }
    for t in &project.board.traces {
        if t.net_name.as_deref() != Some(net)
            && (t.layer.ends_with("_copper") || t.layer == "board_outline")
        {
            let clearance = if t.layer == "board_outline" {
                rules.min_edge_clearance
            } else {
                rules.min_via_track_clearance
            };
            via_grid.block_segment_with_radius(
                t.x1,
                t.y1,
                t.x2,
                t.y2,
                (diameter + t.width) / 2. + clearance,
            );
        }
    }
    for v in &project.board.vias {
        via_grid.block_disk_centres(
            v.x,
            v.y,
            ((diameter + v.diameter) / 2. + rules.min_via_clearance)
                .max((drill + v.drill) / 2. + rules.min_via_hole_clearance),
        );
    }
    grid.via_blocked = via_grid.blocked;

    let access = |p: &BoardPad, towards| {
        if search != Search::Layered && !p.plated {
            return super::fanout::accesses(
                project,
                pads,
                p,
                net,
                &hard,
                &scenes,
                matches!(search, Search::RefinedEscape | Search::InnerLayers),
            );
        }
        let mut result = Vec::new();
        for (l, layer) in names.iter().enumerate() {
            if p.plated || side(p) == *layer {
                for path in pad_access(&hard[l], &scenes[l], center(p), towards) {
                    let &(x, y) = path.last().unwrap();
                    let (c, r) = grid.cell_of(x, y);
                    result.push(super::fanout::Access::surface((c, r, l), &path));
                }
            }
        }
        result
    };
    let starts = access(a, end);
    let keys: Vec<_> = starts.iter().map(|a| a.cell).collect();
    if keys.is_empty() {
        return false;
    }
    for suffix in access(b, start) {
        let (c, r, l) = suffix.cell;
        let mut goal_layers = vec![false; names.len()];
        goal_layers[l] = true;
        let Some(cells) = rrr_astar(&grid, &keys, (c, r), &goal_layers, 0, &[], &[], diameter)
        else {
            continue;
        };
        let Some(prefix) = starts.iter().find(|a| Some(&a.cell) == cells.first()) else {
            continue;
        };
        let mut traces = prefix.segments.clone();
        let mut vias: Vec<_> = prefix.via.into_iter().collect();
        let mut valid = true;
        let mut runs = cells.chunk_by(|a, b| a.2 == b.2).peekable();
        while let Some(run) = runs.next() {
            let layer = run[0].2;
            let points = run.iter().map(|&(c, r, _)| (c, r)).collect::<Vec<_>>();
            let mut line: Vec<_> = simplify_cells(&points)
                .into_iter()
                .map(|(c, r)| grid.center(c, r))
                .collect();
            if runs.peek().is_some() {
                vias.push(*line.last().unwrap());
            }
            line.dedup_by(|a, b| distance(*a, *b) < 1e-6);
            for pair in line.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if !scenes[layer].segment_is_clear(a, b) {
                    valid = false;
                    break;
                }
                traces.push((
                    layer,
                    Segment {
                        bulge: 0.0,
                        x1: a.0,
                        y1: a.1,
                        x2: b.0,
                        y2: b.1,
                    },
                ));
            }
        }
        vias.extend(suffix.via);
        traces.extend(suffix.segments.into_iter().rev().map(|(layer, s)| {
            (
                layer,
                Segment {
                    bulge: 0.0,
                    x1: s.x2,
                    y1: s.y2,
                    x2: s.x1,
                    y2: s.y1,
                },
            )
        }));
        if !valid
            || traces.is_empty()
            || vias.iter().enumerate().any(|(i, v)| {
                vias[..i].iter().any(|w| {
                    distance(*v, *w)
                        < (diameter + rules.min_via_clearance)
                            .max(drill + rules.min_via_hole_clearance)
                })
            })
        {
            continue;
        }
        for (l, s) in traces {
            append_segments(project, net, &names[l], width, vec![s], "supply-link");
        }
        for (x, y) in vias {
            let b = &mut project.board;
            let id = next_copper_id(&b.traces, &b.vias, "supply-transfer");
            b.vias.push(BoardVia {
                id,
                x,
                y,
                diameter,
                drill,
                net_name: Some(net.into()),
                stack: None,
            });
        }
        return true;
    }
    false
}
