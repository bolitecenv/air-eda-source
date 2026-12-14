//! Construct the same drag geometry for live requests and board measurements.
use crate::common::{footprint::BoardPad, geometry::board_outline_polygon};
use core_rs::Project;
pub fn drag_project(project: &Project) -> route_preview_rs::drag::Project {
    route_preview_rs::drag::Project {
        design_rules: project.design_rules.clone(),
        board: route_preview_rs::drag::Board {
            traces: project.board.traces.clone(),
            vias: project.board.vias.clone(),
            layer_count: project.board.layer_count,
            diff_pair_constraints: project.board.diff_pair_constraints.clone(),
            outline: board_outline_polygon(&project.board),
            zones: project
                .board
                .zones
                .iter()
                .map(|z| route_preview_rs::drag::Zone {
                    net_name: z.net_name.clone(),
                    layer: z.layer.clone(),
                })
                .collect(),
        },
    }
}
pub fn drag_pads(pads: &[BoardPad]) -> Vec<route_preview_rs::drag::BoardPad> {
    pads.iter()
        .map(|p| route_preview_rs::drag::BoardPad {
            cx: p.cx,
            cy: p.cy,
            w: p.w,
            h: p.h,
            net: p.net.clone(),
            side: p.side.clone(),
            plated: p.plated,
            bounds: p.bounds(),
            land: p.land().routing_land(),
        })
        .collect()
}
