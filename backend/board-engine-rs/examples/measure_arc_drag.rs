//! Exercise an actual native-arc drag and inspect the committed copy.
//! Usage: measure_arc_drag project.json net_name output.json [dx dy [snapshot.json [trace_id]]]
use board_engine_rs::{
    auto_router::{diagnostics::hdi::audit, net_total_length},
    board::drag::{drag_pads, drag_project},
    common::{connectivity::board_connectivity, drc::board_copper_drc_uncapped, footprint::*},
    ComponentFootprint,
};
use core_rs::{apply_changeset, ChangeSet, Project};
use route_preview_rs::drag::{self, DragRouteRequest};
use std::{env, fs};
fn main() {
    let args: Vec<_> = env::args().collect();
    let mut p: Project = serde_json::from_slice(&fs::read(&args[1]).unwrap()).unwrap();
    let lib = p
        .library
        .footprints
        .iter()
        .map(|(k, v)| (k.clone(), ComponentFootprint::from_record(k, v).unwrap()))
        .collect();
    let pads = drag_pads(&resolve_board_pads(&p, &lib));
    let scene = drag_project(&p);
    let original = p.clone();
    let before = net_total_length(&p, &args[2]);
    let (dx, dy) = if args.len() > 5 {
        (args[4].parse().unwrap(), args[5].parse().unwrap())
    } else {
        (0., 0.5)
    };
    for t in scene.board.traces.iter().filter(|t| {
        t.net_name.as_ref() == Some(&args[2]) && args.get(7).map_or(t.bulge != 0., |id| &t.id == id)
    }) {
        let x = (t.x1 + t.x2) / 2. + t.bulge * (t.y2 - t.y1) / 2.;
        let y = (t.y1 + t.y2) / 2. - t.bulge * (t.x2 - t.x1) / 2.;
        let req = DragRouteRequest {
            traces: vec![t.clone()],
            picked_id: t.id.clone(),
            grab_x: x,
            grab_y: y,
            cursor_x: x + dx,
            cursor_y: y + dy,
            drag_endpoint: None,
        };
        let candidate = match drag::compute(&scene, &pads, &req, None) {
            Ok(c) => c,
            Err(e) => {
                if args.get(7).is_some() {
                    panic!("{e}")
                }
                continue;
            }
        };
        let moved = candidate.traces.iter().find(|a| a.id == t.id).unwrap();
        if (moved.x1 - t.x1).hypot(moved.y1 - t.y1) < 0.01 {
            continue;
        }
        let local = drag::Snapshot {
            engine_build: route_preview_rs::ENGINE_BUILD.into(),
            project: scene.clone(),
            pads: pads.clone(),
            request: req.clone(),
        };
        if let Some(path) = args.get(6) {
            serde_json::to_writer(fs::File::create_new(path).unwrap(), &local).unwrap();
        }
        let preview = local.preview(req.cursor_x, req.cursor_y).unwrap();
        assert_eq!(
            serde_json::to_value(&preview.traces).unwrap(),
            serde_json::to_value(&candidate.traces).unwrap()
        );
        let cs = ChangeSet {
            id: "arc-drag".into(),
            author: "pcb-drag-route".into(),
            rationale: None,
            created_at: String::new(),
            operations: candidate.operations,
        };
        apply_changeset(&mut p, &cs).unwrap();
        if candidate.anchored
            && !scene
                .board
                .traces
                .iter()
                .any(|q| q.net_name == t.net_name && q.bulge != 0.)
        {
            board_engine_rs::auto_router::diagnostics::hdi::validate_drag_connections(
                &original, &p, &lib,
            )
            .unwrap();
        } else {
            board_engine_rs::auto_router::diagnostics::hdi::validate_arc_drag(
                &original, &p, &lib, &args[2],
            )
            .unwrap();
            assert!((net_total_length(&p, &args[2]) - before).abs() < 1e-7);
        }
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
        assert!(board_connectivity(&p, &lib).open_connections.is_empty());
        let report = audit(&p, &lib);
        println!(
            "{} {} moved by {},{}; {}",
            t.id,
            candidate.traces.len(),
            (moved.x1 + moved.x2 - t.x1 - t.x2) / 2.,
            (moved.y1 + moved.y2 - t.y1 - t.y2) / 2.,
            report
        );
        for k in [
            "endpoint_gaps",
            "reference_issues",
            "pair_issues",
            "intent_issues",
        ] {
            assert_eq!(report[k], 0)
        }
        serde_json::to_writer(fs::File::create_new(&args[3]).unwrap(), &p).unwrap();
        return;
    }
    panic!("no feasible arc displacement");
}
