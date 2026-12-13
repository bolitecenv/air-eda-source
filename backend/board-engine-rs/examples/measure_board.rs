//! Measure physical connectivity on a fresh in-memory copy of a self-contained
//! project. Arguments: project.json [routing time limit in seconds].
//! A zero limit runs to completion. A nonzero limit requests cancellation
//! and measures the partial copper after cleanup. Use the same thread count
//! and time limit for comparisons. The input file is never modified.
//! Set AIR_MEASURE_BOARD_OUT to a new file path to save the final project
//! for the diagnose_open example. Existing files are never overwritten.
use board_engine_rs::{
    auto_router::*,
    common::{
        connectivity::board_connectivity,
        drc::board_copper_drc_uncapped,
        footprint::{resolve_board_pads, BoardPad},
    },
    ComponentFootprint,
};
use core_rs::Project;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

// Inspect unbranched same-layer trace endpoints. A short zigzag is a
// segment <= 1 mm between opposite turns. Ignore branched junctions.
fn shape(p: &Project, pads: &[BoardPad]) -> Value {
    let mut junctions = HashMap::new();
    let mut legs = Vec::new();
    let mut length = 0.;
    for t in &p.board.traces {
        let Some(net) = &t.net_name else { continue };
        let key = |x: f64, y: f64| {
            (
                net,
                &t.layer,
                (x * 1e6).round() as i64,
                (y * 1e6).round() as i64,
            )
        };
        let a = key(t.x1, t.y1);
        let b = key(t.x2, t.y2);
        let (x, y) = (t.x2 - t.x1, t.y2 - t.y1);
        let len = x.hypot(y);
        if len < 1e-6 {
            continue;
        }
        length += len;
        junctions
            .entry(a)
            .or_insert_with(Vec::new)
            .push((x / len, y / len));
        junctions
            .entry(b)
            .or_insert_with(Vec::new)
            .push((-x / len, -y / len));
        legs.push((a, b, len, x / len, y / len));
    }
    let mut bends = 0;
    let mut sharp = 0;
    for v in junctions.values() {
        if let [a, b] = v.as_slice() {
            let dot = a.0 * b.0 + a.1 * b.1;
            bends += usize::from(dot > -1. + 1e-8);
            sharp += usize::from(dot >= -1e-8);
        }
    }
    let mut zigzags = 0;
    let mut near_terminal = 0;
    let mut near_via = 0;
    let mut near_pad = 0;
    for (a, b, len, x, y) in legs {
        if len > 10. + 1e-6 {
            continue;
        }
        let side = |v: &[(f64, f64)]| v.iter().map(|(u, w)| x * w - y * u).sum::<f64>();
        let (left, right) = (&junctions[&a], &junctions[&b]);
        if left.len() == 2 && right.len() == 2 && side(left) * side(right) < -1e-8 {
            zigzags += 1;
            // Proximity is descriptive, not proof of the cause. Count a jog
            // once if either bend is within 1 mm of a same-net terminal centre.
            let nearby = |cx: f64, cy: f64| {
                [a, b]
                    .iter()
                    .any(|k| (cx - k.2 as f64 / 1e6).hypot(cy - k.3 as f64 / 1e6) <= 10. + 1e-6)
            };
            let via = p
                .board
                .vias
                .iter()
                .any(|v| v.net_name.as_ref() == Some(a.0) && nearby(v.x, v.y));
            let pad = pads.iter().any(|t| {
                t.net.as_ref() == Some(a.0)
                    && (t.plated
                        || a.1
                            == if t.side == "back" {
                                "back_copper"
                            } else {
                                "front_copper"
                            })
                    && nearby(t.cx, t.cy)
            });
            near_terminal += usize::from(via || pad);
            near_via += usize::from(via);
            near_pad += usize::from(pad);
        }
    }
    json!({"bends":bends,"sharp":sharp,"short_zigzags":zigzags,"length_mm":length/10.,"near_terminal":near_terminal,"near_pad":near_pad,"near_via":near_via})
}

fn main() {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("project.json");
    let seconds: u64 = args.next().map(|s| s.parse().unwrap()).unwrap_or(0);
    let mut p: Project = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let lib: HashMap<_, _> = p
        .library
        .footprints
        .iter()
        .map(|(k, v)| (k.clone(), ComponentFootprint::from_record(k, v).expect(k)))
        .collect();
    assert!(p
        .board
        .parts
        .iter()
        .all(|part| lib.contains_key(&part.footprint_ref)));
    // Imported outlines share the trace list. Strip only routed copper.
    let layers = copper_layers(p.board.layer_count);
    p.board.traces.retain(|t| !layers.contains(&t.layer));
    let outline = board_engine_rs::common::geometry::board_outline_polygon(&p.board);
    eprintln!("outline vertices: {:?}", outline.as_ref().map(Vec::len));
    p.board.vias.clear();
    p.board.zone_fills.clear();
    p.board.imported_zone_fills = None;
    let measure = |p: &Project| -> Value {
        let c = board_connectivity(p, &lib);
        let mut required = 0;
        let mut connected = 0;
        let mut nets = 0;
        let mut missing = BTreeMap::new();
        for n in c.nets {
            if n.required_segments == 0 {
                continue;
            }
            nets += 1;
            required += n.required_segments;
            connected += n.connected_segments;
            if n.required_segments > n.connected_segments {
                missing.insert(n.net_name, n.required_segments - n.connected_segments);
            }
        }
        let mut drc = BTreeMap::new();
        for i in board_copper_drc_uncapped(p, &lib) {
            *drc.entry(i.code).or_insert(0) += 1;
        }
        json!({
            "required": required,
            "connected": connected,
            "completion_percent": (required > 0).then(|| 100. * connected as f64 / required as f64),
            "nets": nets,
            "complete_nets": nets - missing.len(),
            "missing": missing,
            "copper_drc": drc
        })
    };
    let (routes, _, _) = collect_net_routes(&p, &lib, None);
    let edges: usize = routes
        .iter()
        .map(|r| r.anchors.len().saturating_sub(1))
        .sum();
    eprintln!("MST edges before routing: {edges}");
    let start = measure(&p);
    eprintln!(
        "{} parts={} layers={} required={} connected={}",
        p.id,
        p.board.parts.len(),
        p.board.layer_count,
        start["required"],
        start["connected"]
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let state = Arc::new(std::sync::Mutex::new(HashMap::from([(
        p.id.clone(),
        AutorouteProgress::idle(),
    )])));
    let reporter =
        ProgressReporter::new(Some(state.clone()), p.id.clone()).with_cancel(cancel.clone());
    if seconds > 0 {
        let flag = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(seconds));
            flag.store(true, Ordering::Relaxed);
        });
    }
    let t = Instant::now();
    let r = autoroute_project(
        &mut p,
        &lib,
        None,
        "front_copper",
        RouteMode::Astar,
        true,
        false,
        1,
        None,
        None,
        &reporter,
    );
    let elapsed = t.elapsed().as_secs_f64();
    let cancelled = cancel.load(Ordering::Relaxed);
    let progress = state.lock().unwrap();
    let latest = &progress[&p.id];
    eprintln!(
        "steps {} committed {} of {} last {:?}",
        latest.step, latest.routed, latest.total_conns, latest.current_net
    );
    if let Ok(path) = std::env::var("AIR_MEASURE_BOARD_OUT") {
        let file = std::fs::File::create_new(path).expect("create AIR_MEASURE_BOARD_OUT");
        let mut out = std::io::BufWriter::new(file);
        serde_json::to_writer(&mut out, &p).unwrap();
        std::io::Write::flush(&mut out).unwrap();
    }
    let end = measure(&p);
    assert_eq!(start["required"], end["required"]);
    // The router publishes the selected copper before trace cleanup. This
    // benchmark starts without any pre-existing traces or vias.
    let mut raw = p.clone();
    raw.board.traces.clone_from(&latest.partial_traces);
    raw.board.vias.clone_from(&latest.partial_vias);
    let pads = resolve_board_pads(&p, &lib);
    let result = json!({
        "before_cleanup": shape(&raw, &pads),
        "id": p.id,
        "parts": p.board.parts.len(),
        "layers": p.board.layer_count,
        "outline_vertices": outline.as_ref().map(Vec::len),
        "mst_edges": edges,
        "steps": latest.step,
        "committed_before_cleanup": latest.routed,
        "start": start,
        "end": end,
        "seconds": elapsed,
        "limit": seconds,
        "cancelled": cancelled,
        "unresolved": r.unresolved_pins,
        "skipped": r.skipped_parts,
        "shorts": r.remaining_shorts,
        "shape": shape(&p,&pads),
        "vias": p.board.vias.len(),
        "traces": p.board.traces.len()
    });
    println!("{result}");
}

#[test]
fn counts_short_reverse_turns_only_at_unbranched_joints() {
    let mut p = Project::default();
    let add = |id: &str, x1, y1, x2, y2| core_rs::model::BoardTrace {
        id: id.into(),
        x1,
        y1,
        x2,
        y2,
        width: 1.5,
        layer: "front_copper".into(),
        net_name: Some("N".into()),
    };
    p.board.traces = vec![
        add("a", 0., 0., 20., 0.),
        add("b", 26., 8., 20., 0.),
        add("c", 26., 8., 46., 8.),
    ];
    let q = shape(&p, &[]);
    assert_eq!(q["bends"], 2);
    assert_eq!(q["short_zigzags"], 1);
    assert_eq!(q["length_mm"], 5.);
    p.board.traces.push(add("d", 26., 8., 26., 18.));
    assert_eq!(shape(&p, &[])["short_zigzags"], 0);
    p.board.traces.pop();
    p.board.traces[2].x2 = 6.;
    assert_eq!(shape(&p, &[])["short_zigzags"], 0);
}
