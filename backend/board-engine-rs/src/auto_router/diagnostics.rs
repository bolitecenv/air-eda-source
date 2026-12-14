//! Re-probe the final copper, not the transient MST queue. Each row
//! corresponds to a physical ratsnest edge between two pad-bearing islands.
pub mod hdi;
use super::*;
use crate::common::{
    connectivity::{board_connectivity, pour_pad_components},
    footprint::resolve_board_pads,
    geometry::board_outline_polygon,
    pour_geometry::resolved_copper_regions,
};
use crate::ComponentFootprint;
use core_rs::Project;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Default, Serialize)]
pub struct Exits {
    // A viable exit is a clear attachment plus one neighboring grid step
    // on the pad layer. This does not establish end-to-end reachability.
    pub pads: usize,
    /// Standard exits with only retained copper.
    pub fixed: bool,
    /// Standard exits with final copper.
    pub live: bool,
    /// Standard or extended exits with final copper.
    pub alternate: bool,
    pub has_copper: bool,
}
#[derive(Serialize)]
pub struct Gap {
    pub net: String,
    pub from: String,
    pub to: String,
    pub a: Exits,
    pub b: Exits,
    pub nearest_mm: f64,
}

pub fn diagnose_open(p: &Project, library: &HashMap<String, ComponentFootprint>) -> Vec<Gap> {
    let connectivity = board_connectivity(p, library);
    let open = connectivity.open_connections;
    if open.is_empty() {
        return vec![];
    }
    let filter: BTreeSet<_> = open.iter().map(|g| g.net_name.clone()).collect();
    let names = connectivity.nets.into_iter().map(|n| n.net_name).collect();
    let (routes, _, _) = collect_net_routes(p, library, Some(&names));
    let layers = copper_layers(p.board.layer_count);
    let hard: Vec<_> = layers
        .iter()
        .enumerate()
        .map(|(i, l)| build_route_grid(p, library, &routes, None, l, i, layers.len(), &[]))
        .collect();
    let grid = LayerGrid::from_hard(&hard);
    let via = ripup::via_spec_for_routes(p, &routes);
    let pads = resolve_board_pads(p, library);
    let regions = resolved_copper_regions(p, library);
    let graphics = crate::common::copper_graphics::resolved(p, library);
    let outline = board_outline_polygon(&p.board);
    let mut fixed = p.clone();
    fixed.board.vias = collect_kept_vias(p, None);
    fixed.board.traces = collect_kept_traces(p, None);
    let mut rows = vec![];
    for r in &routes {
        if !filter.contains(&r.name) {
            continue;
        }
        let roots = pour_pad_components(p, library, &regions, &r.name);
        let mut groups = HashMap::<usize, Exits>::new();
        let mut order = vec![];
        for (a, &root) in r.anchors.iter().zip(&roots.pads) {
            let group = groups.entry(root).or_default();
            if group.pads == 0 {
                order.push(root);
            }
            group.pads += 1;
            group.has_copper |= roots.traces.contains(&root)
                || roots.vias.contains(&root)
                || roots.regions.contains(&Some(root));
            if group.live {
                continue;
            }
            let viable = |project: &Project, cell: (usize, usize)| {
                let end = grid.center(cell.0, cell.1);
                let mut path = pad_attach((a.x, a.y), (a.pw / 2., a.ph / 2.), end);
                path.push(end);
                pad_layer_indexes(a.layer, layers.len()).iter().any(|&l| {
                    if grid.is_hard(l, cell.0, cell.1) {
                        return false;
                    }
                    let clear = |x, y| {
                        cleanup::segment_clears_board(
                            project,
                            &pads,
                            &project.board.traces,
                            &graphics,
                            outline.as_ref(),
                            &layers[l],
                            Some(&r.name),
                            r.width,
                            x,
                            y,
                            &|_| false,
                        )
                    };
                    path.windows(2).all(|w| clear(w[0], w[1]))
                        && (-1isize..=1).any(|dx| {
                            (-1isize..=1).any(|dy| {
                                let x = cell.0.wrapping_add_signed(dx);
                                let y = cell.1.wrapping_add_signed(dy);
                                (dx != 0 || dy != 0)
                                    && x < grid.cols
                                    && y < grid.rows
                                    && !grid.is_hard(l, x, y)
                                    && clear(end, grid.center(x, y))
                            })
                        })
                })
            };
            let normal = pad_escape_cells(&grid, a, via);
            group.live = normal.iter().any(|&c| viable(p, c));
            group.fixed |= group.live || normal.iter().any(|&c| viable(&fixed, c));
            group.alternate |=
                group.live || alternate_exits(&grid, a).iter().any(|&c| viable(p, c));
        }
        for (edge, ids) in open
            .iter()
            .filter(|e| e.net_name == r.name)
            .zip(order.windows(2))
        {
            let mut d = f64::INFINITY;
            for (a, &i) in r.anchors.iter().zip(&roots.pads) {
                if i != ids[0] {
                    continue;
                }
                for (b, &j) in r.anchors.iter().zip(&roots.pads) {
                    if j == ids[1] {
                        d = d.min((a.x - b.x).hypot(a.y - b.y));
                    }
                }
            }
            rows.push(Gap {
                net: r.name.clone(),
                from: edge.from.clone(),
                to: edge.to.clone(),
                a: groups[&ids[0]],
                b: groups[&ids[1]],
                nearest_mm: d / 10.,
            });
        }
    }
    rows
}
