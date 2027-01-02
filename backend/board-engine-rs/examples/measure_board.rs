//! Measure physical connectivity on a fresh in-memory copy of a self-contained
//! project. Arguments: project.json [routing time limit in seconds] [trials].
//! Use project.json --keep [trials] for additive HDI routing with the existing copper.
//! Use project.json --pairs to route just the declared HDI pairs with existing copper.
//! Use project.json --inspect to independently remeasure existing copper.
//! Use project.json --resume fixed.json to refine the generated suffix of an
//! existing result. The fixed project must contain the exact copper prefix.
//! An omitted or zero limit runs to completion. A nonzero limit requests cancellation
//! and measures the partial copper after cleanup. Use the same thread count
//! and time limit for comparisons. The input file is never modified.
//! Set AIR_MEASURE_PROGRESS=1 for five-second progress reports on stderr.
//! Committed counts exclude initial plane connections and stitching. Use the
//! physical start and end counts in stdout for completion percentages.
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
    let length: f64 = p
        .board
        .traces
        .iter()
        .filter(|t| t.net_name.is_some())
        .map(core_rs::BoardTrace::length)
        .sum();
    let linear = p.linear_copper();
    for t in &linear.board.traces {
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
    let mode = args.next();
    let inspect = mode.as_deref() == Some("--inspect");
    let resume = mode.as_deref() == Some("--resume");
    let pairs = mode.as_deref() == Some("--pairs");
    let keep = pairs || mode.as_deref() == Some("--keep");
    let seconds: u64 = if inspect || resume || keep {
        0
    } else {
        mode.map(|s| s.parse().unwrap()).unwrap_or(0)
    };
    let trials: usize = if resume {
        8
    } else {
        args.next().map(|s| s.parse().unwrap()).unwrap_or(1)
    };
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

    let outline = board_engine_rs::common::geometry::board_outline_polygon(&p.board);
    eprintln!("outline vertices: {:?}", outline.as_ref().map(Vec::len));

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
            "completion_percent": if required > 0 { Some(100. * connected as f64 / required as f64) } else { None },
            "nets": nets,
            "complete_nets": nets - missing.len(),
            "missing": missing,
            "copper_drc": drc
        })
    };
    if inspect {
        let pads = resolve_board_pads(&p, &lib);
        let hdi = p
            .design_rules
            .hdi_steps
            .is_some()
            .then(|| diagnostics::hdi::audit(&p, &lib));
        println!(
            "{}",
            json!({"id":p.id,"parts":p.board.parts.len(),"layers":p.board.layer_count,
            "end":measure(&p),"hdi":hdi,"shape":shape(&p,&pads),"vias":p.board.vias.len(),"traces":p.board.traces.len()})
        );
        return;
    }
    let fixed = if resume {
        let path = args.next().expect("missing fixed project");
        let fixed: Project = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(fixed.id, p.id);
        let nt = fixed.board.traces.len();
        let nv = fixed.board.vias.len();
        assert!(
            nt <= p.board.traces.len() && nv <= p.board.vias.len(),
            "fixed copper exceeds the result"
        );
        assert!(
            serde_json::to_value(&fixed.board.traces).unwrap()
                == serde_json::to_value(&p.board.traces[..nt]).unwrap(),
            "fixed traces differ"
        );
        assert!(
            serde_json::to_value(&fixed.board.vias).unwrap()
                == serde_json::to_value(&p.board.vias[..nv]).unwrap(),
            "fixed vias differ"
        );
        Some((nt, nv))
    } else if keep {
        assert!(
            p.design_rules.hdi_steps.is_some(),
            "--keep requires an HDI profile"
        );
        None
    } else {
        p.board.traces.retain(|t| !layers.contains(&t.layer));
        p.board.vias.clear();
        p.board.zone_fills.clear();
        p.board.imported_zone_fills = None;
        None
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
    if std::env::var_os("AIR_MEASURE_PROGRESS").is_some() {
        let view = state.clone();
        let key = p.id.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(5));
            let guard = view.lock().unwrap();
            let slot = &guard[&key];
            eprintln!(
                "{}s step={} committed={} {} {}",
                t.elapsed().as_secs(),
                slot.step,
                slot.routed,
                slot.message,
                slot.current_net
            );
        });
    }
    let (iterations, unresolved, skipped, shorts) = if let Some((nt, nv)) = fixed {
        let rounds = refine_generated_routes(&mut p, &lib, nt, nv, &reporter);
        (rounds, Value::Null, Value::Null, Value::Null)
    } else {
        let only = pairs.then(|| {
            p.board
                .diff_pair_constraints
                .iter()
                .flat_map(|q| [q.plus_net.clone(), q.minus_net.clone()])
                .collect()
        });
        let r = autoroute_project(
            &mut p,
            &lib,
            only.as_ref(),
            "front_copper",
            RouteMode::Astar,
            true,
            trials > 1,
            trials,
            None,
            None,
            &reporter,
        );
        (
            r.iterations,
            json!(r.unresolved_pins),
            json!(r.skipped_parts),
            json!(r.remaining_shorts),
        )
    };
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
    // A resumed job reports only the mutable suffix before simplification.
    let mut raw = p.clone();
    let (nt, nv) = fixed.unwrap_or_default();
    if !resume || !latest.partial_traces.is_empty() || !latest.partial_vias.is_empty() {
        raw.board.traces.truncate(nt);
        raw.board.vias.truncate(nv);
        raw.board.traces.extend_from_slice(&latest.partial_traces);
        raw.board.vias.extend_from_slice(&latest.partial_vias);
    }
    let pads = resolve_board_pads(&p, &lib);
    let result = json!({
        "before_cleanup": shape(&raw, &pads),
        "id": p.id,
        "parts": p.board.parts.len(),
        "layers": p.board.layer_count,
        "outline_vertices": outline.as_ref().map(Vec::len),
        "mst_edges": edges,
        "steps": latest.step,
        "iterations": iterations,
        "resumed": resume,
        "kept_input_copper": keep,
        "committed_before_cleanup": latest.routed,
        "start": start,
        "end": end,
        "seconds": elapsed,
        "limit": seconds,
        "cancelled": cancelled,
        "unresolved": unresolved,
        "skipped": skipped,
        "shorts": shorts,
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
        bulge: 0.0,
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
