//! Additive HDI routing. A laser drill joins exactly one build-up pair.
//! Core transfers use the whole buried barrel, never an arbitrary skip via.
mod chains;
mod cluster;
pub(super) use cluster::jogs;
mod complete;
pub(super) mod escape;
mod merge;
mod pairs;
mod reduce;
mod relief;
pub(in crate::auto_router) mod reservation;
mod spans;
mod taps;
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
        ViaKind::Micro => (spec.laser_land(), spec.laser_drill),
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
                        if let Some(v) = &mut m.laser {
                            v[l * m.n + i] = BLOCK;
                        }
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
    protected: &[reservation::Corridor],
) {
    fanout_depth(p, lib, names, pins, pass, progress, protected, None)
}
#[allow(clippy::too_many_arguments)]
fn fanout_depth(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    names: &BTreeSet<String>,
    pins: &BTreeSet<&str>,
    pass: usize,
    progress: &ProgressReporter,
    protected: &[reservation::Corridor],
    limit: Option<usize>,
) {
    let layers = copper_layers(p.board.layer_count);
    let n = layers.len();
    let Some((steps, _)) = p.design_rules.hdi_core(n) else {
        return;
    };

    if p.design_rules.fabrication_profile.is_some() && !p.design_rules.via_in_pad_plan.covers(true) {
        return;
    }
    let spec = ViaSpec::from_rules(&p.design_rules).with_stack(p);
    let laser = spec.laser_land();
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
                && pad.land().point_sdf(pad.cx, pad.cy) <= -laser / 2. + 1e-6
                && pins.contains(crate::common::connectivity::pad_token(pad).as_str())
        } else {
            pad.round && (pad.w - pad.h).abs() < 1e-6 && (laser..=4.).contains(&pad.w)
        };
        if eligible {
            arrays.entry(&pad.component_id).or_default().push(pad);
        }
    }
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
                        || point_polygon_boundary_distance(x, y, &k.outline) <= laser / 2.)
            }) {
                continue;
            }
            // Later attempts can continue a fully stacked escape through
            // the core if spacing permits the wider buried landing.
            let core = pass >= 3;
            let count = limit.unwrap_or(steps.min(pass + 1) + usize::from(core));
            for depth in 0..count.min(steps + 1) {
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
                if !net.eq_ignore_ascii_case("GND")
                    && reservation::obstructs(protected, x, y, lo, hi, proposed.diameter)
                {
                    break;
                }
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
fn prune(
    p: &mut Project,
    start: usize,
    end: usize,
    regions: &[crate::common::pour_geometry::CopperRegion],
) {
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
            if regions.iter().any(|r| {
                Some(&r.net_name) == v.net_name.as_ref() && &r.layer != entry && r.contacts_via(v)
            }) || p.board.traces.iter().any(|t| {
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
        if !regions.iter().any(|r| {
            Some(&r.net_name) == v.net_name.as_ref() && &r.layer == layer && r.contacts_via(v)
        }) && !p.board.traces.iter().any(|t| {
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

fn preserves_rules(
    p: &Project,
    trial: &Project,
    lib: &HashMap<String, ComponentFootprint>,
) -> bool {
    checked_rules(p, trial, lib, false)
}
fn preserves_pair_rules(
    p: &Project,
    trial: &Project,
    lib: &HashMap<String, ComponentFootprint>,
) -> bool {
    checked_rules(p, trial, lib, true)
}
fn checked_rules(
    p: &Project,
    trial: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    allow_pair_drills: bool,
) -> bool {
    let source = |q: &Project| {
        crate::common::drc::source_rules::issues(q, lib)
            .into_iter()
            .map(|i| (i.code, i.message, format!("{:?}", i.location)))
            .collect::<BTreeSet<_>>()
    };
    if !source(trial).is_subset(&source(p)) {
        return false;
    }
    let mut allowed = cleanup::physical_issue_fingerprints(p, lib);
    if allow_pair_drills && trial.board.vias.len() > p.board.vias.len() {
        // Intentional filled laser landings still require process review at export.
        // Accept only the advisory for these new drill IDs in the route preview.
        let added = &trial.board.vias[p.board.vias.len()..];
        allowed.extend(
            crate::common::assembly_dfm::assembly_dfm_issues(trial, lib)
                .into_iter()
                .filter(|i| {
                    i.code == "DFM_VIA_IN_PAD_PROCESS"
                        && i.location
                            .as_ref()
                            .and_then(|l| l.via_id.as_ref())
                            .is_some_and(|id| added.iter().any(|v| &v.id == id))
                })
                .map(cleanup::canonicalize_issue_fingerprint),
        );
    }
    let found = cleanup::physical_issue_fingerprints(trial, lib);
    found.is_subset(&allowed)
}

fn preserves_planes(
    p: &Project,
    trial: &Project,
    lib: &HashMap<String, ComponentFootprint>,
) -> bool {
    if p.board.zones.is_empty() {
        return true;
    }
    let old = resolved_copper_regions(p, lib);
    let new = resolved_copper_regions(trial, lib);
    let nets: BTreeSet<_> = p.board.zones.iter().map(|z| &z.net_name).collect();
    nets.into_iter().all(|n| {
        bridge::preserves_groups(
            &pour_pad_components(p, lib, &old, n).pads,
            &pour_pad_components(trial, lib, &new, n).pads,
        )
    })
}

fn apply_widths(p: &Project, routes: &mut [NetRoute]) {
    for r in routes {
        if !nets::is_power_net(&r.name) {
            r.width = nets::preferred_trace_width(p, &r.name, p.design_rules.default_track_width)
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
    // A clearance check against individual cutouts cannot detect an island
    // severed by their union. Check the original, already-routed pairs too.
    if reservation::corridors(p, &copper_layers(p.board.layer_count)).is_empty()
        || !reservation::supported(p, lib, 0)
    {
        return route_candidates(p, lib, filter, lengths, progress, passes);
    }
    let (nt, nv) = (p.board.traces.len(), p.board.vias.len());
    let mut candidate = p.clone();
    let mut result = route_candidates(&mut candidate, lib, filter, lengths, progress, passes);
    if reservation::supported(&candidate, lib, 0)
        && reservation::gaps(&candidate) <= reservation::gaps(p)
    {
        *p = candidate;
        return result;
    }
    progress.report(|s| s.message = "既存の差動ペアの参照面を維持できる配線を選択中…".into());
    let initial = board_connectivity(p, lib).open_connections.len();
    let (mut routes, _, _) = collect_net_routes(p, lib, filter);
    apply_widths(p, &mut routes);
    let fixed = lengths
        .into_iter()
        .flat_map(|m| m.keys().cloned())
        .collect();
    merge::transplant(p, &candidate, lib, &routes, &fixed, nt, nv, 0, progress);
    let state = board_connectivity(p, lib);
    update_outcome(&mut result, p, &state, &routes, filter, nt, nv);
    progress.report(|s| {
        s.routed = initial.saturating_sub(state.open_connections.len());
        s.partial_traces = p.board.traces[nt..].to_vec();
        s.partial_vias = p.board.vias[nv..].to_vec();
    });
    result
}

fn route_candidates(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    filter: Option<&BTreeSet<String>>,
    lengths: Option<&HashMap<String, f64>>,
    progress: &ProgressReporter,
    passes: usize,
) -> AutorouteOutcome {
    let (nt, nv) = (p.board.traces.len(), p.board.vias.len());
    if passes < 6
        || progress.is_cancelled()
        || p.board.zones.is_empty()
        || p.board.imported_zone_fills.is_some()
        || !p.board.zone_fills.is_empty()
        || p.design_rules.hdi_core(p.board.layer_count).is_none()
    {
        return select(p, lib, filter, lengths, progress, passes);
    }
    let (mut routes, unresolved, skipped) = collect_net_routes(p, lib, filter);
    if !unresolved.is_empty() || !skipped.is_empty() {
        return select(p, lib, filter, lengths, progress, passes);
    }
    apply_widths(p, &mut routes);
    let fixed = lengths
        .into_iter()
        .flat_map(|m| m.keys().cloned())
        .collect();
    // Reserve the usual pairs first. Only pay for another routing run
    // when separate launches actually complete an additional pair.
    let mut seed = p.clone();
    let mut private = ProgressReporter::new(None, String::new());
    if let Some(cancel) = progress.cancellation_flag() {
        private = private.with_cancel(cancel);
    }
    let board = p.clone();
    let optimize = || {
        let mut private = ProgressReporter::new(None, String::new());
        if let Some(cancel) = progress.cancellation_flag() {
            private = private.with_cancel(cancel);
        }
        let mut q = pairs::array::seed(&board, lib, &routes, &fixed, &private)?;
        let protected = reservation::corridors(&q, &copper_layers(q.board.layer_count));
        let start = q.board.traces.len();
        let via = q.board.vias.len();
        route_once(&mut q, lib, filter, lengths, &private, passes, &protected);
        if private.is_cancelled() {
            return None;
        }
        merge::refine(&mut q, lib, &routes, &fixed, start, via, &private);
        Some(q)
    };
    let alternative = || {
        let layers = copper_layers(seed.board.layer_count);
        if seed.board.diff_pair_constraints.is_empty()
            || !reservation::corridors(&seed, &layers).is_empty()
            || private.is_cancelled()
        {
            return None;
        }
        pairs::route(&mut seed, lib, &routes, &fixed, &private);
        reservation::prioritize(&mut seed, nt, nv);
        let tr = seed.board.traces.len();
        pairs::independent(&mut seed, lib, &routes, &fixed, &private);
        if seed.board.traces.len() == tr
            || private.is_cancelled()
            || !reservation::supported(&seed, lib, nt)
        {
            return None;
        }
        let via = seed.board.vias.len();
        let protected = reservation::corridors(&seed, &layers);
        let start = seed.board.traces.len();
        route_once(
            &mut seed, lib, filter, lengths, &private, passes, &protected,
        );
        if private.is_cancelled() {
            return None;
        }
        merge::refine(&mut seed, lib, &routes, &fixed, start, via, &private);
        Some(seed)
    };
    let mut standard = || {
        // Build a separate candidate from the original copper. Never publish
        // speculative vias or let them become fixed in the ordinary trials.
        let plan = escape::Plan::build(p, lib, &routes, &fixed, progress);
        let first = if !plan.is_empty() && !progress.is_cancelled() {
            progress.report(|s| s.message = "BGAの混雑を予測して引き出し方向と層を選択中…".into());
            let mut private = ProgressReporter::new(None, String::new());
            if let Some(cancel) = progress.cancellation_flag() {
                private = private.with_cancel(cancel);
            }
            merge::initial(p, lib, &routes, &fixed, &private, &plan)
        } else {
            None
        };
        let joint = if !plan.is_empty() && filter.is_none() && !progress.is_cancelled() {
            progress.report(|s| s.message = "BGA全体の電源・信号の引き出しを同時に探索中…".into());
            escape::Plan::joint(p, lib, &routes, &fixed, &private)
                .and_then(|q| merge::initial(p, lib, &routes, &fixed, &private, &q))
        } else {
            None
        };
        let result = select(p, lib, filter, lengths, progress, passes);
        if result.unrouted_connections.is_empty() || progress.is_cancelled() {
            return (result, None);
        }
        progress.report(|s| s.message = "プレーン接続・BGA引き出し・差動ペアを再探索中…".into());
        let mut trial = p.clone();
        merge::refine(&mut trial, lib, &routes, &fixed, nt, nv, progress);
        if let Some(first) = first {
            progress.report(|s| s.message = "BGAの初期配線候補を比較中…".into());
            merge::integrate(
                &mut trial, &first, lib, &routes, &fixed, nt, nv, progress, &plan,
            );
        }

        if let Some(other) = joint {
            merge::transplant(
                &mut trial, &other, lib, &routes, &fixed, nt, nv, nt, progress,
            );
        }
        (result, Some(trial))
    };
    #[cfg(not(target_arch = "wasm32"))]
    let ((mut result, trial), donor, optimized) = std::thread::scope(|scope| {
        let joint = std::thread::Builder::new()
            .name("hdi-array".into())
            .spawn_scoped(scope, optimize);
        let worker = std::thread::Builder::new()
            .name("hdi-split-pairs".into())
            .spawn_scoped(scope, alternative);
        let current = standard();
        (
            current,
            worker
                .ok()
                .and_then(|w| w.join().expect("split pair routing trial")),
            joint
                .ok()
                .and_then(|w| w.join().expect("BGA routing trial")),
        )
    });
    #[cfg(target_arch = "wasm32")]
    let ((mut result, trial), donor, optimized) = (standard(), alternative(), optimize());
    let Some(mut trial) = trial else {
        return result;
    };
    if let Some(other) = donor.filter(|_| !progress.is_cancelled()) {
        progress.report(|s| s.message = "差動ペアの分岐と千鳥ビアの候補を比較中…".into());
        let old = resolved_copper_regions(&trial, lib);
        let new = resolved_copper_regions(&other, lib);
        let opens = |b: &Project| board_connectivity(b, lib).open_connections.len();
        let gain = opens(&trial).saturating_sub(opens(&other));
        if gain > 0
            && reservation::gaps(&other) <= reservation::gaps(&trial)
            && cluster::jogs(&other) <= cluster::jogs(&trial) + gain + 4
            && other.board.vias.len() <= trial.board.vias.len() + 6 * gain + 10
            && reservation::supported(&other, lib, nt)
            && routing_issues(&other, lib).is_subset(&routing_issues(&trial, lib))
            && routes.iter().all(|r| {
                bridge::preserves_groups(
                    &pour_pad_components(&trial, lib, &old, &r.name).pads,
                    &pour_pad_components(&other, lib, &new, &r.name).pads,
                )
            })
        {
            trial = other;
        } else {
            merge::combine(&mut trial, &other, lib, &routes, &fixed, nt, nv, progress);
        }
    }
    if !progress.is_cancelled() {
        merge::ground(&mut trial, lib, &routes, &fixed, nt, progress);
        let mut extra = trial.clone();
        pairs::independent(&mut extra, lib, &routes, &fixed, progress);
        if extra.board.traces.len() > trial.board.traces.len()
            && reservation::gaps(&extra) <= reservation::gaps(&trial)
            && reservation::supported(&extra, lib, nt)
        {
            trial = extra;
        }
    }
    if let Some(other) = optimized.filter(|_| !progress.is_cancelled()) {
        progress.report(|s| s.message = "BGA全体のビア配置と参照面を比較中…".into());
        merge::transfer(
            &mut trial, &other, lib, &routes, &fixed, nt, nv, nt, progress, true,
        );
    }
    if !progress.is_cancelled() && !board_connectivity(&trial, lib).open_connections.is_empty() {
        progress.report(|s| {
            s.message = "BGAの引き出しとプレーン接続に必要なビア深さを再評価中…".into()
        });
        merge::reclaim(&mut trial, lib, &routes, &fixed, nt, nv, progress);
        if !progress.is_cancelled() {
            relief::run(&mut trial, lib, &routes, &fixed, nt, progress);
            chains::run(&mut trial, lib, &routes, &fixed, nt, nv, progress);
            if passes >= 8 && !progress.is_cancelled() {
                progress
                    .report(|s| s.message = "BGAの内層ビアを塞ぐネットをまとめて再配線中…".into());
                merge::exchange_local_routes(&mut trial, lib, &routes, &fixed, nt, nv, progress);
                if filter.is_none() && !trial.board.diff_pair_constraints.is_empty() {
                    complete::run(&mut trial, lib, &routes, &fixed, nt, nv, progress);
                }
            }
        }
    }
    if progress.is_cancelled() {
        return result;
    }
    let state = board_connectivity(&trial, lib);
    let old = result.unrouted_connections.len();
    update_outcome(&mut result, &trial, &state, &routes, filter, nt, nv);
    *p = trial;
    progress.report(|s| {
        s.routed += old.saturating_sub(result.unrouted_connections.len());
        s.partial_traces = p.board.traces[nt..].to_vec();
        s.partial_vias = p.board.vias[nv..].to_vec();
    });
    result
}

fn select(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    filter: Option<&BTreeSet<String>>,
    lengths: Option<&HashMap<String, f64>>,
    progress: &ProgressReporter,
    passes: usize,
) -> AutorouteOutcome {
    let layers = copper_layers(p.board.layer_count);
    let corridors = reservation::corridors(p, &layers);
    let (nt, nv) = (p.board.traces.len(), p.board.vias.len());
    let eligible = corridors.is_empty()
        && passes >= 6
        && !progress.is_cancelled()
        && p.design_rules.hdi_core(layers.len()).is_some()
        && p.board.imported_zone_fills.is_none()
        && p.board.zone_fills.is_empty()
        && p.board.diff_pair_constraints.iter().any(|q| {
            let Some(ref_layer) = q
                .reference_layer
                .as_deref()
                .map(crate::common::reference_plane::reference_layer)
            else {
                return false;
            };
            p.board
                .zones
                .iter()
                .any(|z| z.layer == ref_layer && z.net_name.eq_ignore_ascii_case("GND"))
                && [&q.plus_net, &q.minus_net].iter().all(|n| {
                    filter.is_none_or(|f| f.contains(*n))
                        && !p
                            .board
                            .traces
                            .iter()
                            .any(|t| t.net_name.as_ref() == Some(*n))
                })
        });
    if !eligible {
        return route_once(p, lib, filter, lengths, progress, passes, &corridors);
    }
    let (mut routes, unresolved, skipped) = collect_net_routes(p, lib, filter);
    let fixed: BTreeSet<_> = lengths
        .into_iter()
        .flat_map(|m| m.keys().cloned())
        .collect();
    if !unresolved.is_empty()
        || !skipped.is_empty()
        || !routes
            .iter()
            .any(|r| bridge::unconstrained(p, &r.name, &fixed))
    {
        return route_once(p, lib, filter, lengths, progress, passes, &corridors);
    }
    apply_widths(p, &mut routes);
    let initial = board_connectivity(p, lib);
    let mut private = ProgressReporter::new(None, String::new());
    if let Some(cancel) = progress.cancellation_flag() {
        private = private.with_cancel(cancel);
    }
    let mut reserved = p.clone();
    let attempt = || {
        pairs::route(&mut reserved, lib, &routes, &fixed, &private);
        reservation::prioritize(&mut reserved, nt, nv);
        if reserved.board.traces.len() == nt || private.is_cancelled() {
            return None;
        }
        let protected = reservation::corridors(&reserved, &layers);
        let mut result = route_once(
            &mut reserved,
            lib,
            filter,
            lengths,
            &private,
            passes,
            &protected,
        );
        if private.is_cancelled() {
            return None;
        }
        result.traces_created = reserved.board.traces.len() - nt;
        result.vias_created = reserved.board.vias.len() - nv;
        result.wirelength = reserved.board.traces[nt..]
            .iter()
            .map(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1))
            .sum();
        Some(result)
    };
    // Independent projects, fixed evaluation order and shared cancellation.
    // Never publish a speculative layout to the editor.
    let mut standard = || route_once(p, lib, filter, lengths, progress, passes, &corridors);
    #[cfg(not(target_arch = "wasm32"))]
    let (ordinary, alternative) = std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("hdi-pair-trial".into())
            .spawn_scoped(scope, attempt);
        let ordinary = standard();
        progress.report(|s| s.message = "差動ペアの予約経路を比較中…".into());
        (
            ordinary,
            worker
                .ok()
                .and_then(|w| w.join().expect("reserved routing trial")),
        )
    });
    #[cfg(target_arch = "wasm32")]
    let (ordinary, alternative) = (standard(), {
        let mut run = attempt;
        run()
    });
    let Some(mut candidate) = alternative else {
        return ordinary;
    };
    if progress.is_cancelled()
        || candidate.unrouted_connections.len() > ordinary.unrouted_connections.len()
        || candidate.nets_routed < ordinary.nets_routed
        || candidate.remaining_shorts > ordinary.remaining_shorts
    {
        return ordinary;
    }
    // These trials start with identical fixed copper. Score generated
    // connections globally, but never sacrifice previously authored copper.
    let gain = ordinary.unrouted_connections.len() - candidate.unrouted_connections.len();
    let completed = |r: &AutorouteOutcome| {
        p.board
            .diff_pair_constraints
            .iter()
            .filter(|pair| {
                !r.unrouted_connections
                    .iter()
                    .any(|c| c.net == pair.plus_net || c.net == pair.minus_net)
            })
            .count()
    };
    let extra = completed(&candidate).saturating_sub(completed(&ordinary));
    if extra == 0
        || reservation::gaps(&reserved) > reservation::gaps(p)
        || cluster::jogs(&reserved)
            > cluster::jogs(p)
                + 4 * extra
                + gain
                + ordinary.vias_created.saturating_sub(candidate.vias_created) / 2
        || candidate.vias_created > ordinary.vias_created + 10 * extra + 2 * gain
        || !reservation::supported(&reserved, lib, nt)
        || progress.is_cancelled()
    {
        return ordinary;
    }
    progress.report(|s| s.message = "通常配線と差動ペア優先配線を統合中…".into());
    merge::combine(&mut reserved, p, lib, &routes, &fixed, nt, nv, &private);
    if progress.is_cancelled() {
        return ordinary;
    }
    *p = reserved;
    let final_state = board_connectivity(p, lib);
    update_outcome(&mut candidate, p, &final_state, &routes, filter, nt, nv);
    progress.report(|s| {
        s.routed = initial
            .open_connections
            .len()
            .saturating_sub(final_state.open_connections.len());
        s.partial_traces = p.board.traces[nt..].to_vec();
        s.partial_vias = p.board.vias[nv..].to_vec();
    });
    candidate
}
fn routing_issues(
    q: &Project,
    lib: &HashMap<String, ComponentFootprint>,
) -> BTreeSet<(String, String, String)> {
    board_copper_drc_uncapped(q, lib)
        .into_iter()
        .chain(crate::common::drc::source_rules::issues(q, lib))
        .chain(crate::common::drc::design_intent_drc(q, lib))
        .chain(crate::common::reference_plane::reference_plane_issues(
            q, lib,
        ))
        .map(|i| (i.code, i.message, format!("{:?}", i.location)))
        .collect::<BTreeSet<_>>()
}
fn route_once(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    filter: Option<&BTreeSet<String>>,
    lengths: Option<&HashMap<String, f64>>,
    progress: &ProgressReporter,
    passes: usize,
    corridors: &[reservation::Corridor],
) -> AutorouteOutcome {
    let (mut routes, unresolved_pins, skipped_parts) = collect_net_routes(p, lib, filter);
    let fixed: BTreeSet<_> = lengths
        .into_iter()
        .flat_map(|m| m.keys().cloned())
        .collect();
    apply_widths(p, &mut routes);
    let (nt, nv) = (p.board.traces.len(), p.board.vias.len());
    let mut state = board_connectivity(p, lib);
    let initial = state.open_connections.len();
    let mut iterations = 0;
    progress.mark_started(1, initial, passes * routes.len());
    let issues = |q: &Project| routing_issues(q, lib);
    let baseline = issues(p);
    let layers = copper_layers(p.board.layer_count);
    let respects = |trial: &Project| {
        corridors.is_empty()
            || trial.board.traces[nt..]
                .iter()
                .all(|t| reservation::clear(t, &layers, corridors))
    };
    // On large, dense planes hundreds of speculative via-in-pad stacks
    // can obstruct the first signal escapes. Plan those escapes on a copy
    // before stitching. Refill the original zones and verify all prior
    // island groups before accepting any part of this candidate.
    let mut remaining = passes;
    let plane_opens = state
        .open_connections
        .iter()
        .filter(|c| p.board.zones.iter().any(|z| z.net_name == c.net_name))
        .count();
    if passes >= 4
        && plane_opens >= 64
        && skipped_parts.is_empty()
        && !progress.is_cancelled()
        && p.board.imported_zone_fills.is_none()
        && p.board.zone_fills.is_empty()
    {
        let mut candidate = p.clone();
        candidate.board.zones.clear();
        let result = route_once(
            &mut candidate,
            lib,
            filter,
            lengths,
            progress,
            passes,
            corridors,
        );
        candidate.board.zones.clone_from(&p.board.zones);
        let next = board_connectivity(&candidate, lib);
        if !progress.is_cancelled()
            && next.open_connections.len() < initial
            && preserves_planes(p, &candidate, lib)
            && issues(&candidate).is_subset(&baseline)
        {
            *p = candidate;
            state = next;
            iterations = result.iterations;
            remaining = passes - iterations;
        }
    }
    progress.report(|s| {
        s.total_conns = initial;
        s.total_steps = passes * routes.len();
        s.routed = initial - state.open_connections.len();
        s.partial_traces = p.board.traces[nt..].to_vec();
        s.partial_vias = p.board.vias[nv..].to_vec();
    });
    let start_traces = p.board.traces.len();
    let start_vias = p.board.vias.len();
    // Seed only explicitly authored planes. Strip drill tips beyond the
    // first reachable copper and verify actual contact after refilling.
    if !p.board.zones.is_empty()
        && passes > 0
        && !progress.is_cancelled()
        && p.design_rules.hdi_core(p.board.layer_count).is_some()
        && skipped_parts.is_empty()
    {
        let planes: BTreeSet<_> = p
            .board
            .zones
            .iter()
            .filter(|z| {
                routes.iter().any(|r| r.name == z.net_name)
                    && bridge::unconstrained(p, &z.net_name, &fixed)
            })
            .map(|z| z.net_name.clone())
            .collect();
        let pins = state
            .open_connections
            .iter()
            .filter(|c| planes.contains(&c.net_name))
            .flat_map(|c| [c.from.as_str(), c.to.as_str()])
            .collect();
        let mut trial = p.clone();
        fanout(&mut trial, lib, &planes, &pins, 3, progress, corridors);
        let end = trial.board.vias.len();
        let fill = resolved_copper_regions(&trial, lib);
        prune(&mut trial, p.board.vias.len(), end, &fill);
        protect(p, &mut trial, lib, progress);
        let next = board_connectivity(&trial, lib);
        if !progress.is_cancelled()
            && next.open_connections.len() < state.open_connections.len()
            && respects(&trial)
            && issues(&trial).is_subset(&baseline)
            && preserves_planes(p, &trial, lib)
        {
            *p = trial;
            state = next;
        }
    }
    for (pass, cell) in [1., 0.8, 0.55, 0.65, 0.5, 0.6, 0.5, 0.45]
        .into_iter()
        .take(remaining)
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
        fanout(&mut trial, lib, &names, &pins, pass, progress, corridors);
        let end = trial.board.vias.len();
        connect_tuned(
            &mut trial, lib, &routes, &fixed, cell, true, progress, None, corridors, None,
        );
        let fill = resolved_copper_regions(&trial, lib);
        prune(&mut trial, start, end, &fill);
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
        if !respects(&trial) {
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
    if remaining > 1
        && iterations > 1
        && !progress.is_cancelled()
        && routes.len() < BLOCK as usize - 1
    {
        reduce::reduce(
            p,
            lib,
            &routes,
            &fixed,
            start_traces,
            start_vias,
            progress,
            corridors,
        );
        state = board_connectivity(p, lib);
    }
    if remaining > 1
        && iterations > 1
        && !progress.is_cancelled()
        && !state.open_connections.is_empty()
    {
        // Only copper created in this invocation is eligible for displacement.
        let owned = p.board.traces[start_traces..]
            .iter()
            .map(|t| t.id.clone())
            .collect();
        let mut trial = p.clone();
        if bridge::repair_pass(&mut trial, lib, &routes, &fixed, Some(&owned)).is_some()
            && !progress.is_cancelled()
            && respects(&trial)
            && issues(&trial).is_subset(&baseline)
            && preserves_planes(p, &trial, lib)
        {
            *p = trial;
            state = board_connectivity(p, lib);
        }
    }
    if remaining >= 6 && iterations >= 2 && !progress.is_cancelled() {
        let mut trial = p.clone();
        cluster::retry(
            &mut trial,
            lib,
            &routes,
            &fixed,
            start_traces,
            start_vias,
            progress,
            corridors,
        );
        if !progress.is_cancelled() && respects(&trial) && issues(&trial).is_subset(&baseline) {
            *p = trial;
            state = board_connectivity(p, lib);
        }
    }
    // Commit endpoint alignment separately: a shortcut that disconnects a
    // branch must never undo earlier repairs elsewhere on the same net.
    for finish in [cleanup::settle_hdi, cleanup::smooth_hdi] {
        if p.board.traces.len() == start_traces || progress.is_cancelled() {
            break;
        }
        // Preserve every pad group, including partial nets. A constant
        // number of opens alone cannot prove a branch survived a trim.
        let mut trial = p.clone();
        finish(&mut trial, lib, start_traces, progress);
        // Keep original indices for per-net rollback, but remove retired
        // copper before deriving plane contacts or submitting the board.
        let edits = trial.board.traces.split_off(start_traces);
        trial
            .board
            .traces
            .extend(edits.iter().filter(|t| t.net_name.is_some()).cloned());
        let old = resolved_copper_regions(p, lib);
        let new = resolved_copper_regions(&trial, lib);
        let changed: BTreeSet<_> = p.board.traces[start_traces..]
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
            if (!corridors.is_empty()
                && trial.board.traces[start_traces..].iter().any(|t| {
                    t.net_name.as_deref() == Some(name)
                        && !reservation::clear(t, &layers, corridors)
                }))
                || !bridge::preserves_groups(
                    &pour_pad_components(p, lib, &old, name).pads,
                    &pour_pad_components(&trial, lib, &new, name).pads,
                )
            {
                restore.insert(name);
            }
        }
        trial.board.traces.truncate(start_traces);
        for (a, b) in p.board.traces[start_traces..].iter().zip(edits) {
            if a.net_name.as_deref().is_some_and(|n| restore.contains(n)) {
                trial.board.traces.push(a.clone());
            } else if b.net_name.is_some() {
                trial.board.traces.push(b);
            }
        }
        if !progress.is_cancelled()
            && respects(&trial)
            && issues(&trial).is_subset(&baseline)
            && preserves_planes(p, &trial, lib)
        {
            *p = trial;
            state = board_connectivity(p, lib);
        }
    }
    if !corridors.is_empty() && !p.board.zones.is_empty() && !progress.is_cancelled() {
        let current = p.clone();
        reservation::join_stubs(p, nt, &fixed, |trial, n| {
            !progress.is_cancelled()
                && respects(trial)
                && issues(trial).is_subset(&baseline)
                && bridge::preserves_groups(
                    &pour_pad_components(&current, lib, &resolved_copper_regions(&current, lib), n)
                        .pads,
                    &pour_pad_components(trial, lib, &resolved_copper_regions(trial, lib), n).pads,
                )
                && preserves_planes(&current, trial, lib)
        });
        state = board_connectivity(p, lib);
    }
    if !progress.is_cancelled()
        && skipped_parts.is_empty()
        && p.design_rules.hdi_core(p.board.layer_count).is_some()
        && !p.board.diff_pair_constraints.is_empty()
    {
        pairs::route(p, lib, &routes, &fixed, progress);
        state = board_connectivity(p, lib);
    }
    progress.report(|s| {
        s.routed = initial.saturating_sub(state.open_connections.len());
        s.partial_traces = p.board.traces[nt..].to_vec();
        s.partial_vias = p.board.vias[nv..].to_vec();
    });
    let mut outcome = AutorouteOutcome {
        astar_fallbacks: 0,
        iterations,
        remaining_shorts: baseline
            .iter()
            .filter(|(c, ..)| c.contains("SHORT"))
            .count(),
        unresolved_pins,
        skipped_parts,
        nets_routed: 0,
        traces_created: 0,
        vias_created: 0,
        wirelength: 0.,
        unrouted_connections: vec![],
    };
    update_outcome(&mut outcome, p, &state, &routes, filter, nt, nv);
    outcome
}

fn update_outcome(
    outcome: &mut AutorouteOutcome,
    p: &Project,
    state: &crate::common::connectivity::BoardConnectivity,
    routes: &[NetRoute],
    filter: Option<&BTreeSet<String>>,
    nt: usize,
    nv: usize,
) {
    let attempted = |n: &str| routes.iter().any(|r| r.name == n);
    outcome.nets_routed = state
        .nets
        .iter()
        .filter(|n| attempted(&n.net_name) && n.connected_segments == n.required_segments)
        .count();
    outcome.traces_created = p.board.traces.len() - nt;
    outcome.vias_created = p.board.vias.len() - nv;
    outcome.wirelength = p.board.traces[nt..]
        .iter()
        .map(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1))
        .sum();
    outcome.unrouted_connections = state
        .open_connections
        .iter()
        .filter(|c| filter.is_none_or(|f| f.contains(&c.net_name)))
        .map(|c| UnroutedConnection {
            net: c.net_name.clone(),
            from: c.from.clone(),
            to: c.to.clone(),
        })
        .collect();
}

pub(in crate::auto_router) fn resume_complete(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
    start: crate::auto_router::diagnostics::hdi::RecoveryStage,
) {
    let (mut routes, _, _) = collect_net_routes(p, lib, None);
    apply_widths(p, &mut routes);
    complete::execute(p, lib, &routes, &BTreeSet::new(), nt, nv, progress, start);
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
    fn escape_plan_shares_channels_and_never_opens_blocked_cells() {
        let (p, lib) = fixture(4.);
        let (mut routes, _, _) = collect_net_routes(&p, &lib, None);
        apply_widths(&p, &mut routes);
        let fixed = BTreeSet::from(["SIG17".to_string()]);
        let progress = ProgressReporter::new(None, String::new());
        let plan = escape::Plan::build(&p, &lib, &routes, &fixed, &progress);
        assert_eq!(plan.windows.len(), 2);
        assert_eq!(plan.names().len(), 4);
        assert!(!plan.names().contains("SIG17"));
        let mut m = build(&p, &lib, &routes, 0.9, 0.5, &p.design_rules).unwrap();
        let original = m.track.clone();
        let mut changed = 0;
        for r in &routes {
            let only = BTreeSet::from([r.name.clone()]);
            let (single, _, _) = collect_net_routes(&p, &lib, Some(&only));
            let solo = escape::Plan::build(&p, &lib, &single, &fixed, &progress);
            solo.guide(&mut m, &r.name);
            let alone = m.escape_cost.clone();
            plan.guide(&mut m, &r.name);
            if m.escape_cost != alone {
                changed += 1;
            }
        }
        assert!(
            changed > 0,
            "neighboring launches should change the routing costs"
        );
        assert_eq!(m.track, original);
        plan.guide(&mut m, "SIG17");
        assert!(m.escape_cost.is_empty());
        let rank = plan.rank("SIG12");
        routes.reverse();
        let reversed = escape::Plan::build(&p, &lib, &routes, &fixed, &progress);
        assert_eq!(rank, reversed.rank("SIG12"));
        plan.guide(&mut m, "SIG12");
        let expected = m.escape_cost.clone();
        reversed.guide(&mut m, "SIG12");
        assert_eq!(m.escape_cost, expected);
    }

    #[test]
    fn final_pass_respects_locked_copper_and_reconnects_both_nets() {
        let (mut p, lib) = fixture(5.);
        p.board.zones.push(plane("GND"));
        let names = BTreeSet::from(["SIG11".to_string(), "SIG12".to_string()]);
        let (mut routes, _, _) = collect_net_routes(&p, &lib, Some(&names));
        apply_widths(&p, &mut routes);
        let progress = ProgressReporter::new(None, String::new());
        let r = routes.iter().find(|r| r.name == "SIG11").unwrap();
        let (a, b) = (&r.anchors[0], &r.anchors[1]);
        let layers = copper_layers(10);
        for (i, u) in [a, b].into_iter().enumerate() {
            p.board.vias.push(via(
                format!("arv-{i}"),
                &r.name,
                (u.x, u.y),
                &layers,
                0,
                1,
                ViaKind::Micro,
                ViaSpec::default(),
            ));
        }
        p.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "ar-crossing".into(),
            layer: layers[1].clone(),
            net_name: Some(r.name.clone()),
            width: r.width,
            x1: a.x,
            y1: a.y,
            x2: b.x,
            y2: b.y,
        });
        let before = json!(p);
        let locked = BTreeSet::from(["SIG11".to_string()]);
        complete::run(&mut p, &lib, &routes, &locked, 0, 0, &progress);
        assert_eq!(before, json!(p));
        complete::run(&mut p, &lib, &routes, &BTreeSet::new(), 1, 2, &progress);
        assert_eq!(before, json!(p));
        complete::run(&mut p, &lib, &routes, &BTreeSet::new(), 0, 0, &progress);
        assert!(board_connectivity(&p, &lib)
            .open_connections
            .iter()
            .all(|c| !names.contains(&c.net_name)));
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
        assert_eq!(reservation::gaps(&p), 0);
    }

    #[test]
    fn stack_exchange_preserves_the_crossing_net_and_locked_suffix() {
        let (mut p, lib) = fixture(5.);
        let names = BTreeSet::from(["SIG11".to_string(), "SIG12".to_string()]);
        let (mut routes, _, _) = collect_net_routes(&p, &lib, Some(&names));
        apply_widths(&p, &mut routes);
        let progress = ProgressReporter::new(None, String::new());
        let r = routes.iter().find(|r| r.name == "SIG11").unwrap();
        let (a, b) = (&r.anchors[0], &r.anchors[1]);
        let layers = copper_layers(10);
        for (i, u) in [a, b].into_iter().enumerate() {
            p.board.vias.push(via(
                format!("arv-{i}"),
                &r.name,
                (u.x, u.y),
                &layers,
                0,
                1,
                ViaKind::Micro,
                ViaSpec::default(),
            ));
        }
        p.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "ar-crossing".into(),
            layer: layers[1].clone(),
            net_name: Some(r.name.clone()),
            width: r.width,
            x1: a.x,
            y1: a.y,
            x2: b.x,
            y2: b.y,
        });
        let before = json!(p);
        let locked = BTreeSet::from(["SIG11".to_string()]);
        merge::exchange_local_routes(&mut p, &lib, &routes, &locked, 0, 0, &progress);
        assert_eq!(before, json!(p));
        merge::exchange_local_routes(&mut p, &lib, &routes, &BTreeSet::new(), 1, 2, &progress);
        assert_eq!(before, json!(p));
        merge::exchange_local_routes(&mut p, &lib, &routes, &BTreeSet::new(), 0, 0, &progress);
        assert!(board_connectivity(&p, &lib)
            .open_connections
            .iter()
            .all(|c| !names.contains(&c.net_name)));
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
        assert_eq!(reservation::gaps(&p), 0);
    }

    #[test]
    fn planned_first_pass_respects_filter_and_leaves_input_untouched() {
        let (p, lib) = fixture(4.);
        let only = BTreeSet::from(["SIG12".to_string()]);
        let (mut routes, _, _) = collect_net_routes(&p, &lib, Some(&only));
        apply_widths(&p, &mut routes);
        let fixed = BTreeSet::new();
        let progress = ProgressReporter::new(None, String::new());
        let plan = escape::Plan::build(&p, &lib, &routes, &fixed, &progress);
        let candidate = merge::initial(&p, &lib, &routes, &fixed, &progress, &plan).unwrap();
        assert!(p.board.traces.is_empty() && p.board.vias.is_empty());
        assert!(!candidate.board.vias.is_empty());
        assert!(candidate
            .board
            .traces
            .iter()
            .all(|t| t.net_name.as_deref() == Some("SIG12")));
        assert!(candidate
            .board
            .vias
            .iter()
            .all(|v| v.net_name.as_deref() == Some("SIG12")));
        assert!(!board_connectivity(&candidate, &lib)
            .open_connections
            .iter()
            .any(|c| c.net_name == "SIG12"));
        assert!(board_copper_drc_uncapped(&candidate, &lib).is_empty());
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
        fanout(&mut p, &lib, &names, &pins, 5, &progress, &[]);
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
        prune(&mut p, 0, end, &[]);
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
    fn laser_map_distinguishes_land_owner_drill_depth_and_spacing() {
        let (p, lib) = fixture(4.);
        let (routes, _, _) = collect_net_routes(&p, &lib, None);
        let i = routes.iter().position(|r| r.name == "SIG12").unwrap();
        let id = i as u16 + 1;
        let a = &routes[i].anchors[0];
        let x = a.x;
        let y = a.y;
        let mut m = raster(
            &p,
            &lib,
            &routes,
            0.9,
            0.25,
            &p.design_rules,
            None,
            Some(((x - 10., y - 10.), (x + 10., y + 10.))),
            true,
        )
        .unwrap();
        let k = 40 * m.g.cols + 40;
        assert_eq!(m.pos(k), (x, y));
        assert_eq!(m.laser.as_ref().unwrap()[k], id);
        assert_eq!(m.laser.as_ref().unwrap()[k + 1], BLOCK);
        assert_eq!(m.partial.as_ref().unwrap()[k], BLOCK);
        assert_eq!(m.barrel[k], BLOCK);
        let mut other = via(
            "other".into(),
            "SIG13",
            (x + 4., y),
            &m.layers,
            1,
            2,
            ViaKind::Micro,
            ViaSpec::default(),
        );
        m.hole(&other, BLOCK);
        assert!(free(m.laser.as_ref().unwrap()[m.n + k], id));
        assert_eq!(m.partial.as_ref().unwrap()[m.n + k], BLOCK);
        other.x -= 0.01;
        m.hole(&other, BLOCK);
        assert_eq!(m.laser.as_ref().unwrap()[m.n + k], BLOCK);
    }

    #[test]
    fn focused_stacks_stop_at_the_core_on_one_step_hdi() {
        let (mut p, lib) = fixture(4.);
        p.design_rules = DesignRulesConfig::jlcpcb_hdi(1);
        let (routes, _, _) = collect_net_routes(&p, &lib, None);
        let r = routes.iter().find(|r| r.name == "SIG12").unwrap();
        let pins = BTreeSet::from([r.anchors[0].label.as_str()]);
        fanout_depth(
            &mut p,
            &lib,
            &BTreeSet::from([r.name.clone()]),
            &pins,
            3,
            &ProgressReporter::new(None, String::new()),
            &[],
            Some(3),
        );
        assert_eq!(
            p.board
                .vias
                .iter()
                .map(|v| v.layer_span())
                .collect::<Vec<_>>(),
            vec![(0, 1), (1, 8)]
        );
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
    fn plane(net: &str) -> core_rs::BoardZone {
        core_rs::BoardZone {
            id: "plane".into(),
            layer: "in1_copper".into(),
            net_name: net.into(),
            outline: vec![[0., 0.], [160., 0.], [160., 90.], [0., 90.]],
            clearance: 2.,
            edge_clearance: 2.,
            thermal_relief: false,
            spoke_width: 2.5,
        }
    }

    #[test]
    fn unrelated_laser_at_four_tenths_blocks_every_centred_pair_launch() {
        let (mut p, lib) = fixture(4.);
        let mut zone = plane("GND");
        zone.clearance = 2.5;
        p.board.zones.push(zone);
        p.board.diff_pair_constraints.push(
            serde_json::from_value(json!({
                "id":"pair","plus_net":"SIG11","minus_net":"SIG7","spacing":1.2,
                "reference_layer":"In1.Cu"
            }))
            .unwrap(),
        );
        let layers = copper_layers(10);
        let pads = resolve_board_pads(&p, &lib);
        let a = pads
            .iter()
            .find(|a| a.net.as_deref() == Some("SIG11"))
            .unwrap();
        let b = pads
            .iter()
            .find(|b| b.component_id == a.component_id && b.net.as_deref() == Some("SIG12"))
            .unwrap();
        assert!(((a.cx - b.cx).hypot(a.cy - b.cy) - 4.).abs() < 1e-6);
        for pad in [a, b] {
            for i in 0..2 {
                p.board.vias.push(via(
                    format!("{}-{i}", pad.pin),
                    pad.net.as_ref().unwrap(),
                    (pad.cx, pad.cy),
                    &layers,
                    i,
                    i + 1,
                    ViaKind::Micro,
                    ViaSpec::default(),
                ));
            }
        }
        let mut exits = 0;
        for k in 0..8 {
            let (dy, dx) = (k as f64 * std::f64::consts::FRAC_PI_4).sin_cos();
            p.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: "exit".into(),
                layer: layers[2].clone(),
                net_name: a.net.clone(),
                width: 0.9,
                x1: a.cx,
                y1: a.cy,
                x2: a.cx + 5. * dx,
                y2: a.cy + 5. * dy,
            });
            let issues = crate::common::reference_plane::reference_plane_issues(&p, &lib);
            assert!(issues
                .iter()
                .any(|i| i.code == "SIGPAIR_REFERENCE_GND_INTERRUPTED"));
            let t = p.board.traces.last_mut().unwrap();
            t.x1 += 0.79 * dx;
            t.y1 += 0.79 * dy;
            let check = |q: &Project| {
                crate::common::reference_plane::reference_plane_issues(q, &lib).is_empty()
            };
            if check(&p) {
                exits += 1;
                let mut broken = p.clone();
                for mut v in p.board.vias[2..].iter().cloned() {
                    v.x = 2. * a.cx - b.cx;
                    v.y = 2. * a.cy - b.cy;
                    v.net_name = Some("SIG10".to_owned());
                    v.id.push_str("-opposite");
                    broken.board.vias.push(v);
                }
                assert!(!check(&broken));
                let mut broken = p.clone();
                broken.board.vias.remove(1);
                assert!(!check(&broken));
                let t = p.board.traces.last_mut().unwrap();
                t.x1 += 0.02 * dx;
                t.y1 += 0.02 * dy;
                assert!(!check(&p));
            }
            p.board.traces.pop();
        }
        assert_eq!(exits, 3);
    }

    #[test]
    fn refill_cannot_separate_the_reference_under_a_fixed_pair() {
        let (mut p, lib) = fixture(5.);
        let layers = copper_layers(10);
        p.board.zones.push(plane("GND"));
        p.board
            .diff_pair_constraints
            .push(core_rs::BoardDiffPairConstraint {
                id: "D".into(),
                plus_net: "SIG7".into(),
                minus_net: "SIG12".into(),
                target_impedance_ohms: 90.,
                spacing: 15.1,
                max_skew: 0.1,
                length_tolerance: 0.1,
                reference_layer: Some("In1.Cu".into()),
            });
        let (routes, _, _) = collect_net_routes(&p, &lib, None);
        let signal = routes.iter().find(|r| r.name == "SIG17").unwrap();
        let y = signal.anchors[0].y;
        let track = |net: &str, z: usize, y: f64, x: f64| BoardTrace {
            bulge: 0.0,
            id: net.into(),
            net_name: Some(net.into()),
            layer: layers[z].clone(),
            width: 0.9,
            x1: x,
            y1: y,
            x2: 160. - x,
            y2: y,
        };
        p.board.traces.extend([
            track("SIG7", 2, y - 8., 25.),
            track("SIG12", 2, y + 8., 25.),
        ]);
        let mut donor = p.clone();
        donor.board.traces.push(track("SIG17", 1, y, 3.));
        for a in &signal.anchors {
            donor.board.vias.push(via(
                a.label.clone(),
                "SIG17",
                (a.x, a.y),
                &layers,
                0,
                1,
                ViaKind::Micro,
                ViaSpec::from_rules(&p.design_rules),
            ));
        }
        assert!(reservation::supported(&p, &lib, 0));
        assert!(reservation::supported(&donor, &lib, 2));
        assert!(crate::common::reference_plane::reference_plane_issues(&donor, &lib).is_empty());
        assert!(!reservation::supported(&donor, &lib, 0));
        assert!(
            board_connectivity(&donor, &lib).open_connections.len()
                < board_connectivity(&p, &lib).open_connections.len()
        );
        merge::transplant(
            &mut p,
            &donor,
            &lib,
            &routes,
            &BTreeSet::new(),
            2,
            0,
            0,
            &ProgressReporter::new(None, String::new()),
        );
        assert_eq!(p.board.traces.len(), 2);
        assert!(p.board.vias.is_empty());
    }

    #[test]
    fn array_selection_keeps_both_polarities_and_fixed_nets() {
        let (mut p, lib) = fixture(5.);
        p.board.zones.push(plane("GND"));
        p.schematic.nets.clear();
        for i in [2, 7, 17, 22] {
            p.schematic.nets.push(Net {
                name: format!("SIG{i}"),
                pins: vec![format!("U1:{i}"), format!("U2:{i}")],
            });
        }
        p.schematic.synchronize_top_module_from_legacy_view();
        for (a, b) in [(2, 7), (17, 22)] {
            p.board
                .diff_pair_constraints
                .push(core_rs::BoardDiffPairConstraint {
                    id: format!("D{a}"),
                    plus_net: format!("SIG{a}"),
                    minus_net: format!("SIG{b}"),
                    target_impedance_ohms: 90.,
                    spacing: 1.2,
                    max_skew: 0.1,
                    length_tolerance: 0.1,
                    reference_layer: Some("In1.Cu".into()),
                });
        }
        let (mut routes, _, _) = collect_net_routes(&p, &lib, None);
        apply_widths(&p, &mut routes);
        let progress = ProgressReporter::new(None, String::new());
        let donor = pairs::array::seed(&p, &lib, &routes, &BTreeSet::new(), &progress).unwrap();
        assert!(board_connectivity(&donor, &lib).open_connections.is_empty());
        assert!(reservation::supported(&donor, &lib, 0));
        assert_eq!(reservation::gaps(&donor), 0);
        assert!(routing_issues(&donor, &lib).is_empty());
        let fixed = BTreeSet::from(["SIG2".to_owned()]);
        merge::transfer(
            &mut p, &donor, &lib, &routes, &fixed, 0, 0, 0, &progress, true,
        );
        assert_eq!(board_connectivity(&p, &lib).open_connections.len(), 2);
        assert!(p
            .board
            .traces
            .iter()
            .all(|t| matches!(t.net_name.as_deref(), Some("SIG17" | "SIG22"))));
        assert!(reservation::supported(&p, &lib, 0));
        assert!(routing_issues(&p, &lib).is_empty());
    }

    #[test]
    fn reclaim_uses_only_the_required_laser_spans_and_never_changes_fixed_holes() {
        let (mut p, lib) = fixture(5.);
        let (routes, _, _) = collect_net_routes(&p, &lib, None);
        let layers = copper_layers(10);
        for (i, x) in [60., 90.].into_iter().enumerate() {
            p.board.vias.push(via(
                format!("hole-{i}"),
                "SIG12",
                (x, 45.),
                &layers,
                0,
                9,
                ViaKind::Through,
                ViaSpec::from_rules(&p.design_rules),
            ));
            for z in [0, 2] {
                p.board.traces.push(BoardTrace {
                    bulge: 0.0,
                    id: format!("trace-{i}-{z}"),
                    net_name: Some("SIG12".into()),
                    layer: layers[z].clone(),
                    x1: x,
                    y1: 45.,
                    x2: x + 10.,
                    y2: 45.,
                    width: 0.9,
                });
            }
        }
        let progress = ProgressReporter::new(None, String::new());
        assert_eq!(
            spans::shorten(
                &mut p,
                &routes,
                &BTreeSet::from(["SIG12".into()]),
                1,
                &progress
            ),
            0
        );
        assert_eq!(
            spans::shorten(&mut p, &routes, &BTreeSet::new(), 1, &progress),
            1
        );
        assert_eq!(p.board.vias[0].id, "hole-0");
        assert!(p.board.vias[0].is_through());
        assert_eq!(p.board.vias.len(), 3);
        for (i, v) in p.board.vias[1..].iter().enumerate() {
            assert_eq!(v.layer_span(), (i, i + 1));
            assert_eq!(v.stack.as_ref().unwrap().kind, ViaKind::Micro);
        }
    }

    #[test]
    fn elongated_ground_contact_escapes_beyond_keepout() {
        let (mut p, mut lib) = fixture(5.);
        let fp = lib
            .get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap();
        fp.pads.retain(|a| a.pin == "12");
        let pad = &mut fp.pads[0];
        pad.x = 0.;
        pad.width = 29.;
        pad.height = 3.5;
        pad.shape = Some("rect".into());
        pad.round = Some(false);
        p.schematic.nets.retain(|n| n.name == "SIG12");
        p.schematic.nets[0].name = "GND".into();
        p.schematic.synchronize_top_module_from_legacy_view();
        p.board.zones.push(plane("GND"));
        let (routes, _, _) = collect_net_routes(&p, &lib, None);
        let y = routes[0].anchors[0].y;
        let layers = copper_layers(10);
        p.board.vias.push(via(
            "tie".into(),
            "GND",
            (56., y),
            &layers,
            0,
            1,
            ViaKind::Micro,
            ViaSpec::from_rules(&p.design_rules),
        ));
        p.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "existing".into(),
            net_name: Some("GND".into()),
            layer: layers[0].clone(),
            x1: 48.,
            y1: y,
            x2: 56.,
            y2: y,
            width: 2.4,
        });
        p.board.keepouts.push(
            serde_json::from_value(json!({
                "id":"fingers","outline":[[100.,0.],[160.,0.],[160.,90.],[100.,90.]],
                "layers":["front_copper"],"forbid_traces":false,"forbid_vias":true
            }))
            .unwrap(),
        );
        assert_eq!(board_connectivity(&p, &lib).open_connections.len(), 1);
        taps::run(
            &mut p,
            &lib,
            &routes,
            &BTreeSet::new(),
            1,
            &ProgressReporter::new(None, String::new()),
        );
        assert!(board_connectivity(&p, &lib).open_connections.is_empty());
        assert_eq!(p.board.vias.len(), 2);
        assert!(p.board.vias[1].x + 1.25 < 100.);
        assert_eq!(reservation::gaps(&p), 0);
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
    }

    #[test]
    fn neighbouring_detours_share_a_clear_tangent_without_moving_locked_copper() {
        let (mut p, lib) = fixture(5.);
        let (routes, _, _) = collect_net_routes(&p, &lib, None);
        let pts = [
            (55., 45.),
            (62., 45.),
            (64., 47.),
            (72., 47.),
            (74., 45.),
            (82., 45.),
        ];
        let layer = copper_layers(10)[2].clone();
        for (i, w) in pts.windows(2).enumerate() {
            p.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: format!("ar-path-{i}"),
                net_name: Some("SIG12".into()),
                layer: layer.clone(),
                width: 0.9,
                x1: w[0].0,
                y1: w[0].1,
                x2: w[1].0,
                y2: w[1].1,
            });
        }
        let progress = ProgressReporter::new(None, String::new());
        let before = cluster::jogs(&p);
        assert!(before > 0);
        chains::run(
            &mut p,
            &lib,
            &routes,
            &BTreeSet::from(["SIG12".to_owned()]),
            0,
            0,
            &progress,
        );
        assert_eq!(p.board.traces.len(), 5);
        chains::run(&mut p, &lib, &routes, &BTreeSet::new(), 0, 0, &progress);
        assert_eq!(cluster::jogs(&p), 0);
        assert_eq!(p.board.traces.len(), 1);
        let t = &p.board.traces[0];
        assert_eq!((t.x1, t.y1, t.x2, t.y2), (55., 45., 82., 45.));
    }

    #[test]
    fn preflight_pairs_are_atomic_across_packages_and_never_edit_input() {
        let (mut p, mut lib) = fixture(4.);
        let fp = lib
            .get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap();
        for i in 0..7 {
            let mut a = fp.pads[0].clone();
            a.x = 1. + 4. * i as f64;
            a.y = 26.;
            a.pin = (25 + i).to_string();
            fp.pads.push(a);
        }
        p.board.zones.push(plane("GND"));
        p.board.diff_pair_constraints.push(
            serde_json::from_value(json!({
                "id":"PAIR","plus_net":"SIG11","minus_net":"SIG12","spacing":1.2,
                "reference_layer":"In1.Cu"
            }))
            .unwrap(),
        );
        let original = json!(p);
        let (routes, _, _) = collect_net_routes(&p, &lib, None);
        let fixed = BTreeSet::from(["SIG7".to_string()]);
        let plan = escape::Plan::joint(
            &p,
            &lib,
            &routes,
            &fixed,
            &ProgressReporter::new(None, String::new()),
        )
        .unwrap();
        assert!(plan.names().contains("SIG13"));
        assert_eq!(json!(p), original);
        for small in [false, true] {
            let (probe, report) =
                crate::auto_router::diagnostics::hdi::evaluate(&p, &lib, small).unwrap();
            assert_eq!(json!(p), original);
            if !small {
                let expected = report["sites"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|v| v["pair"].is_null() && !v["depth"].is_null())
                    .map(|v| v["net"].as_str().unwrap().to_owned())
                    .filter(|n| !fixed.contains(n))
                    .collect::<BTreeSet<_>>();
                assert_eq!(plan.names(), expected);
            }
            let audit = crate::auto_router::diagnostics::hdi::audit(&probe, &lib);
            assert_eq!(audit["complete_pairs"], json!([]));
            assert_eq!(audit["endpoint_gaps"], 0);
            assert_eq!(report["required"], 10);
            assert_eq!(report["verified"], true, "{report}");
            assert_eq!(report["pairs"], json!(["PAIR"]));
            for name in ["SIG11", "SIG12"] {
                assert_eq!(
                    probe
                        .board
                        .traces
                        .iter()
                        .filter(|t| t.net_name.as_deref() == Some(name))
                        .count(),
                    2
                );
            }
            assert!(probe.board.vias.iter().all(|v| v.diameter >= 2.5 || small));
        }
    }

    #[test]
    fn ground_relief_moves_only_generated_unconstrained_copper() {
        let (mut p, mut lib) = fixture(5.);
        lib.get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads
            .retain(|a| a.pin == "12" || a.pin == "7");
        p.schematic
            .nets
            .retain(|n| n.name == "SIG12" || n.name == "SIG7");
        p.schematic
            .nets
            .iter_mut()
            .find(|n| n.name == "SIG12")
            .unwrap()
            .name = "GND".into();
        p.schematic.synchronize_top_module_from_legacy_view();
        p.board.zones.push(plane("GND"));
        let (mut routes, _, _) = collect_net_routes(&p, &lib, None);
        apply_widths(&p, &mut routes);
        let r = routes.iter().find(|r| r.name == "GND").unwrap();
        let (a, b) = (&r.anchors[0], &r.anchors[1]);
        let layers = copper_layers(10);
        p.board.vias.push(via(
            "original".into(),
            "GND",
            (a.x, a.y),
            &layers,
            0,
            1,
            ViaKind::Micro,
            ViaSpec::from_rules(&p.design_rules),
        ));
        p.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "blocker".into(),
            net_name: Some("SIG7".into()),
            layer: layers[1].clone(),
            width: 0.9,
            x1: b.x - 18.,
            x2: b.x + 18.,
            y1: b.y,
            y2: b.y,
        });
        let progress = ProgressReporter::new(None, String::new());
        let initial = p.board.traces.clone();
        let count = board_connectivity(&p, &lib).open_connections.len();
        for (nt, fixed) in [(1, BTreeSet::new()), (0, BTreeSet::from(["SIG7".into()]))] {
            relief::run(&mut p, &lib, &routes, &fixed, nt, &progress);
            assert_eq!(json!(p.board.traces), json!(initial));
            assert_eq!(p.board.vias.len(), 1);
        }
        relief::run(&mut p, &lib, &routes, &BTreeSet::new(), 0, &progress);
        assert_eq!(
            board_connectivity(&p, &lib).open_connections.len(),
            count - 1
        );
        assert_eq!(p.board.vias[0].id, "original");
        assert_eq!(reservation::gaps(&p), 0);
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
        assert!(p
            .board
            .traces
            .iter()
            .any(|t| t.x2 == b.x + 18. && t.y2 == b.y));
        assert!(p
            .board
            .traces
            .iter()
            .any(|t| t.x1 == b.x - 18. && t.y1 == b.y));
    }

    #[test]
    fn plane_goal_connects_to_filled_copper_beside_the_terminal() {
        let (mut p, mut lib) = fixture(5.);
        lib.get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads
            .retain(|a| a.pin == "12");
        p.board.zones.push(plane("SIG12"));
        let (mut routes, _, _) = collect_net_routes(&p, &lib, None);
        apply_widths(&p, &mut routes);
        let a = &routes[0].anchors[0];
        let layers = copper_layers(10);
        p.board.vias.push(via(
            "fixed".into(),
            "SIG12",
            (a.x, a.y),
            &layers,
            0,
            1,
            ViaKind::Micro,
            ViaSpec::from_rules(&p.design_rules),
        ));
        let b = &routes[0].anchors[1];
        p.board.keepouts.push(serde_json::from_value(json!({"id":"no-hole","outline":[[b.x-1.,b.y-1.],[b.x+1.,b.y-1.],[b.x+1.,b.y+1.],[b.x-1.,b.y+1.]],"layers":["front_copper"],"forbid_vias":true})).unwrap());
        assert_eq!(board_connectivity(&p, &lib).open_connections.len(), 1);
        merge::refine(
            &mut p,
            &lib,
            &routes,
            &BTreeSet::new(),
            0,
            1,
            &ProgressReporter::new(None, String::new()),
        );
        assert!(board_connectivity(&p, &lib).open_connections.is_empty());
        assert_eq!(p.board.vias[0].id, "fixed");
        assert_eq!(p.board.vias.len(), 2);
        assert!(p
            .board
            .traces
            .iter()
            .all(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1) < 20.));
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
    }

    #[test]
    fn hdi_uses_the_first_reachable_plane_and_respects_filter() {
        let (mut p, lib) = fixture(5.);
        p.board.zones.push(plane("SIG12"));
        let allowed = BTreeSet::from(["SIG12".to_owned()]);
        route(
            &mut p,
            &lib,
            Some(&allowed),
            None,
            &ProgressReporter::new(None, String::new()),
            1,
        );
        assert_eq!(p.board.vias.len(), 2);
        assert!(p.board.traces.is_empty());
        assert!(p
            .board
            .vias
            .iter()
            .all(|v| v.layer_span() == (0, 1) && v.net_name.as_deref() == Some("SIG12")));
        assert_eq!(board_connectivity(&p, &lib).open_connections.len(), 4);
    }

    #[test]
    fn reserved_reference_is_layer_scoped_and_survives_an_unfilled_pass() {
        let (mut p, mut lib) = fixture(5.);
        lib.get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads
            .retain(|a| ["7", "12", "17"].contains(&a.pin.as_str()));
        p.schematic
            .nets
            .retain(|n| ["SIG7", "SIG12", "SIG17"].contains(&n.name.as_str()));
        p.schematic.synchronize_top_module_from_legacy_view();
        p.board
            .diff_pair_constraints
            .push(core_rs::BoardDiffPairConstraint {
                id: "D".into(),
                plus_net: "SIG7".into(),
                minus_net: "SIG12".into(),
                target_impedance_ohms: 90.,
                spacing: 4.1,
                max_skew: 0.01,
                length_tolerance: 0.01,
                reference_layer: Some("In1.Cu".into()),
            });

        p.board.zones.push(plane("GND"));
        p.board.zones[0].clearance = 3.25;
        let progress = ProgressReporter::new(None, String::new());
        // An ordinary vertical connection would cut through the two
        // horizontal lanes. Restrict pair drilling at the left package.
        let mut crossing = p.clone();
        let mut parts = lib.clone();
        let mut second = parts["bga"].clone();
        second.id = "other".into();
        second.footprint_ref = Some("OTHER".into());
        crossing.board.parts[1].footprint_ref = "OTHER".into();
        crossing.schematic.components[1].footprint_ref = Some("OTHER".into());
        crossing.schematic.synchronize_top_module_from_legacy_view();
        for (model, x, y) in [
            (parts.get_mut("bga").unwrap(), 53.75, -12.),
            (&mut second, -26.25, 39.),
        ] {
            let pad = model
                .footprint_model
                .as_mut()
                .unwrap()
                .pads
                .iter_mut()
                .find(|a| a.pin == "17")
                .unwrap();
            pad.x = x;
            pad.y = y;
        }
        parts.insert("other".into(), second);
        crossing.board.keepouts.push(serde_json::from_value(json!({
            "id":"no-laser","outline":[[30.,35.],[39.,35.],[39.,48.],[30.,48.]],"layers":["front_copper"],"forbid_vias":true
        })).unwrap());
        let mut ordinary = crossing.clone();
        let base = route_once(&mut ordinary, &parts, None, None, &progress, 8, &[]);
        let joint = route(&mut crossing, &parts, None, None, &progress, 8);
        assert_eq!((base.nets_routed, joint.nets_routed), (1, 3));
        assert_eq!(joint.traces_created, crossing.board.traces.len());
        assert_eq!(joint.vias_created, crossing.board.vias.len());
        assert!(reservation::supported(&crossing, &parts, 0));
        assert_eq!(
            board_copper_drc_uncapped(&crossing, &parts).len(),
            0,
            "{:?}",
            board_copper_drc_uncapped(&crossing, &parts)
        );
        let mut filtered = p.clone();
        let only = BTreeSet::from(["SIG17".to_string()]);
        route(&mut filtered, &lib, Some(&only), None, &progress, 8);
        assert!(filtered
            .board
            .traces
            .iter()
            .all(|t| t.net_name.as_deref() == Some("SIG17")));
        let outcome = route(&mut p, &lib, None, None, &progress, 8);
        assert_eq!(outcome.nets_routed, 3);
        assert_eq!(outcome.traces_created, p.board.traces.len());
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
        assert!(reservation::supported(&p, &lib, 0));
        let layers = copper_layers(10);
        let paths = reservation::corridors(&p, &layers);
        assert!(!paths.is_empty());
        p.board.zones.clear();
        let mut m = build(&p, &lib, &[], 0.9, 0.5, &p.design_rules).unwrap();
        reservation::paint_map(&mut m, &paths);
        let t = p
            .board
            .traces
            .iter()
            .find(|t| t.net_name.as_deref() == Some("SIG7"))
            .unwrap();
        let (x, y) = ((t.x1 + t.x2) / 2., t.y1);
        let (col, row) = m.g.cell_of(x, y);
        let i = row * m.g.cols + col;
        assert_eq!(m.track[i + m.n], BLOCK);
        assert_eq!(m.barrel[i], BLOCK);
        assert_eq!(m.partial.as_ref().unwrap()[i + m.n], BLOCK);
        assert_ne!(m.track[i + 2 * m.n], BLOCK);
        assert!(reservation::obstructs(&paths, x, y - 4.7, 0, 1, 2.5));
        assert!(!reservation::obstructs(&paths, x, y, 2, 7, 3.5));
        let mut crossing = t.clone();
        crossing.net_name = Some("other".to_owned());
        crossing.layer = layers[1].clone();
        assert!(!reservation::clear(&crossing, &layers, &paths));
        crossing.layer = layers[3].clone();
        assert!(reservation::clear(&crossing, &layers, &paths));
    }

    #[test]
    fn separated_launch_rejoins_and_staggers_around_a_via_keepout() {
        let (mut p, mut lib) = fixture(5.);
        lib.get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads
            .retain(|a| a.pin == "7" || a.pin == "12");
        p.schematic
            .nets
            .retain(|n| n.name == "SIG7" || n.name == "SIG12");
        p.schematic.synchronize_top_module_from_legacy_view();
        p.board
            .diff_pair_constraints
            .push(core_rs::BoardDiffPairConstraint {
                id: "D".into(),
                plus_net: "SIG7".into(),
                minus_net: "SIG12".into(),
                target_impedance_ohms: 90.,
                spacing: 1.2,
                max_skew: 0.01,
                length_tolerance: 0.01,
                reference_layer: Some("In1.Cu".into()),
            });
        let progress = ProgressReporter::new(None, String::new());
        p.board.zones.push(plane("GND"));
        let (mut routes, _, _) = collect_net_routes(&p, &lib, None);
        apply_widths(&p, &mut routes);
        let a = &routes.iter().find(|r| r.name == "SIG7").unwrap().anchors[0];
        let (x, y) = (a.x, a.y);
        for stagger in [false, true] {
            let mut q = p.clone();
            if stagger {
                q.board.keepouts.push(
                    serde_json::from_value(json!({
                        "id":"via-only",
                        "outline":[[x-0.5,y-0.5],[x+0.5,y-0.5],[x+0.5,y+0.5],[x-0.5,y+0.5]],
                        "layers":["front_copper"],
                        "forbid_traces":false,
                        "forbid_vias":true
                    }))
                    .unwrap(),
                );
            }
            pairs::independent(
                &mut q,
                &lib,
                &routes,
                &BTreeSet::from(["SIG7".into()]),
                &progress,
            );
            assert!(q.board.traces.is_empty() && q.board.vias.is_empty());
            pairs::independent(&mut q, &lib, &routes, &BTreeSet::new(), &progress);
            assert!(
                board_connectivity(&q, &lib).open_connections.is_empty(),
                "stagger={stagger}"
            );
            assert_eq!(reservation::gaps(&q), 0);
            assert!(reservation::supported(&q, &lib, 0));
            assert!(routing_issues(&q, &lib).is_empty());
            assert_eq!(q.board.vias.len(), 8);
            if stagger {
                assert!(q.board.vias.iter().all(|v| (v.x - x).hypot(v.y - y) > 1.75));
                assert!(q
                    .board
                    .traces
                    .iter()
                    .any(|t| t.layer == "front_copper" && t.net_name.as_deref() == Some("SIG7")));
            } else {
                let inner: Vec<_> = q
                    .board
                    .traces
                    .iter()
                    .filter(|t| t.layer == "in2_copper")
                    .collect();
                let up = inner
                    .iter()
                    .find(|t| t.net_name.as_deref() == Some("SIG7"))
                    .unwrap();
                let down = inner
                    .iter()
                    .find(|t| t.net_name.as_deref() == Some("SIG12"))
                    .unwrap();
                assert!((up.y2 - up.y1) * (down.y2 - down.y1) < 0.);
                assert!(inner.iter().any(|t| t.x2 - t.x1 > 30.));
            }
        }
    }

    #[test]
    fn hdi_pair_needs_both_members_and_reference_copper() {
        let (mut p, mut lib) = fixture(5.);
        lib.get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads
            .retain(|a| a.pin == "7" || a.pin == "12");
        p.schematic
            .nets
            .retain(|n| n.name == "SIG7" || n.name == "SIG12");
        p.schematic.synchronize_top_module_from_legacy_view();
        p.board
            .diff_pair_constraints
            .push(core_rs::BoardDiffPairConstraint {
                id: "D".into(),
                plus_net: "SIG7".into(),
                minus_net: "SIG12".into(),
                target_impedance_ohms: 90.,
                spacing: 4.1,
                max_skew: 0.01,
                length_tolerance: 0.01,
                reference_layer: Some("In1.Cu".into()),
            });
        let progress = ProgressReporter::new(None, String::new());
        route(&mut p, &lib, None, None, &progress, 1);
        assert!(p.board.traces.is_empty());
        let mut split = plane("GND");
        split.outline[1][0] = 80.;
        split.outline[2][0] = 80.;
        p.board.zones.push(split);
        route(&mut p, &lib, None, None, &progress, 1);
        assert!(p.board.traces.is_empty());
        p.board.zones[0] = plane("GND");
        route(
            &mut p,
            &lib,
            Some(&BTreeSet::from(["SIG7".to_owned()])),
            None,
            &progress,
            1,
        );
        assert!(p.board.traces.is_empty());
        let mut blocked = p.clone();
        blocked.board.keepouts.push(serde_json::from_value(json!({
            "id":"surface-barrier","outline":[[70.,0.],[90.,0.],[90.,90.],[70.,90.]],"layers":["front_copper"],"forbid_traces":true
        })).unwrap());
        // The direct inner pair would hit a foreign trace. Both lanes
        // must take the same bypass and keep the original reference.
        let mut detour = blocked.clone();
        let (mut routes, _, _) = collect_net_routes(&detour, &lib, None);
        apply_widths(&detour, &mut routes);
        let middle = routes
            .iter()
            .flat_map(|r| r.anchors.iter())
            .fold((0., 0.), |(x, y), a| (x + a.x / 4., y + a.y / 4.));
        detour.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "fixed".into(),
            layer: "in2_copper".into(),
            net_name: Some("wall".into()),
            width: 0.9,
            x1: middle.0,
            y1: middle.1 - 3.,
            x2: middle.0,
            y2: middle.1 + 3.,
        });
        pairs::search(
            &mut detour,
            &lib,
            &routes,
            &BTreeSet::new(),
            &progress,
            true,
        );
        assert!(board_connectivity(&detour, &lib)
            .open_connections
            .is_empty());
        assert_eq!(detour.board.vias.len(), 8);
        assert!(reservation::supported(&detour, &lib, 1));
        assert_eq!(reservation::gaps(&detour), 0);
        assert!(board_copper_drc_uncapped(&detour, &lib).is_empty());
        for edge in [true, false] {
            let mut q = blocked.clone();
            let mut parts = lib.clone();
            let mut fp = lib["bga"].clone();
            fp.id = "target".into();
            fp.footprint_ref = Some("TARGET".into());
            q.board.parts[1].footprint_ref = "TARGET".into();
            q.schematic.components[1].footprint_ref = Some("TARGET".into());
            q.schematic.synchronize_top_module_from_legacy_view();
            q.board.diff_pair_constraints[0].spacing = 1.2;
            for pad in &mut fp.footprint_model.as_mut().unwrap().pads {
                if edge {
                    pad.x = 0.;
                    pad.y -= 0.5;
                    pad.width = 29.;
                    pad.height = 3.5;
                    pad.shape = Some("rect".into());
                    pad.round = Some(false);
                } else {
                    pad.x = if pad.pin == "7" { 18. } else { 10. };
                    pad.y = 24.;
                    pad.height = 3.25;
                    pad.width = 3.25;
                }
            }
            q.board.parts[1].y = if edge { 30. } else { 51. };
            parts.insert("target".into(), fp);
            let outcome = route(&mut q, &parts, None, None, &progress, 1);
            assert_eq!(outcome.nets_routed, 2, "edge {edge}");
            assert_eq!(q.board.vias.len(), 8);
            assert!(board_copper_drc_uncapped(&q, &parts).is_empty());
            assert!(crate::common::reference_plane::reference_plane_issues(&q, &parts).is_empty());
            if edge {
                assert_eq!(
                    q.board
                        .traces
                        .iter()
                        .filter(|t| t.layer == "front_copper")
                        .count(),
                    2
                );
                assert!(q.board.vias.iter().all(|v| v.x < 110.));
            }
        }
        let mut impossible = blocked.clone();
        impossible.board.keepouts[0].forbid_vias = true;
        impossible.board.keepouts[0].outline = vec![[0., 0.], [160., 0.], [160., 90.], [0., 90.]];
        route(&mut impossible, &lib, None, None, &progress, 1);
        assert!(impossible.board.traces.is_empty() && impossible.board.vias.is_empty());
        let mut mixed = blocked.clone();
        mixed.board.parts[1].flipped = true;
        mixed.board.parts[1].layer = "back".into();
        let result = route(&mut mixed, &lib, None, None, &progress, 1);
        assert_eq!(result.nets_routed, 2);
        for n in ["SIG7", "SIG12"] {
            let spans: Vec<_> = mixed
                .board
                .vias
                .iter()
                .filter(|v| v.net_name.as_deref() == Some(n))
                .map(|v| v.layer_span())
                .collect();
            assert_eq!(spans.len(), 5);
            assert!(spans.contains(&(2, 7)));
        }
        assert!(board_copper_drc_uncapped(&mixed, &lib).is_empty());
        let paired = route(&mut blocked, &lib, None, None, &progress, 1);
        assert_eq!(paired.nets_routed, 2);
        assert_eq!(blocked.board.vias.len(), 8);
        assert!(blocked.board.traces.iter().all(|t| t.layer == "in2_copper"));
        for n in ["SIG7", "SIG12"] {
            for span in [(0, 1), (1, 2)] {
                assert_eq!(
                    blocked
                        .board
                        .vias
                        .iter()
                        .filter(|v| v.net_name.as_deref() == Some(n) && v.layer_span() == span)
                        .count(),
                    2
                );
            }
        }
        assert!(board_copper_drc_uncapped(&blocked, &lib).is_empty());
        assert!(crate::common::reference_plane::reference_plane_issues(&blocked, &lib).is_empty());
        assert!(crate::common::drc::board_manufacturing_drc(&blocked, &lib)
            .iter()
            .any(|i| i.code == "DFM_VIA_IN_PAD_PROCESS"));
        let result = route(&mut p, &lib, None, None, &progress, 1);
        assert_eq!(result.nets_routed, 2);
        assert_eq!(p.board.traces.len(), 2);
        assert!(board_connectivity(&p, &lib).open_connections.is_empty());
        assert!(crate::common::reference_plane::reference_plane_issues(&p, &lib).is_empty());
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
        let [a, b] = [&p.board.traces[0], &p.board.traces[1]];
        assert!(((a.y1 - b.y1).abs() - a.width - 4.1).abs() < 1e-6);
    }
    #[test]
    fn hdi_surface_reroute_removes_only_generated_via_pairs() {
        let (mut p, mut lib) = fixture(5.);
        lib.get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads
            .retain(|a| a.pin == "12");
        let allowed = BTreeSet::from(["SIG12".to_owned()]);
        let (mut routes, _, _) = collect_net_routes(&p, &lib, Some(&allowed));
        routes[0].width = 0.9;
        let a = &routes[0].anchors[0];
        let b = &routes[0].anchors[1];
        let layers = copper_layers(10);
        for pad in [a, b] {
            p.board.vias.push(via(
                format!("arv-{}", pad.label),
                "SIG12",
                (pad.x, pad.y),
                &layers,
                0,
                1,
                ViaKind::Micro,
                ViaSpec::from_rules(&p.design_rules),
            ));
        }
        p.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "ar-hop".into(),
            net_name: Some("SIG12".into()),
            layer: layers[1].clone(),
            x1: a.x,
            y1: a.y,
            x2: b.x,
            y2: b.y,
            width: 0.9,
        });
        let progress = ProgressReporter::new(None, String::new());
        let fixed = BTreeSet::new();
        reduce::reduce(&mut p, &lib, &routes, &fixed, 0, 1, &progress, &[]);
        assert_eq!(p.board.vias.len(), 2);
        reduce::reduce(&mut p, &lib, &routes, &fixed, 0, 0, &progress, &[]);
        assert!(p.board.vias.is_empty());
        assert_eq!(p.board.traces[0].layer, "front_copper");
        assert!(board_connectivity(&p, &lib).open_connections.is_empty());
    }

    #[test]
    fn hdi_replaces_a_five_drill_detour_with_one_legal_barrel() {
        let (mut p, mut lib) = fixture(5.);
        lib.get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads
            .retain(|a| a.pin == "12");
        p.board.parts[1].layer = "back".into();
        p.board.parts[1].flipped = true;
        let allowed = BTreeSet::from(["SIG12".to_owned()]);
        let (mut routes, _, _) = collect_net_routes(&p, &lib, Some(&allowed));
        routes[0].width = 0.9;
        let pads = &routes[0].anchors;
        let a = pads
            .iter()
            .find(|a| a.layer == crate::common::footprint::PadLayer::Front)
            .unwrap();
        let b = pads
            .iter()
            .find(|b| b.layer == crate::common::footprint::PadLayer::Back)
            .unwrap();
        let layers = copper_layers(10);
        for (pad, lo, hi) in [(a, 0, 1), (a, 1, 2), (a, 2, 7), (b, 7, 8), (b, 8, 9)] {
            let kind = if hi - lo == 1 {
                ViaKind::Micro
            } else {
                ViaKind::Buried
            };
            p.board.vias.push(via(
                format!("arv-{lo}"),
                "SIG12",
                (pad.x, pad.y),
                &layers,
                lo,
                hi,
                kind,
                ViaSpec::from_rules(&p.design_rules),
            ));
        }
        p.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "ar-hop".into(),
            net_name: Some("SIG12".into()),
            layer: layers[7].clone(),
            x1: a.x,
            y1: a.y,
            x2: b.x,
            y2: b.y,
            width: 0.9,
        });
        assert!(board_connectivity(&p, &lib).open_connections.is_empty());
        reduce::reduce(
            &mut p,
            &lib,
            &routes,
            &BTreeSet::new(),
            0,
            0,
            &ProgressReporter::new(None, String::new()),
            &[],
        );
        assert_eq!(p.board.vias.len(), 1);
        assert!(p.board.vias[0].stack.is_none());
        assert!(board_connectivity(&p, &lib).open_connections.is_empty());
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
    }
    #[test]
    fn local_search_only_targets_blockers_on_the_escape_face() {
        let (mut p, mut lib) = fixture(5.);
        lib.get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads
            .retain(|a| ["7", "12"].contains(&a.pin.as_str()));
        let (routes, _, _) = collect_net_routes(&p, &lib, None);
        let r = routes.iter().find(|r| r.name == "SIG7").unwrap();
        let (a, b) = (&r.anchors[0], &r.anchors[1]);
        let path = [
            (a.x, a.y),
            (a.x + 2.25, a.y + 2.25),
            (b.x - 2.25, b.y + 2.25),
            (b.x, b.y),
        ];
        for (i, w) in path.windows(2).enumerate() {
            p.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: format!("ar-local-{i}"),
                net_name: Some(r.name.clone()),
                layer: "front_copper".into(),
                width: 0.9,
                x1: w[0].0,
                y1: w[0].1,
                x2: w[1].0,
                y2: w[1].1,
            });
        }
        let before = board_connectivity(&p, &lib);
        let pick =
            |p: &Project, nt| cluster::neighborhood(p, &routes, &BTreeSet::new(), nt, 0, &before);
        let (blockers, targets, _) = pick(&p, 0);
        assert_eq!(blockers, BTreeSet::from(["SIG7".to_string()]));
        assert_eq!(targets, BTreeSet::from(["SIG12".to_string()]));
        assert!(pick(&p, 3).0.is_empty());
        for t in &mut p.board.traces {
            t.layer = "back_copper".into();
        }
        assert!(pick(&p, 0).0.is_empty());
    }
    #[test]
    fn fine_search_uses_local_coordinates_when_the_full_raster_would_be_too_large() {
        let (mut p, mut lib) = fixture(5.);
        p.board.outline = Some(BoardOutline::rectangle(
            0.,
            0.,
            1000.,
            900.,
            Default::default(),
        ));
        for part in &mut p.board.parts {
            part.x += 450.;
            part.y += 350.;
        }
        lib.get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads
            .retain(|a| a.pin == "12");
        let names = BTreeSet::from(["SIG12".to_string()]);
        let (mut routes, _, _) = collect_net_routes(&p, &lib, Some(&names));
        assert_eq!(routes.len(), 1);
        routes[0].width = 0.9;
        assert!(build(&p, &lib, &routes, 0.9, 0.25, &p.design_rules).is_none());
        let gain = connect_tuned(
            &mut p,
            &lib,
            &routes,
            &BTreeSet::new(),
            0.25,
            true,
            &ProgressReporter::new(None, String::new()),
            None,
            &[],
            Some(&names),
        );
        assert_eq!(gain, 1);
        assert!(board_connectivity(&p, &lib).open_connections.is_empty());
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
        assert!(p.board.traces.iter().all(|t| t.x1 > 440. && t.y1 > 340.));
    }

    #[test]
    fn merge_recovers_an_open_route_without_overwriting_fixed_copper() {
        let (mut p, mut lib) = fixture(5.);
        lib.get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads
            .retain(|a| ["7", "12", "17"].contains(&a.pin.as_str()));
        let (routes, _, _) = collect_net_routes(&p, &lib, None);
        let trace = |n: &str, id: &str| {
            let r = routes.iter().find(|r| r.name == n).unwrap();
            let (a, b) = (&r.anchors[0], &r.anchors[1]);
            BoardTrace {
                bulge: 0.0,
                id: id.into(),
                net_name: Some(n.into()),
                layer: "front_copper".into(),
                x1: a.x,
                y1: a.y,
                x2: b.x,
                y2: b.y,
                width: 0.9,
            }
        };
        p.board.traces.push(trace("SIG7", "authored"));
        let mut donor = p.clone();
        p.board.traces.push(trace("SIG12", "ar-1"));
        donor.board.traces.push(trace("SIG17", "ar-1"));
        let progress = ProgressReporter::new(None, String::new());
        let mut locked = p.clone();
        merge::combine(
            &mut locked,
            &donor,
            &lib,
            &routes,
            &BTreeSet::from(["SIG17".into()]),
            1,
            0,
            &progress,
        );
        assert_eq!(locked.board.traces.len(), 2);
        merge::combine(
            &mut p,
            &donor,
            &lib,
            &routes,
            &BTreeSet::new(),
            1,
            0,
            &progress,
        );
        assert_eq!(p.board.traces.len(), 3);
        assert_eq!(p.board.traces[0].id, "authored");
        assert_eq!(p.board.traces[1].id, "ar-1");
        assert_ne!(p.board.traces[2].id, "ar-1");
        assert!(board_connectivity(&p, &lib).open_connections.is_empty());
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
        assert_eq!(reservation::gaps(&p), 0);
    }

    #[test]
    fn joint_search_reroutes_two_nets_and_keeps_a_locked_third() {
        let (mut p, mut lib) = fixture(5.);
        lib.get_mut("bga")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads
            .retain(|a| ["7", "12", "17"].contains(&a.pin.as_str()));
        let (mut routes, _, _) = collect_net_routes(&p, &lib, None);
        let layers = copper_layers(10);
        for r in &mut routes {
            r.width = 0.9;
            let a = &r.anchors[0];
            let b = &r.anchors[1];
            for pad in [a, b] {
                p.board.vias.push(via(
                    format!("arv-{}", pad.label),
                    &r.name,
                    (pad.x, pad.y),
                    &layers,
                    0,
                    1,
                    ViaKind::Micro,
                    ViaSpec::from_rules(&p.design_rules),
                ));
            }
            p.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: format!("ar-{}", r.name),
                net_name: Some(r.name.clone()),
                layer: layers[1].clone(),
                x1: a.x,
                y1: a.y,
                x2: b.x,
                y2: b.y,
                width: 0.9,
            });
        }
        assert_eq!(p.board.vias.len(), 6);
        let fixed = BTreeSet::from(["SIG17".to_string()]);
        cluster::retry(
            &mut p,
            &lib,
            &routes,
            &fixed,
            0,
            0,
            &ProgressReporter::new(None, String::new()),
            &[],
        );
        assert_eq!(p.board.vias.len(), 2);
        assert!(p
            .board
            .vias
            .iter()
            .all(|v| v.net_name.as_deref() == Some("SIG17")));
        assert!(board_connectivity(&p, &lib).open_connections.is_empty());
        assert!(board_copper_drc_uncapped(&p, &lib).is_empty());
    }
}
