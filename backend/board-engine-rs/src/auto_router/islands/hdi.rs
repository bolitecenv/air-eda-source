//! Additive HDI routing. A laser drill joins exactly one build-up pair.
//! Core transfers use the whole buried barrel, never an arbitrary skip via.
use super::*;
use crate::common::{
    drc::board_copper_drc_uncapped, via_clearance_scene::build_via_clearance_scene,
};
use core_rs::{ViaKind, ViaStack};

pub(in crate::auto_router) fn transition(
    r: &DesignRulesConfig,
    n: usize,
    a: usize,
    b: usize,
) -> Option<(usize, usize, ViaKind)> {
    let (start, end) = r.hdi_core(n)?;
    let (i, j) = (a.min(b), a.max(b));
    if i == j || j >= n {
        return None;
    }
    if (i < start || j > end) && i + 1 == j {
        Some((i, j, ViaKind::Micro))
    } else if i >= start && j <= end {
        Some((start, end, ViaKind::Buried))
    } else {
        Some((0, n - 1, ViaKind::Through))
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::auto_router) fn via(
    id: String,
    net: &str,
    (x, y): P,
    layers: &[String],
    lo: usize,
    hi: usize,
    kind: ViaKind,
    spec: ViaSpec,
) -> BoardVia {
    let (diameter, drill) = match kind {
        ViaKind::Micro => (2.5, 1.),
        ViaKind::Buried => (3.5, 1.5),
        _ => (spec.diameter, spec.drill),
    };
    BoardVia {
        id,
        x,
        y,
        diameter,
        drill,
        net_name: Some(net.into()),
        stack: (kind != ViaKind::Through).then(|| ViaStack {
            kind,
            start_layer: layers[lo].clone(),
            end_layer: layers[hi].clone(),
            filling: Some(true),
            capping: Some(true),
            layer_diameters: BTreeMap::new(),
        }),
    }
}

pub(super) fn keepouts(m: &mut Map, p: &Project) {
    for k in &p.board.keepouts {
        if !k.forbid_traces && !k.forbid_vias {
            continue;
        }
        for i in 0..m.n {
            let (x, y) = m.pos(i);
            let gap = if point_in_polygon(x, y, &k.outline) {
                0.
            } else {
                point_polygon_boundary_distance(x, y, &k.outline)
            };
            if k.forbid_vias && gap <= m.via.diameter / 2. {
                m.barrel[i] = BLOCK;
                if let Some(mask) = &mut m.partial {
                    for l in 0..m.layers.len() {
                        mask[l * m.n + i] = BLOCK;
                    }
                }
            }
            if k.forbid_traces && gap <= m.width / 2. + m.g.cell * 0.708 {
                for (l, layer) in m.layers.iter().enumerate() {
                    if k.layers.contains(layer) {
                        m.track[l * m.n + i] = BLOCK
                    }
                }
            }
        }
    }
}

// Offer inner-layer starts at dense round SMD arrays. The outer ring
// can escape on the surface first. No solder land is resized.
fn fanout(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    names: &BTreeSet<String>,
    pins: &BTreeSet<&str>,
    pass: usize,
    progress: &ProgressReporter,
) {
    let layers = copper_layers(p.board.layer_count);
    let n = layers.len();
    let Some((steps, _)) = p.design_rules.hdi_core(n) else {
        return;
    };
    let pads = resolve_board_pads(p, lib);
    let outline = board_outline_polygon(&p.board);
    let mut arrays = BTreeMap::<_, Vec<_>>::new();
    // After two array passes, restrict speculative stacks to endpoints
    // of open connections. This leaves room for nearby nets on inner layers.
    let focused = pass >= 2;
    for pad in &pads {
        if pad.plated {
            continue;
        }
        let eligible = if focused {
            // Limit rescue to small SMD lands (up to 0.8 mm), excluding
            // long edge contacts. The entire laser land must fit inside.
            pad.w.max(pad.h) <= 8.
                && pad.land().point_sdf(pad.cx, pad.cy) <= -1.25 + 1e-6
                && pins.contains(crate::common::connectivity::pad_token(pad).as_str())
        } else {
            pad.round && (pad.w - pad.h).abs() < 1e-6 && (2.5..=4.).contains(&pad.w)
        };
        if eligible {
            arrays.entry(&pad.component_id).or_default().push(pad);
        }
    }
    let spec = ViaSpec::from_rules(&p.design_rules);
    let mut serial = 0;
    for array in arrays.values().filter(|a| focused || a.len() >= 9) {
        for pad in array {
            if progress.is_cancelled() {
                return;
            }
            let Some(net) = pad.net.as_ref().filter(|s| names.contains(*s)) else {
                continue;
            };
            let (x, y) = (pad.cx, pad.cy);
            let neighbors = array
                .iter()
                .filter(|b| (x - b.cx).hypot(y - b.cy) <= 5.1)
                .count();
            if (pass == 0 && neighbors < 5) || (pass == 1 && neighbors < 3) {
                continue;
            }
            if p.board.keepouts.iter().any(|k| {
                k.forbid_vias
                    && (point_in_polygon(x, y, &k.outline)
                        || point_polygon_boundary_distance(x, y, &k.outline) <= 1.25)
            }) {
                continue;
            }
            // Later attempts can continue a fully stacked escape through
            // the core if spacing permits the wider buried landing.
            let core = pass >= 3;
            for depth in 0..steps.min(pass + 1) + usize::from(core) {
                let (lo, hi, kind) = if depth == steps {
                    (steps, n - 1 - steps, ViaKind::Buried)
                } else {
                    let lo = if pad.side == "back" {
                        n - 2 - depth
                    } else {
                        depth
                    };
                    (lo, lo + 1, ViaKind::Micro)
                };
                if let Some(v) = p.board.vias.iter().find(|v| {
                    (x - v.x).hypot(y - v.y) < 1e-5
                        && v.connects_layer(&layers[lo])
                        && v.connects_layer(&layers[hi])
                }) {
                    if v.net_name.as_ref() == Some(net) {
                        continue;
                    }
                    break;
                }
                let mut proposed = via(String::new(), net, (x, y), &layers, lo, hi, kind, spec);
                let scene = build_via_clearance_scene(
                    p,
                    &pads,
                    net,
                    proposed.diameter,
                    proposed.drill,
                    (lo, hi),
                );
                if scene.check(x, y, outline.as_deref()).is_some() {
                    break;
                }
                let id = loop {
                    serial += 1;
                    let id = format!("arv-bga-{serial}");
                    if !p.board.vias.iter().any(|v| v.id == id) {
                        break id;
                    }
                };
                proposed.id = id;
                p.board.vias.push(proposed);
            }
        }
    }
}

// Remove unused tips from the inside out, retaining any continuation
// to another barrel. Never touch the caller's original vias.
fn prune(p: &mut Project, start: usize, end: usize) {
    for i in (start..end).rev() {
        let v = &p.board.vias[i];
        let s = v.stack.as_ref().unwrap();
        let layer = if s.kind == ViaKind::Buried {
            // Core barrels may serve either face. Only keep them if a
            // trace uses a layer other than the entry land.
            let from_front = p.board.vias[..i].iter().any(|q| {
                q.net_name == v.net_name
                    && q.x == v.x
                    && q.y == v.y
                    && q.connects_layer(&s.start_layer)
            });
            let entry = if from_front {
                &s.start_layer
            } else {
                &s.end_layer
            };
            if p.board.traces.iter().any(|t| {
                t.net_name == v.net_name
                    && &t.layer != entry
                    && crate::common::connectivity::via_touches_trace(v, t)
            }) {
                continue;
            }
            p.board.vias.remove(i);
            continue;
        } else if v.layer_span().0 < p.design_rules.hdi_steps.unwrap() {
            &s.end_layer
        } else {
            &s.start_layer
        };
        if !p.board.traces.iter().any(|t| {
            t.net_name == v.net_name
                && &t.layer == layer
                && point_segment_distance(v.x, v.y, t.x1, t.y1, t.x2, t.y2)
                    <= (v.diameter + t.width) / 2.
        }) && !p.board.vias.iter().enumerate().any(|(j, w)| {
            j != i
                && w.net_name == v.net_name
                && w.connects_layer(layer)
                && (v.x - w.x).hypot(v.y - w.y) <= (v.diameter + w.diameter_on(layer)) / 2.
                && (j < start || j > i)
        }) {
            p.board.vias.remove(i);
        }
    }
}

pub(in crate::auto_router) fn route(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    filter: Option<&BTreeSet<String>>,
    lengths: Option<&HashMap<String, f64>>,
    progress: &ProgressReporter,
    passes: usize,
) -> AutorouteOutcome {
    let (mut routes, unresolved_pins, skipped_parts) = collect_net_routes(p, lib, filter);
    let fixed: BTreeSet<_> = lengths
        .into_iter()
        .flat_map(|m| m.keys().cloned())
        .collect();
    for r in &mut routes {
        if !nets::is_power_net(&r.name) {
            r.width = nets::preferred_trace_width(p, &r.name, p.design_rules.default_track_width)
        }
    }
    let (nt, nv) = (p.board.traces.len(), p.board.vias.len());
    let mut state = board_connectivity(p, lib);
    let initial = state.open_connections.len();
    let mut iterations = 0;
    progress.mark_started(1, initial, passes * routes.len());
    let issues = |q: &Project| {
        board_copper_drc_uncapped(q, lib)
            .into_iter()
            .chain(crate::common::drc::source_rules::issues(q, lib))
            .chain(crate::common::drc::design_intent_drc(q, lib))
            .map(|i| (i.code, i.message, format!("{:?}", i.location)))
            .collect::<BTreeSet<_>>()
    };
    let baseline = issues(p);
    for (pass, cell) in [1., 0.8, 0.55, 0.65, 0.5, 0.6, 0.5, 0.45]
        .into_iter()
        .take(passes)
        .enumerate()
    {
        if progress.is_cancelled()
            || p.design_rules.hdi_core(p.board.layer_count).is_none()
            || !skipped_parts.is_empty()
        {
            break;
        }
        let names = state
            .open_connections
            .iter()
            .filter(|c| {
                routes.iter().any(|r| r.name == c.net_name)
                    && bridge::unconstrained(p, &c.net_name, &fixed)
            })
            .map(|c| c.net_name.clone())
            .collect();
        if BTreeSet::is_empty(&names) {
            break;
        }
        iterations += 1;
        let mut trial = p.clone();
        let start = trial.board.vias.len();
        let pins = state
            .open_connections
            .iter()
            .flat_map(|c| [c.from.as_str(), c.to.as_str()])
            .collect();
        fanout(&mut trial, lib, &names, &pins, pass, progress);
        let end = trial.board.vias.len();
        connect(&mut trial, lib, &routes, &fixed, cell, true, progress);
        prune(&mut trial, start, end);
        protect(p, &mut trial, lib, progress);
        if progress.is_cancelled() {
            break;
        }
        let next = board_connectivity(&trial, lib);
        if next.open_connections.len() >= state.open_connections.len()
            || state.nets.iter().any(|a| {
                !next.nets.iter().any(|b| {
                    a.net_name == b.net_name && b.connected_segments >= a.connected_segments
                })
            })
        {
            continue;
        }
        let found = issues(&trial);
        if !found.is_subset(&baseline) {
            #[cfg(debug_assertions)]
            {
                eprintln!(
                    "HDI: rejected {:?}",
                    found.difference(&baseline).take(3).collect::<Vec<_>>()
                );
            }
            continue;
        }
        *p = trial;
        state = next;
        progress.report(|s| {
            s.routed = initial - state.open_connections.len();
            s.partial_traces = p.board.traces[nt..].to_vec();
            s.partial_vias = p.board.vias[nv..].to_vec();
        });
    }
    // Commit endpoint alignment separately: a shortcut that disconnects a
    // branch must never undo earlier repairs elsewhere on the same net.
    for finish in [cleanup::settle_hdi, cleanup::smooth_hdi] {
        if iterations == 0 || progress.is_cancelled() {
            break;
        }
        // Preserve every pad group, including partial nets. A constant
        // number of opens alone cannot prove a branch survived a trim.
        let mut trial = p.clone();
        finish(&mut trial, lib, nt, progress);
        // Keep original indices for per-net rollback, but remove retired
        // copper before deriving plane contacts or submitting the board.
        let edits = trial.board.traces.split_off(nt);
        trial
            .board
            .traces
            .extend(edits.iter().filter(|t| t.net_name.is_some()).cloned());
        let old = resolved_copper_regions(p, lib);
        let new = resolved_copper_regions(&trial, lib);
        let changed: BTreeSet<_> = p.board.traces[nt..]
            .iter()
            .zip(&edits)
            .filter(|(a, b)| {
                b.net_name.is_none()
                    || a.width != b.width
                    || (a.x1, a.y1, a.x2, a.y2) != (b.x1, b.y1, b.x2, b.y2)
            })
            .filter_map(|(t, _)| t.net_name.as_deref())
            .collect();
        let mut restore = BTreeSet::new();
        for name in changed {
            if !bridge::preserves_groups(
                &pour_pad_components(p, lib, &old, name).pads,
                &pour_pad_components(&trial, lib, &new, name).pads,
            ) {
                restore.insert(name);
            }
        }
        trial.board.traces.truncate(nt);
        for (a, b) in p.board.traces[nt..].iter().zip(edits) {
            if a.net_name.as_deref().is_some_and(|n| restore.contains(n)) {
                trial.board.traces.push(a.clone());
            } else if b.net_name.is_some() {
                trial.board.traces.push(b);
            }
        }
        if !progress.is_cancelled() && issues(&trial).is_subset(&baseline) {
            *p = trial;
            state = board_connectivity(p, lib);
        }
    }
    let attempted = |n: &str| routes.iter().any(|r| r.name == n);
    AutorouteOutcome {
        nets_routed: state
            .nets
            .iter()
            .filter(|n| attempted(&n.net_name) && n.connected_segments == n.required_segments)
            .count(),
        traces_created: p.board.traces.len() - nt,
        vias_created: p.board.vias.len() - nv,
        astar_fallbacks: 0,
        iterations,
        remaining_shorts: baseline
            .iter()
            .filter(|(c, ..)| c.contains("SHORT"))
            .count(),
        wirelength: p.board.traces[nt..]
            .iter()
            .map(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1))
            .sum(),
        unresolved_pins,
        skipped_parts,
        unrouted_connections: state
            .open_connections
            .into_iter()
            .filter(|c| filter.is_none_or(|f| f.contains(&c.net_name)))
            .map(|c| UnroutedConnection {
                net: c.net_name,
                from: c.from,
                to: c.to,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_rs::{BoardOutline, BoardPart, Component, Net};
    use serde_json::json;

    // Two five-by-five arrays. The centre ball is fully enclosed by
    // unconnected lands; the four neighbours also carry separate nets.
    fn fixture(pitch: f64) -> (Project, HashMap<String, ComponentFootprint>) {
        let mut p = Project::new("hdi-test");
        p.design_rules = DesignRulesConfig::jlcpcb_hdi(2);
        p.board.layer_count = 10;
        p.board.outline = Some(BoardOutline::rectangle(
            0.,
            0.,
            160.,
            90.,
            Default::default(),
        ));
        let pads:Vec<_>=(0..25).map(|i|json!({"pin":i.to_string(),"x":3.+(i%5) as f64*pitch,"y":3.+(i/5) as f64*pitch,"width":2.5,"height":2.5,"round":true,"shape":"circle"})).collect();
        let fp=ComponentFootprint{id:"bga".into(),footprint_ref:Some("BGA".into()),footprint_model:Some(serde_json::from_value(json!({
            "width":30.,"height":30.,"body":{"x":0.,"y":0.,"width":30.,"height":30.},"pads":pads
        })).unwrap()),..Default::default()};
        for (id, x) in [("U1", 20.), ("U2", 110.)] {
            p.schematic.components.push(Component {
                id: id.into(),
                refdes: id.into(),
                value: "BGA".into(),
                symbol_ref: None,
                footprint_ref: Some("BGA".into()),
            });
            p.board.parts.push(BoardPart {
                id: id.into(),
                component_id: id.into(),
                refdes: id.into(),
                component_path: None,
                source_key: None,
                footprint_ref: "BGA".into(),
                x,
                y: 30.,
                layer: "front".into(),
                flipped: false,
                rotation: 0.,
                lock: None,
            });
        }
        for i in [7, 11, 12, 13, 17] {
            p.schematic.nets.push(Net {
                name: format!("SIG{i}"),
                pins: vec![format!("U1:{i}"), format!("U2:{i}")],
            });
        }
        p.schematic.synchronize_top_module_from_legacy_view();
        (p, HashMap::from([("bga".into(), fp)]))
    }

    #[test]
    fn hdi_rescue_targets_only_open_smd_lands_that_fit_the_via() {
        let (mut p, mut lib) = fixture(5.);
        let pads = &mut lib
            .get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads;
        for pad in pads.iter_mut() {
            pad.round = Some(false);
            pad.shape = Some("rect".into());
            pad.width = 3.;
            pad.height = 3.;
        }
        pads[7].width = 2.4;
        pads[11].plated_through = Some(true);
        pads[11].hole_diameter = Some(1.);
        pads[17].height = 10.;
        let resolved = resolve_board_pads(&p, &lib);
        let names = resolved.iter().filter_map(|pad| pad.net.clone()).collect();
        let tokens: Vec<_> = resolved
            .iter()
            .filter(|a| a.refdes == "U1" && a.pin != "13")
            .map(crate::common::connectivity::pad_token)
            .collect();
        let pins = tokens.iter().map(String::as_str).collect();
        let progress = ProgressReporter::new(None, String::new());
        fanout(&mut p, &lib, &names, &pins, 5, &progress);
        assert!(!p.board.vias.is_empty());
        let target = resolved
            .iter()
            .find(|a| a.refdes == "U1" && a.pin == "12")
            .unwrap();
        assert!(p
            .board
            .vias
            .iter()
            .all(|v| v.net_name == target.net && (v.x, v.y) == (target.cx, target.cy)));
        let end = p.board.vias.len();
        prune(&mut p, 0, end);
        assert!(p.board.vias.is_empty());
    }

    #[test]
    fn hdi_bga_escape_at_04_and_05_mm() {
        for pitch in [4., 5.] {
            let (mut p, lib) = fixture(pitch);
            assert_eq!(board_connectivity(&p, &lib).open_connections.len(), 5);
            let out = autoroute_project(
                &mut p,
                &lib,
                None,
                "front_copper",
                RouteMode::Astar,
                true,
                true,
                8,
                None,
                None,
                &ProgressReporter::new(None, String::new()),
            );
            assert_eq!(
                out.nets_routed,
                5,
                "{pitch} {:#?}",
                board_connectivity(&p, &lib).open_connections
            );
            assert!(board_connectivity(&p, &lib).open_connections.is_empty());
            assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
            assert!(p
                .board
                .vias
                .iter()
                .any(|v| v.net_name.as_deref() == Some("SIG12")
                    && v.stack.as_ref().is_some_and(|s| s.kind == ViaKind::Micro)));
            assert!(p
                .board
                .vias
                .iter()
                .all(|v| !v.id.starts_with("arv-bga-") || !v.connects_layer("in4_copper")));
        }
    }

    #[test]
    fn hdi_pad_boundary_and_mechanical_clearance_are_distinct() {
        let (mut p, lib) = fixture(4.);
        let pads = resolve_board_pads(&p, &lib);
        let pad = pads
            .iter()
            .find(|a| a.net.as_deref() == Some("SIG12"))
            .unwrap();
        let scene = build_via_clearance_scene(&p, &pads, "SIG12", 2.5, 1., (0, 1));
        assert!(scene.check(pad.cx, pad.cy, None).is_none());
        assert!(scene.check(pad.cx + 0.01, pad.cy, None).is_some());
        let through = build_via_clearance_scene(&p, &pads, "SIG12", 4.5, 2.5, (0, 9));
        assert!(through.check(pad.cx, pad.cy, None).is_some());
        let layers = copper_layers(10);
        let v = via(
            "v".into(),
            "SIG12",
            (pad.cx, pad.cy),
            &layers,
            0,
            1,
            ViaKind::Micro,
            ViaSpec::default(),
        );
        p.board.vias.push(v);
        let clear = |p: &Project| {
            !board_copper_drc_uncapped(p, &lib)
                .iter()
                .any(|i| i.code == "BOARD_VIA_PAD_CLEARANCE")
        };
        assert!(clear(&p));
        p.board.vias[0].x += 0.01;
        assert!(!clear(&p));
    }

    #[test]
    fn hdi_layer_pairs_and_land_limits() {
        for steps in 1..=3 {
            let r = DesignRulesConfig::jlcpcb_hdi(steps);
            assert!(r.validate().is_ok());
            assert!(r.hdi_core(steps * 2).is_none());
            assert_eq!(transition(&r, 10, 9, 8), Some((8, 9, ViaKind::Micro)));
            assert_eq!(
                transition(&r, 10, 3, 6),
                Some((steps, 9 - steps, ViaKind::Buried))
            );
            assert_eq!(transition(&r, 10, 0, 4), Some((0, 9, ViaKind::Through)));
        }
        let (mut p, lib) = fixture(4.);
        let layers = copper_layers(10);
        let v = via(
            "v".into(),
            "SIG12",
            (80., 45.),
            &layers,
            0,
            1,
            ViaKind::Micro,
            ViaSpec::default(),
        );
        p.board.vias.push(v);
        let check = |p: &Project, code: &str| {
            board_copper_drc_uncapped(p, &lib)
                .iter()
                .any(|i| i.code == code)
        };
        assert!(!check(&p, "HDI_VIA_SIZE"));
        p.board.vias[0].diameter = 2.49;
        assert!(check(&p, "HDI_VIA_SIZE"));
        p.board.vias[0].stack.as_mut().unwrap().end_layer = layers[2].clone();
        assert!(check(&p, "HDI_VIA_SPAN"));
    }
}
