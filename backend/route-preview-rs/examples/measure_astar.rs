//! Run with cargo run --release -p route-preview-rs --example measure_astar.
//! Each sample is 30 independent searches on an unchanged grid.
use route_preview_rs::astar::rrr_astar;
use route_preview_rs::grid::{LayerGrid, RouteGrid};
use std::time::Instant;

fn main() {
    for (name, short, goal_layer, layers, opening) in [
        ("short", true, 0, 2, None),
        ("same layer", false, 0, 2, None),
        ("opposite layer", false, 1, 2, None),
        ("two layers with barriers", false, 0, 2, Some(9)),
        ("single layer with barriers", false, 0, 1, Some(16)),
    ] {
        let mut planes: Vec<_> = (0..layers)
            .map(|_| RouteGrid::new(0., 0., 400., 300., 1.))
            .collect();
        if let Some(width) = opening {
            // Stagger gaps in parallel barriers on the starting layer.
            for i in 0..12 {
                for y in 0..=150 {
                    if (y + 9 * i) % 29 >= width {
                        planes[0].set(30 + 10 * i, y, true);
                    }
                }
            }
        }
        let grid = LayerGrid::from_hard(&planes);
        let mut goals = vec![false; layers];
        goals[goal_layer] = true;
        let (mut bends, mut vias, mut length) = (0, 0, 0.);
        let start = Instant::now();
        for i in 0..30 {
            let dest = if short { (28, 17) } else { (160, 65 + i) };
            let path = rrr_astar(&grid, &[(10, 10, 0)], dest, &goals, 0, &[], &[], 6.).unwrap();
            let mut previous = None;
            for pair in path.windows(2) {
                let (x, y, layer) = pair[0];
                let (nx, ny, next_layer) = pair[1];
                if layer != next_layer {
                    vias += 1;
                    continue;
                }
                let direction = (nx as i32 - x as i32, ny as i32 - y as i32);
                if previous.is_some() && previous != Some(direction) {
                    bends += 1;
                }
                previous = Some(direction);
                length += (direction.0 as f64).hypot(direction.1 as f64);
            }
        }
        println!(
            "{name}: {:?} bends={bends} vias={vias} length={length:.1}",
            start.elapsed()
        );
    }
}
