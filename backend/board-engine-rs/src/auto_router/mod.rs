pub mod tuning;
pub use tuning::*;
pub mod astar;
mod bridge;
mod islands;
pub mod diagnostics;
pub mod cleanup;
pub mod clock;
pub mod engine;
pub mod grid;
pub mod length;
pub mod nets;
pub mod parallel;
pub mod pours;
pub mod progress;
pub mod ripup;
pub mod terminal_opt;
pub use astar::*;
pub use engine::*;
pub use grid::*;
pub use length::*;
pub use nets::*;
pub use pours::*;
pub use progress::*;
pub use ripup::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::footprint::PadLayer;

    fn anchor(x: f64, y: f64, size: f64) -> RouteAnchor {
        RouteAnchor {
            label: format!("pad-{x}-{y}"),
            x,
            y,
            ex: x + 10.0,
            ey: y,
            layer: PadLayer::Front,
            pw: size,
            ph: size,
        }
    }

    #[test]
    fn retained_plane_via_blocks_all_routing_layers_and_is_scored_as_a_short() {
        use core_rs::{BoardPart, BoardTrace, BoardVia, Project};
        use std::collections::{BTreeSet, HashMap};
        let mut project = Project::default();
        project.board.parts.push(BoardPart {
            lock: None,
            id: "fixture".into(),
            component_id: "fixture".into(),
            component_path: None,
            source_key: None,
            refdes: "U1".into(),
            footprint_ref: "unknown".into(),
            x: 0.0,
            y: 0.0,
            layer: "front".into(),
            rotation: 0.0,
            flipped: false,
        });
        let via = BoardVia {
            id: "power-stitch".into(),
            x: 50.0,
            y: 50.0,
            diameter: 6.0,
            drill: 3.0,
            net_name: Some("3V3".into()),
            stack: None,
        };
        project.board.vias.push(via.clone());
        let routes = vec![NetRoute {
            name: "UART".into(),
            width: 1.5,
            anchors: vec![anchor(10.0, 50.0, 5.0), anchor(90.0, 50.0, 5.0)],
        }];
        let filter = BTreeSet::from(["UART".to_string()]);
        for (index, layer) in copper_layers(4).iter().enumerate() {
            let grid = build_route_grid(
                &project,
                &HashMap::new(),
                &routes,
                Some(&filter),
                layer,
                index,
                4,
                &[],
            );
            let (x, y) = grid.cell_of(50.0, 50.0);
            assert!(grid.is_blocked(x, y), "retained barrel missing on {layer}");
            let (x, y) = grid.cell_of(50.0, 70.0);
            assert!(!grid.is_blocked(x, y), "keepout must remain bounded");
        }
        let candidate = RouteCandidate {
            traces: vec![BoardTrace {
                bulge: 0.0,
                id: "uart".into(),
                net_name: Some("UART".into()),
                layer: "in2_copper".into(),
                width: 1.5,
                x1: 10.0,
                y1: 50.0,
                x2: 90.0,
                y2: 50.0,
            }],
            vias: vec![],
            fallbacks: 0,
            unrouted_connections: vec![],
            wirelength: 80.0,
            nets_routed: 1,
        };
        let (cost, shorts) = score_candidate(&project, &HashMap::new(), &[], &[via], &candidate);
        assert_eq!(shorts, 1);
        assert!(cost >= 1_000_000.0);
    }

    #[test]
    fn connection_attempts_add_single_and_double_via_in_pad_fallbacks() {
        let grid = LayerGrid {
            cancellation: None,
            via_blocked: Vec::new(),
            cell: 2.0,
            min_x: 0.0,
            min_y: 0.0,
            cols: 100,
            rows: 100,
            layer_count: 2,
            own: vec![vec![-1; 10_000], vec![-1; 10_000]],
            hist: vec![vec![0u32; 10_000], vec![0u32; 10_000]],
        };

        // conn_index 0 (even) and no forced layer: the full set of variants.
        let attempts = connection_attempts(
            &grid,
            &anchor(20.0, 20.0, 8.0),
            &anchor(80.0, 80.0, 8.0),
            0,
            None,
            ViaSpec::default(),
        );

        assert_eq!(attempts.len(), 36);
        assert!(attempts[0].via_in_pad.is_empty());
        assert_eq!(
            attempts
                .iter()
                .filter(|attempt| attempt.via_in_pad.is_empty())
                .count(),
            25
        );
        assert_eq!(
            attempts
                .iter()
                .filter(|attempt| attempt.via_in_pad.len() == 1)
                .count(),
            10
        );
        let double_via = attempts
            .iter()
            .find(|attempt| attempt.via_in_pad.len() == 2)
            .unwrap();
        assert_eq!(double_via.starts[0].2, 1);
        assert_eq!(double_via.goal_layers, vec![false, true]);
    }

    #[test]
    fn connection_attempts_reject_via_in_pad_on_too_small_pad() {
        let grid = LayerGrid {
            cancellation: None,
            via_blocked: Vec::new(),
            cell: 2.0,
            min_x: 0.0,
            min_y: 0.0,
            cols: 100,
            rows: 100,
            layer_count: 2,
            own: vec![vec![-1; 10_000], vec![-1; 10_000]],
            hist: vec![vec![0u32; 10_000], vec![0u32; 10_000]],
        };

        let attempts = connection_attempts(
            &grid,
            &anchor(20.0, 20.0, 3.5),
            &anchor(80.0, 80.0, 8.0),
            0,
            None,
            ViaSpec::default(),
        );

        assert_eq!(attempts.len(), 30);
        assert!(attempts
            .iter()
            .all(|attempt| !attempt.via_in_pad.contains(&(20.0, 20.0))));
        assert!(attempts
            .iter()
            .any(|attempt| attempt.via_in_pad == vec![(80.0, 80.0)]));
    }

    /// A layer preference must never remove the only physically legal exit
    /// from an SMD pad too small to contain a via.
    #[test]
    fn odd_connections_keep_legal_fine_pitch_surface_escapes() {
        let grid = LayerGrid {
            cancellation: None,
            via_blocked: Vec::new(),
            cell: 2.0,
            min_x: 0.0,
            min_y: 0.0,
            cols: 100,
            rows: 100,
            layer_count: 2,
            own: vec![vec![-1; 10_000], vec![-1; 10_000]],
            hist: vec![vec![0u32; 10_000], vec![0u32; 10_000]],
        };
        let a = anchor(20.0, 20.0, 2.0);
        let b = anchor(80.0, 80.0, 2.0);

        let even = connection_attempts(&grid, &a, &b, 0, None, ViaSpec::default());
        let odd = connection_attempts(&grid, &a, &b, 1, None, ViaSpec::default());

        assert_eq!(odd.len(), even.len());
        assert!(!odd.is_empty());
        assert!(odd.iter().all(|attempt| attempt.via_in_pad.is_empty()));
        assert!(connection_attempts(&grid, &a, &b, 1, Some(1), ViaSpec::default()).is_empty());
        let mut through = anchor(20.0, 20.0, 8.0);
        through.layer = PadLayer::Both;
        assert!(
            connection_attempts(&grid, &through, &b, 1, Some(1), ViaSpec::default()).is_empty()
        );
    }

    #[test]
    fn connection_width_necks_down_only_for_small_endpoint_pads() {
        let route = NetRoute {
            name: "VIN".to_string(),
            width: 5.0,
            anchors: vec![
                anchor(20.0, 20.0, 10.0),
                anchor(80.0, 20.0, 10.0),
                anchor(80.0, 80.0, 2.5),
            ],
        };

        assert_eq!(connection_width(&route, 0, 1), 5.0);
        assert_eq!(connection_width(&route, 1, 2), 2.5);
        assert_eq!(ripup::legal_connection_width(&route, 1, 2, 3.0), 3.0);
        let fine = NetRoute {
            width: 1.5,
            ..route
        };
        assert_eq!(connection_width(&fine, 0, 2), 1.5);
    }

    #[test]
    fn local_pad_link_only_connects_close_aligned_pads_on_a_common_layer() {
        let first = anchor(20.0, 20.0, 4.0);
        let second = anchor(20.0, 25.0, 4.0);
        assert_eq!(
            local_pad_link(&first, &second, 2, 0),
            Some((vec![(20.0, 20.0), (20.0, 25.0)], "front_copper".to_string()))
        );

        assert!(local_pad_link(&first, &anchor(70.0, 20.0, 4.0), 2, 0).is_none());
        assert_eq!(
            local_pad_link(
                &anchor(160.625, 411.0, 4.0),
                &anchor(192.25, 413.75, 4.0),
                2,
                0
            ),
            Some((
                vec![(160.625, 411.0), (163.375, 413.75), (192.25, 413.75)],
                "front_copper".to_string(),
            ))
        );
        let mut back = second;
        back.layer = PadLayer::Back;
        assert!(local_pad_link(&first, &back, 2, 0).is_none());
    }

    #[test]
    fn mst_alternatives_reconnect_the_components_of_the_removed_edge() {
        let anchors = vec![
            anchor(0.0, 0.0, 8.0),
            anchor(10.0, 0.0, 8.0),
            anchor(20.0, 0.0, 8.0),
            anchor(30.0, 0.0, 8.0),
        ];

        let alternatives = mst_edge_alternatives(&anchors, (1, 2));

        assert!(alternatives.contains(&(0, 2)));
        assert!(alternatives.contains(&(1, 3)));
        assert!(alternatives
            .iter()
            .all(|&(left, right)| left <= 1 && right >= 2));
        assert!(!alternatives.contains(&(1, 2)));
    }

    #[test]
    fn path_world_len_counts_orthogonal_and_diagonal_cells() {
        let grid = LayerGrid {
            cancellation: None,
            via_blocked: Vec::new(),
            cell: 2.0,
            min_x: 0.0,
            min_y: 0.0,
            cols: 100,
            rows: 100,
            layer_count: 2,
            own: vec![vec![-1; 10_000], vec![-1; 10_000]],
            hist: vec![vec![0u32; 10_000], vec![0u32; 10_000]],
        };
        // Orthogonal run of 5 cells.
        let path = vec![(0, 0, 0), (1, 0, 0), (2, 0, 0), (3, 0, 0), (4, 0, 0)];
        assert!((path_world_len(&grid, &path) - 8.0).abs() < 1e-9);
        // Diagonal run of 4 cells (each sqrt(2)*cell).
        let diag = vec![(0, 0, 0), (1, 1, 0), (2, 2, 0), (3, 3, 0), (4, 4, 0)];
        let expected = 4.0 * 2.0 * std::f64::consts::SQRT_2;
        assert!((path_world_len(&grid, &diag) - expected).abs() < 1e-9);
    }

    #[test]
    fn rrr_astar_len_detours_to_reach_the_minimum_length() {
        // Open grid, start at (10,10) on layer 0, goal at (10,20).
        // Shortest path is ~20 units (10 cells * 2.0). Ask for a much longer
        // minimum and the waypoint search must detour to reach it.
        let cols = 100;
        let rows = 100;
        let grid = LayerGrid {
            cancellation: None,
            via_blocked: Vec::new(),
            cell: 2.0,
            min_x: 0.0,
            min_y: 0.0,
            cols,
            rows,
            layer_count: 2,
            own: vec![vec![-1; cols * rows], vec![-1; cols * rows]],
            hist: vec![vec![0u32; cols * rows], vec![0u32; cols * rows]],
        };
        let conn_net: Vec<i32> = Vec::new();
        let starts = [(10usize, 10usize, 0usize)];
        let goal = (10usize, 20usize);
        let goal_layers = vec![true, true];
        // Shortest first.
        let short = rrr_astar(
            &grid,
            &starts,
            goal,
            &goal_layers,
            0,
            &conn_net,
            &[],
            ViaSpec::default(),
        )
        .unwrap();
        let short_len = path_world_len(&grid, &short);
        // Length-forced: min 80 units (4x the direct 20-unit run).
        let long = rrr_astar_len(
            &grid,
            &starts,
            goal,
            &goal_layers,
            0,
            &conn_net,
            &[],
            80.0,
            ViaSpec::default(),
        )
        .unwrap();
        let long_len = path_world_len(&grid, &long);
        eprintln!(
            "short_len={short_len} long_len={long_len} cells={}",
            long.len()
        );
        assert!(long_len >= 80.0, "length-forced path too short: {long_len}");
        assert!(
            long_len > short_len,
            "length-forced path not longer: {long_len} <= {short_len}"
        );
        // It must still connect start to goal.
        assert_eq!(*long.first().unwrap(), (10, 10, 0));
        assert_eq!(*long.last().unwrap(), (10, 20, 0));
    }
}
