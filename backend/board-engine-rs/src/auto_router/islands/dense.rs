//! Checkpointed routing for conventional multilayer boards with planes.
use super::*;

pub(in crate::auto_router) fn enabled(p: &Project) -> bool {
    p.board.layer_count >= 6
        && p.design_rules.hdi_steps.is_none()
        && !p.board.zones.is_empty()
        && p.board.diff_pair_constraints.is_empty()
        && p.board.power_paths.is_empty()
}

fn dq(name: &str) -> Option<(&str, usize)> {
    let name = name.trim_end_matches(']');
    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let n = name[stem.len()..].parse::<usize>().ok()?;
    let prefix = stem.trim_end_matches(['[', '_']);
    prefix
        .to_ascii_uppercase()
        .ends_with("DQ")
        .then_some((prefix, n))
}

pub(super) fn lanes(routes: &[NetRoute]) -> BTreeMap<String, usize> {
    let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for r in routes {
        if r.anchors.len() != 2 {
            continue;
        }
        if let Some((stem, n)) = dq(&r.name) {
            groups.entry((stem, n / 8)).or_default().push((n, &r.name));
        }
    }
    let mut lanes = BTreeMap::new();
    for ((_, byte), mut members) in groups {
        members.sort();
        if members.len() == 8 && members.windows(2).all(|w| w[0].0 + 1 == w[1].0) {
            for (_, name) in members {
                lanes.insert(name.clone(), byte);
            }
        }
    }
    lanes
}

// In board units (0.1 mm). These are lower bounds on the requested
// spacing. An even number of steps per pitch also hits the half-pitch.
pub(super) const FINE_CHANNEL: f64 = 0.405;
pub(super) const COARSE_CHANNEL: f64 = 0.46;

// Align a fine raster with the channels between balls of the largest
// dense package. Extend the window outward so no edge pins disappear.
pub(super) fn aligned_window(p: &Project, routes: &[NetRoute], cell: f64) -> Option<((P, P), f64)> {
    let mut packages = BTreeMap::new();
    for a in routes.iter().flat_map(|r| &r.anchors) {
        if a.pw.max(a.ph) > 5. || (a.pw - a.ph).abs() > 1e-6 {
            continue;
        }
        let Some((part, _)) = a.label.rsplit_once(':') else {
            continue;
        };
        packages.entry(part).or_insert_with(Vec::new).push(a);
    }
    let pins = packages.into_values().max_by_key(Vec::len)?;
    if pins.len() < 32 {
        return None;
    }
    let outline = board_outline_polygon(&p.board)?;
    let axis = |k: usize| {
        let mut coords: Vec<_> = pins
            .iter()
            .map(|a| if k == 0 { a.x } else { a.y })
            .collect();
        coords.sort_by(f64::total_cmp);
        coords.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        if coords.len() < 4 {
            return None;
        }
        let mut spaces = coords.windows(2).map(|t| t[1] - t[0]).collect::<Vec<_>>();
        spaces.sort_by(f64::total_cmp);
        let pitch = spaces[spaces.len() / 2];
        if !(3.5..=12.).contains(&pitch) {
            return None;
        }
        let center = coords[0] + pitch / 2.;
        let (lo, hi) = outline
            .iter()
            .map(|a| a[k])
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| {
                (l.min(x), h.max(x))
            });
        let divisions = (pitch / cell / 2.).floor().max(1.) * 2.;
        let spacing = pitch / divisions;
        Some((lo - (lo - center).rem_euclid(spacing), hi, spacing))
    };
    let (x, x1, sx) = axis(0)?;
    let (y, y1, sy) = axis(1)?;
    ((sx - sy).abs() < 1e-6).then_some((((x, y), (x1, y1)), sx))
}

pub(super) fn guide(m: &mut Map, byte: usize) {
    // Prefer surface routing or alternate internal signal layers per byte.
    let inner = 2 + byte % (m.layers.len() - 4);
    m.escape_cost.resize(m.n * m.layers.len(), 0);
    for (l, chunk) in m.escape_cost.chunks_mut(m.n).enumerate() {
        chunk.fill(if l == 0 || l == inner {
            0
        } else if l == 1 || l == m.layers.len() - 2 {
            12
        } else {
            4
        });
    }
}

pub(super) fn route(
    base: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    progress: &ProgressReporter,
) -> Option<RouteCandidate> {
    let before = board_connectivity(base, lib);
    let names = before.nets.iter().map(|n| n.net_name.clone()).collect();
    let (mut routes, _, skipped) = collect_net_routes(base, lib, Some(&names));
    if !skipped.is_empty() || routes.is_empty() {
        return None;
    }
    for r in &mut routes {
        if !nets::is_power_net(&r.name) {
            r.width =
                nets::preferred_trace_width(base, &r.name, base.design_rules.default_track_width);
        }
    }
    let mut best = base.clone();
    let mut left = before.open_connections.len();
    let mut accepted = None;
    let data = lanes(&routes);
    let other: BTreeSet<_> = routes
        .iter()
        .filter(|r| !data.contains_key(&r.name))
        .map(|r| r.name.clone())
        .collect();
    let fixed = BTreeSet::new();
    let baseline = cleanup::physical_issue_fingerprints(base, lib);
    progress.mark_started(1, left, 9 * routes.len() + data.len());
    for (index, steps) in [
        &[0.5][..],
        &[FINE_CHANNEL, 0.5][..],
        &[0.45][..],
        &[0.41][..],
        &[0.4][..],
        &[0.3][..],
        &[COARSE_CHANNEL][..],
    ]
    .into_iter()
    .enumerate()
    {
        if index == 0 && data.is_empty() {
            continue;
        }
        let skip = if index == 0 { &other } else { &fixed };
        progress.report(|s| {
            s.message = if index == 0 {
                "DDRデータ線を引き出し中…".into()
            } else {
                "信号配線を探索中…".into()
            }
        });
        if progress.is_cancelled() || left == 0 {
            break;
        }
        if index == 1 {
            for r in &mut routes {
                if !nets::is_power_net(&r.name) {
                    r.width = nets::preferred_trace_width(
                        base,
                        &r.name,
                        base.design_rules.min_track_width,
                    );
                }
            }
        }
        let mut q = best.clone();
        for &step in steps {
            if step < 0.4 {
                // A grid finer than the global allocation cap still fits a
                // local BGA window. Don't reduce explicitly specified widths.
                let preferred: BTreeSet<_> = data.keys().cloned().collect();
                let mut local_fixed = skip.clone();
                for r in &routes {
                    if r.anchors.len() != 2
                        || (r.anchors[0].x - r.anchors[1].x).hypot(r.anchors[0].y - r.anchors[1].y)
                            > 300.
                    {
                        local_fixed.insert(r.name.clone());
                    }
                }
                connect_tuned(
                    &mut q,
                    lib,
                    &routes,
                    &local_fixed,
                    step,
                    true,
                    progress,
                    None,
                    &[],
                    Some(&preferred),
                );
            } else {
                connect(&mut q, lib, &routes, skip, step, true, progress);
            }
            if progress.is_cancelled() {
                break;
            }
        }
        if progress.is_cancelled() {
            break;
        }
        progress.report(|s| {
            s.message = "電源面の接続を検証中…".into();
            s.current_net.clear();
        });
        if q.board.traces.len() == best.board.traces.len()
            && q.board.vias.len() == best.board.vias.len()
        {
            continue;
        }
        protect(&best, &mut q, lib, progress);
        if progress.is_cancelled() {
            break;
        }
        let after = board_connectivity(&q, lib);
        let issues = cleanup::physical_issue_fingerprints(&q, lib);
        let gaps = hdi::reservation::gaps(&q);
        tracing::debug!(
            remaining = after.open_connections.len(),
            gaps,
            new_issues = issues.difference(&baseline).count(),
            "dense candidate"
        );
        if after.open_connections.len() >= left || gaps > 0 || !issues.is_subset(&baseline) {
            continue;
        }
        left = after.open_connections.len();
        progress.report(|s| {
            s.routed = s.total_conns.saturating_sub(left);
            s.partial_traces = q.board.traces[base.board.traces.len()..].to_vec();
            s.partial_vias = q.board.vias[base.board.vias.len()..].to_vec();
        });
        best = q;
        accepted = Some(
            after
                .open_connections
                .into_iter()
                .map(|c| UnroutedConnection {
                    net: c.net_name,
                    from: c.from,
                    to: c.to,
                })
                .collect(),
        );
    }
    let (_, repaired) = repair(
        base,
        &mut best,
        lib,
        &routes,
        progress,
        left,
        &[Pass::Forward(0.5), Pass::Reverse(0.41)],
    );
    pack(base, best, repaired.or(accepted)?, routes.len(), progress)
}

/// Refine only generated copper beyond the caller-verified prefix. Unlike
/// initial routing this can also move generated stitching vias, so an
/// exchange must preserve all pad groups after the zones are refilled.
pub(in crate::auto_router) fn resume(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
) -> usize {
    let mut base = p.clone();
    base.board.traces.truncate(nt);
    base.board.vias.truncate(nv);
    let state = board_connectivity(p, lib);
    let names = state.nets.iter().map(|n| n.net_name.clone()).collect();
    let (routes, _, skipped) = collect_net_routes(p, lib, Some(&names));
    if !skipped.is_empty() || routes.is_empty() {
        return 0;
    }
    let mut left = state.open_connections.len();
    let mut total = 0;
    // Coarser pitches allow longer detours in the same expansion budget.
    // Continue while full batches make strict physical progress.
    let passes = [Pass::Forward(0.65), Pass::MoveVias(0.54)];
    while left > 0 && !progress.is_cancelled() {
        progress.report(|s| s.total_steps = s.step + passes.len());
        let (rounds, opens) = repair(&base, p, lib, &routes, progress, left, &passes);
        total += rounds;
        let Some(opens) = opens else {
            break;
        };
        left = opens.len();
    }
    total
}

// Keep generated vias fixed on the first pass in each direction. Only
// an explicit continuation can displace them in the generated suffix.
#[derive(Clone, Copy)]
pub(super) enum Pass {
    Forward(f64),
    Reverse(f64),
    MoveVias(f64),
}

fn repair(
    base: &Project,
    best: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    progress: &ProgressReporter,
    mut left: usize,
    passes: &[Pass],
) -> (usize, Option<Vec<UnroutedConnection>>) {
    let mut rounds = 0;
    let mut accepted = None;
    for &pass in passes {
        if left == 0 || progress.is_cancelled() {
            break;
        }
        rounds += 1;
        progress.report(|s| {
            s.step += 1;
            s.message = "混雑領域の配線を引き直し中…".into()
        });
        let mut q = best.clone();
        let groups = exchange::dense_pass(base, &mut q, lib, pass, progress);
        if groups.is_empty() {
            continue;
        }
        if groups.len() > 1 && !progress.is_cancelled() {
            progress.report(|s| s.message = format!("引き直し {} 組の接続を検証中…", groups.len()));
            q = select_exchanges(base, best, &q, lib, &groups, progress, |_| true);
        }
        if progress.is_cancelled() {
            break;
        }
        let mut after = board_connectivity(&q, lib);
        if after.open_connections.len() >= left {
            continue;
        }
        if !preserves(best, &q, lib, routes) {
            // A surviving plane does not establish trace and drill clearance.
            // Isolate offending exchanges without sacrificing unrelated gains.
            if groups.len() < 2 || progress.is_cancelled() {
                continue;
            }
            progress.report(|s| s.message = "引き直しの物理検査を分割中…".into());
            q = select_exchanges(base, best, &q, lib, &groups, progress, |candidate| {
                preserves(best, candidate, lib, routes)
            });
            after = board_connectivity(&q, lib);
            if after.open_connections.len() >= left || !preserves(best, &q, lib, routes) {
                continue;
            }
        }
        if progress.is_cancelled() {
            break;
        }
        left = after.open_connections.len();
        *best = q;
        accepted = Some(
            after
                .open_connections
                .into_iter()
                .map(|c| UnroutedConnection {
                    net: c.net_name,
                    from: c.from,
                    to: c.to,
                })
                .collect(),
        );
        progress.report(|s| {
            s.routed = s.total_conns.saturating_sub(left);
            s.partial_traces = best.board.traces[base.board.traces.len()..].to_vec();
            s.partial_vias = best.board.vias[base.board.vias.len()..].to_vec();
        });
    }
    (rounds, accepted)
}

// A plane split invalidates only the responsible transaction. All edits
// to a displaced net must be published or rejected together. The caller
// still checks every pad partition and the full physical issue set.
fn select_exchanges(
    base: &Project,
    old: &Project,
    new: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    groups: &[BTreeSet<String>],
    progress: &ProgressReporter,
    accept: impl Fn(&Project) -> bool,
) -> Project {
    let zones: BTreeSet<_> = old.board.zones.iter().map(|z| &z.net_name).collect();
    let fill = resolved_copper_regions(old, lib);
    let old_pads: Vec<_> = zones
        .into_iter()
        .map(|n| (n, pour_pad_components(old, lib, &fill, n).pads))
        .collect();
    let mut result = old.clone();
    let mut stack = vec![groups];
    while let Some(batch) = stack.pop() {
        if progress.is_cancelled() {
            break;
        }
        let names: BTreeSet<_> = batch.iter().flatten().collect();
        let affected = |n: &Option<String>| n.as_ref().is_some_and(|s| names.contains(s));
        let mut candidate = result.clone();
        let nt = base.board.traces.len();
        let nv = base.board.vias.len();
        candidate.board.traces.truncate(nt);
        candidate.board.vias.truncate(nv);
        candidate.board.traces.extend(
            result.board.traces[nt..]
                .iter()
                .filter(|t| !affected(&t.net_name))
                .cloned(),
        );
        candidate.board.vias.extend(
            result.board.vias[nv..]
                .iter()
                .filter(|v| !affected(&v.net_name))
                .cloned(),
        );
        candidate.board.traces.extend(
            new.board.traces[nt..]
                .iter()
                .filter(|t| affected(&t.net_name))
                .cloned(),
        );
        candidate.board.vias.extend(
            new.board.vias[nv..]
                .iter()
                .filter(|v| affected(&v.net_name))
                .cloned(),
        );
        let regions = crate::common::pour_geometry::trial_regions(&candidate, lib);
        if old_pads.iter().all(|(n, pads)| {
            bridge::preserves_groups(
                pads,
                &pour_pad_components(&candidate, lib, &regions, n).pads,
            )
        }) && accept(&candidate)
        {
            result = candidate;
        } else if batch.len() > 1 {
            let (a, b) = batch.split_at(batch.len() / 2);
            stack.push(b);
            stack.push(a);
        }
    }
    result
}

// Prefer legal interstitial sites near each ball. The raster still applies
// the selected via's full annular, hole, track and pad clearances.
fn ball_pitch(a: &RouteAnchor, routes: &[NetRoute]) -> Option<[f64; 2]> {
    let (part, _) = a.label.rsplit_once(':')?;
    let nearby = routes
        .iter()
        .flat_map(|r| &r.anchors)
        .filter(|b| b.label.rsplit_once(':').is_some_and(|(n, _)| n == part));
    let mut pitch = [f64::INFINITY; 2];
    for b in nearby {
        let dx = (a.x - b.x).abs();
        let dy = (a.y - b.y).abs();
        if dx < 1e-6 && dy > 1e-6 {
            pitch[1] = pitch[1].min(dy);
        }
        if dy < 1e-6 && dx > 1e-6 {
            pitch[0] = pitch[0].min(dx);
        }
    }
    if pitch[0].max(pitch[1]) > 12. {
        return None;
    }
    Some(pitch)
}

// Use only the project's permitted sizes. Explicit class and per-net
// dimensions always take precedence over a smaller free-standing via.
pub(super) fn launch_spec(p: &Project, r: &NetRoute, routes: &[NetRoute]) -> ViaSpec {
    let dr = &p.design_rules;
    let setting = p.board.net_settings.iter().find(|s| s.net_name == r.name);
    let dia = setting
        .and_then(|s| s.via_diameter)
        .or_else(|| dr.net_class_value(Some(&r.name), |c| c.via_diameter));
    let drill = setting
        .and_then(|s| s.via_drill)
        .or_else(|| dr.net_class_value(Some(&r.name), |c| c.via_drill));
    let mut spec = dr.clone();
    if dia.is_some() || drill.is_some() {
        spec.default_via_diameter = dia.unwrap_or(dr.default_via_diameter);
        spec.default_via_drill = drill.unwrap_or(dr.default_via_drill);
        return ViaSpec::from_rules(&spec);
    }
    let limit = r
        .anchors
        .iter()
        .filter_map(|a| {
            let [x, y] = ball_pitch(a, routes)?;
            Some(x.hypot(y) - a.pw.max(a.ph) - 2. * dr.min_via_pad_clearance)
        })
        .fold(f64::INFINITY, f64::min);
    if dr.default_via_diameter > limit
        && dr.min_via_diameter <= limit
        && dr.via_size_rules.is_empty()
    {
        spec.default_via_diameter = dr.min_via_diameter;
        spec.default_via_drill = dr.min_via_drill;
        if spec.validate().is_err() {
            return ViaSpec::from_rules(dr);
        }
    }
    ViaSpec::from_rules(&spec)
}

pub(super) fn launches(m: &mut Map, r: &NetRoute, routes: &[NetRoute]) {
    for a in &r.anchors {
        let Some(pitch) = ball_pitch(a, routes) else {
            continue;
        };
        let clearance = m.rules.min_via_pad_clearance + (m.via.diameter + a.pw.max(a.ph)) / 2.;
        if pitch[0].hypot(pitch[1]) / 2. + 1e-6 < clearance {
            continue;
        }
        for dx in [-0.5, 0.5] {
            for dy in [-0.5, 0.5] {
                m.launch.push((a.x + pitch[0] * dx, a.y + pitch[1] * dy));
            }
        }
    }
}
pub(super) fn via_bias(sites: &[P], p: P) -> u32 {
    if sites.is_empty() {
        return 0;
    }
    sites
        .iter()
        .map(|&(x, y)| ((x - p.0).powi(2) + (y - p.1).powi(2)) * 35.)
        .fold(160., f64::min) as u32
}

// Cleanup can shorten a branch or split a refilled plane, even with the
// same number of opens. Recheck the actual pad partitions on the saved
// board before replacing the checkpoint.
fn preserves(
    p: &Project,
    q: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
) -> bool {
    let mut ids = BTreeSet::new();
    if !q
        .board
        .traces
        .iter()
        .map(|t| &t.id)
        .chain(q.board.vias.iter().map(|v| &v.id))
        .all(|id| ids.insert(id))
    {
        return false;
    }
    if hdi::reservation::gaps(q) > 0
        || !cleanup::physical_issue_fingerprints(q, lib)
            .is_subset(&cleanup::physical_issue_fingerprints(p, lib))
    {
        return false;
    }
    let old = resolved_copper_regions(p, lib);
    let new = resolved_copper_regions(q, lib);
    let mut names: BTreeSet<_> = routes.iter().map(|r| &r.name).collect();
    names.extend(p.board.zones.iter().map(|z| &z.net_name));
    names.into_iter().all(|n| {
        bridge::preserves_groups(
            &pour_pad_components(p, lib, &old, n).pads,
            &pour_pad_components(q, lib, &new, n).pads,
        )
    })
}

/// Revert whole nets, including their vias, when cleanup leaves offset
/// free ends. A final board-wide check catches any newly exposed collision.
fn restore_joints(old: &Project, new: &mut Project, nt: usize, nv: usize) {
    if hdi::reservation::gaps(new) == 0 {
        return;
    }
    let mut traces: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for t in &new.board.traces {
        if let Some(n) = &t.net_name {
            traces.entry(n).or_default().push(t);
        }
    }
    let bad: BTreeSet<_> = traces
        .into_iter()
        .filter(|(_, ts)| hdi::reservation::trace_gaps(ts.iter().copied()) > 0)
        .map(|(n, _)| n.clone())
        .collect();
    let replace = |name: &Option<String>| name.as_ref().is_some_and(|n| bad.contains(n));
    let mut keep = nt;
    new.board.traces.retain(|t| {
        if keep > 0 {
            keep -= 1;
            true
        } else {
            !replace(&t.net_name)
        }
    });
    new.board.traces.extend(
        old.board.traces[nt..]
            .iter()
            .filter(|t| replace(&t.net_name))
            .cloned(),
    );
    let mut keep = nv;
    new.board.vias.retain(|v| {
        if keep > 0 {
            keep -= 1;
            true
        } else {
            !replace(&v.net_name)
        }
    });
    new.board.vias.extend(
        old.board.vias[nv..]
            .iter()
            .filter(|v| replace(&v.net_name))
            .cloned(),
    );
}

pub(in crate::auto_router) fn finalize(
    checkpoint: &Project,
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
) {
    if p.board.traces.len() < nt || p.board.vias.len() < nv || progress.is_cancelled() {
        *p = checkpoint.clone();
        return;
    }
    restore_joints(checkpoint, p, nt, nv);
    if progress.is_cancelled()
        || hdi::jogs(p) > hdi::jogs(checkpoint)
        || !preserves(checkpoint, p, lib, routes)
    {
        *p = checkpoint.clone();
    }
    if progress.is_cancelled() {
        return;
    }
    // Match within a complete byte only. Never retune a pre-existing track,
    // or add a detour to an open data line.
    let lanes = lanes(routes);
    if lanes.is_empty() {
        return;
    }
    let state = board_connectivity(p, lib);
    let mut bytes = BTreeMap::new();
    for name in lanes.keys() {
        let (stem, num) = dq(name).unwrap();
        bytes
            .entry((stem, num / 8))
            .or_insert_with(Vec::new)
            .push(name.clone());
    }
    let mut tuned = p.clone();
    let mut changed = false;
    let layers = p.board.layer_count;
    for group in bytes.into_values() {
        if progress.is_cancelled() {
            return;
        }
        if group.iter().any(|name| {
            !state.nets.iter().any(|n| {
                n.net_name == *name && n.required_segments == 1 && n.connected_segments == 1
            }) || p.board.traces[..nt]
                .iter()
                .any(|t| t.net_name.as_ref() == Some(name))
        }) {
            continue;
        }
        let spread = |q: &Project| {
            net_group_target(q, &group)
                - group
                    .iter()
                    .map(|n| net_total_length(q, n))
                    .fold(f64::INFINITY, f64::min)
        };
        if spread(&tuned) <= 10. {
            continue;
        }
        let error = |q: &Project| {
            group
                .iter()
                .map(|n| net_group_target(q, &group) - net_total_length(q, n))
                .sum::<f64>()
        };
        let mut q = tuned.clone();
        balance(&mut q, lib, &group);
        if error(&q) >= error(&tuned) - 1e-6 {
            q = tuned.clone();
            match_lengths(&mut q, lib, &group, None, 10., layers);
        }
        if spread(&q) <= spread(&tuned) + 1e-6
            && error(&q) + 1e-6 < error(&tuned)
            && hdi::jogs(&q) <= hdi::jogs(&tuned)
            && hdi::reservation::gaps(&q) == 0
        {
            changed = true;
            tuned = q;
        }
    }
    if changed && !progress.is_cancelled() && preserves(p, &tuned, lib, routes) {
        *p = tuned;
    }
}

// A single offset with two 45-degree shoulders works on diagonal runs too.
// Keep the terminal directions intact, with all new runs longer than the
// short-zigzag threshold. The resulting batch still needs a physical check.
fn offset(a: P, b: P, extra: f64, side: f64) -> Option<[P; 6]> {
    let len = (a.0 - b.0).hypot(a.1 - b.1);
    let lead = 10.1;
    let h = (extra / (2. * (std::f64::consts::SQRT_2 - 1.))).min((len - 3. * lead) / 2.);
    if h < lead / std::f64::consts::SQRT_2 {
        return None;
    }
    let (x, y) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
    let pt = |s: f64, d: f64| (a.0 + s * x - side * d * y, a.1 + s * y + side * d * x);
    Some([
        a,
        pt(lead, 0.),
        pt(lead + h, h),
        pt(len - lead - h, h),
        pt(len - lead, 0.),
        b,
    ])
}
fn balance(p: &mut Project, lib: &HashMap<String, ComponentFootprint>, group: &[String]) {
    let target = net_group_target(p, group);
    let pads = crate::common::footprint::resolve_board_pads(p, lib);
    let graphics = crate::common::copper_graphics::resolved(p, lib);
    let outline = board_outline_polygon(&p.board);
    for name in group {
        let extra = target - net_total_length(p, name);
        if extra <= 10. {
            continue;
        }
        'runs: for i in 0..p.board.traces.len() {
            let t = &p.board.traces[i];
            if t.net_name.as_ref() != Some(name) || !t.id.starts_with("ar-") {
                continue;
            }
            for side in [-1., 1.] {
                let Some(path) = offset((t.x1, t.y1), (t.x2, t.y2), extra, side) else {
                    continue;
                };
                if !path.windows(2).all(|w| {
                    cleanup::segment_clears_board(
                        p,
                        &pads,
                        &p.board.traces,
                        &graphics,
                        outline.as_ref(),
                        &t.layer,
                        Some(name),
                        t.width,
                        w[0],
                        w[1],
                        &|_| false,
                    )
                }) {
                    continue;
                }
                // A self-contact would invalidate the measured electrical length.
                if path[1..5].windows(2).any(|w| {
                    p.board.traces.iter().any(|u| {
                        u.net_name == t.net_name
                            && u.layer == t.layer
                            && u.id != t.id
                            && segment_segment_distance(w[0], w[1], (u.x1, u.y1), (u.x2, u.y2))
                                <= (u.width + t.width) / 2.
                    }) || p.board.vias.iter().any(|v| {
                        v.net_name == t.net_name
                            && point_segment_distance(v.x, v.y, w[0].0, w[0].1, w[1].0, w[1].1)
                                <= (v.diameter + t.width) / 2.
                    })
                }) {
                    continue;
                }
                let old = t.clone();
                let ts = path.windows(2).enumerate().map(|(j, w)| BoardTrace {
                    bulge: 0.0,
                    id: format!("{}-match-{j}", old.id),
                    x1: w[0].0,
                    y1: w[0].1,
                    x2: w[1].0,
                    y2: w[1].1,
                    ..old.clone()
                });
                p.board.traces.splice(i..=i, ts);
                break 'runs;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn anchor(label: &str, x: f64, y: f64) -> RouteAnchor {
        RouteAnchor {
            label: label.to_owned(),
            x,
            y,
            ex: x,
            ey: y,
            pw: 3.,
            ph: 3.,
            layer: crate::common::footprint::PadLayer::Front,
        }
    }
    #[test]
    fn diagonal_tuning_preserves_endpoints_and_avoids_short_legs() {
        let p = offset((0., 0.), (60., 60.), 12., -1.).unwrap();
        assert_eq!(p[0], (0., 0.));
        assert_eq!(p[5], (60., 60.));
        let length: f64 = p
            .windows(2)
            .map(|w| {
                let l = (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1);
                assert!(l > 10.);
                l
            })
            .sum();
        assert!((length - 60f64.hypot(60.) - 12.).abs() < 1e-6);
        assert!(offset((0., 0.), (24., 0.), 50., 1.).is_none());
    }
    #[test]
    fn complete_byte_only_within_one_bus() {
        let mut routes: Vec<_> = (8..16)
            .map(|i| NetRoute {
                name: format!("/CPU/DDR_DQ[{i}]"),
                width: 1.27,
                anchors: vec![anchor("U:1", 0., 0.), anchor("V:2", 50., 0.)],
            })
            .collect();
        assert_eq!(
            lanes(&routes).values().copied().collect::<Vec<_>>(),
            vec![1; 8]
        );
        routes[1].name = "/OTHER/DDR_DQ[9]".into();
        assert!(lanes(&routes).is_empty());
        assert_eq!(dq("/S0SDQ22"), Some(("/S0SDQ", 22)));
        assert_eq!(dq("/S0SDQS0"), None);
        assert_eq!(dq("/S0SDQM0"), None);
    }

    #[test]
    fn interstitial_via_is_preferred_but_not_required() {
        let sites = [(3.25, 3.25), (-3.25, -3.25)];
        assert_eq!(via_bias(&sites, (3.25, 3.25)), 0);
        assert!(via_bias(&sites, (1., 1.)) > 0);
        assert_eq!(via_bias(&[], (11., 9.)), 0);
    }

    #[test]
    fn cancelled_finish_restores_verified_copper() {
        let mut p = Project::default();
        let saved = p.clone();
        p.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "ar-extra".into(),
            layer: "front_copper".into(),
            width: 1.27,
            net_name: Some("A".into()),
            x1: 1.,
            y1: 0.,
            x2: 10.,
            y2: 0.,
        });
        let reporter = ProgressReporter::new(None, String::new()).with_cancel(std::sync::Arc::new(
            std::sync::atomic::AtomicBool::new(true),
        ));
        finalize(&saved, &mut p, &HashMap::new(), &[], 0, 0, &reporter);
        assert!(p.board.traces.is_empty());
    }

    #[test]
    fn tighter_launch_needs_valid_pad_pitch() {
        let mut p = Project::default();
        let dr = &mut p.design_rules;
        dr.default_via_diameter = 4.5;
        dr.default_via_drill = 3.;
        dr.min_via_diameter = 3.27;
        dr.min_via_drill = 2.;
        dr.min_via_pad_clearance = 1.0668;
        let mut r = NetRoute {
            name: "A".into(),
            width: 1.27,
            anchors: vec![anchor("U:1", 0., 0.), anchor("U:2", 6.5, 0.)],
        };
        assert_eq!(launch_spec(&p, &r, std::slice::from_ref(&r)).diameter, 4.5);
        r.anchors.push(anchor("U:3", 0., 6.5));
        assert_eq!(launch_spec(&p, &r, std::slice::from_ref(&r)).diameter, 3.27);
    }

    #[test]
    fn restore_only_displaced_net() {
        let mut old = Project::default();
        let t = BoardTrace {
            bulge: 0.0,
            id: "ar-1".into(),
            layer: "front_copper".into(),
            net_name: Some("A".into()),
            x1: 0.,
            y1: 0.,
            x2: 10.,
            y2: 0.,
            width: 1.27,
        };
        old.board.traces = vec![
            t.clone(),
            BoardTrace {
                id: "ar-2".into(),
                x1: 10.,
                x2: 20.,
                y2: 10.,
                ..t.clone()
            },
        ];
        let mut new = old.clone();
        new.board.traces[1].x1 += 0.2;
        new.board.traces[1].y1 += 0.2;
        new.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "ar-3".into(),
            net_name: Some("B".into()),
            y1: 50.,
            y2: 50.,
            ..t
        });
        assert!(hdi::reservation::gaps(&new) > 0);
        restore_joints(&old, &mut new, 0, 0);
        assert_eq!(new.board.traces.len(), 3);
        assert_eq!(hdi::reservation::gaps(&new), 0);
    }

    #[test]
    fn split_plane_rejects_displaced_pair_but_keeps_independent_move() {
        use core_rs::{BoardOutline, BoardPart, BoardZone, Component, Net};
        use serde_json::json;
        let mut base = Project::new("plane");
        base.board.layer_count = 6;
        base.board.outline = Some(BoardOutline::rectangle(
            0.,
            0.,
            160.,
            90.,
            Default::default(),
        ));
        base.board.zones.push(BoardZone {
            id: "plane".into(),
            layer: "front_copper".into(),
            net_name: "GND".into(),
            outline: vec![[0., 0.], [160., 0.], [160., 90.], [0., 90.]],
            clearance: 2.,
            edge_clearance: 2.,
            thermal_relief: false,
            spoke_width: 2.5,
        });
        let fp=ComponentFootprint{id:"pad".into(),footprint_ref:Some("PAD".into()),footprint_model:Some(serde_json::from_value(json!({
            "width":10.,"height":10.,"body":{"x":0.,"y":0.,"width":10.,"height":10.},
            "pads":[{"pin":"1","x":5.,"y":5.,"width":4.,"height":4.,"round":true,"shape":"circle"}]
        })).unwrap()),..Default::default()};
        let lib = HashMap::from([("pad".into(), fp)]);
        for (id, x) in [("U1", 20.), ("U2", 110.)] {
            base.schematic.components.push(Component {
                id: id.into(),
                refdes: id.into(),
                value: "PAD".into(),
                symbol_ref: None,
                footprint_ref: Some("PAD".into()),
            });
            base.board.parts.push(BoardPart {
                id: id.into(),
                component_id: id.into(),
                refdes: id.into(),
                component_path: None,
                source_key: None,
                footprint_ref: "PAD".into(),
                x,
                y: 30.,
                layer: "front".into(),
                flipped: false,
                rotation: 0.,
                lock: None,
            });
        }
        base.schematic.nets.push(Net {
            name: "GND".into(),
            pins: vec!["U1:1".into(), "U2:1".into()],
        });
        base.schematic.synchronize_top_module_from_legacy_view();
        let wire = |id: &str, n: &str, x: f64, y: f64| BoardTrace {
            bulge: 0.0,
            id: id.into(),
            net_name: Some(n.into()),
            layer: "front_copper".into(),
            width: 1.27,
            x1: x,
            x2: x,
            y1: 2.,
            y2: y,
        };
        base.board.traces.push(wire("fixed", "C", 15., 10.));
        let mut old = base.clone();
        old.board.traces.push(wire("prior", "B", 45., 15.));
        let mut new = base.clone();
        new.board.traces.extend([
            wire("split", "A", 75., 88.),
            wire("move", "B", 50., 15.),
            wire("independent", "C", 120., 15.),
        ]);
        assert!(board_connectivity(&old, &lib).open_connections.is_empty());
        assert_eq!(board_connectivity(&new, &lib).open_connections.len(), 1);
        let groups = [
            BTreeSet::from(["A".into(), "B".into()]),
            BTreeSet::from(["C".into()]),
        ];
        let result = select_exchanges(
            &base,
            &old,
            &new,
            &lib,
            &groups,
            &ProgressReporter::new(None, String::new()),
            |_| true,
        );
        assert_eq!(
            result
                .board
                .traces
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            ["fixed", "prior", "independent"]
        );
        assert!(board_connectivity(&result, &lib)
            .open_connections
            .is_empty());
    }
    #[test]
    fn aligned_grid_hits_every_channel_without_shrinking_the_board() {
        let mut p = Project::new("grid");
        p.board.outline = Some(core_rs::BoardOutline::rectangle(
            0.,
            0.,
            160.,
            90.,
            Default::default(),
        ));
        let routes: Vec<_> = (0..49)
            .map(|i| NetRoute {
                name: format!("D{i}"),
                width: 1.066,
                anchors: vec![anchor(
                    &format!("U:{i}"),
                    17.15 + 6.5 * (i % 7) as f64,
                    13.45 + 6.5 * (i / 7) as f64,
                )],
            })
            .collect();
        let (((x0, y0), (x1, y1)), step) = aligned_window(&p, &routes, 0.405).unwrap();
        assert!(x0 <= 0. && y0 <= 0. && x1 >= 160. && y1 >= 90.);
        let grid = RouteGrid::new(x0, y0, x1, y1, step);
        for a in routes.iter().flat_map(|r| &r.anchors) {
            let (x, y) = (a.x + 3.25, a.y + 3.25);
            let (col, row) = grid.cell_of(x, y);
            let (gx, gy) = grid.center(col, row);
            assert!((gx - x).hypot(gy - y) < 1e-8);
        }
    }

    #[test]
    fn physical_gate_rejects_a_short_without_rolling_back_a_clear_net() {
        let mut fixed = Project::new("crossing");
        fixed.board.outline = Some(core_rs::BoardOutline::rectangle(
            0.,
            0.,
            160.,
            90.,
            Default::default(),
        ));
        let line = BoardTrace {
            bulge: 0.0,
            id: "fixed".into(),
            net_name: Some("A".into()),
            layer: "front_copper".into(),
            width: 2.,
            x1: 10.,
            y1: 25.,
            x2: 50.,
            y2: 25.,
        };
        fixed.board.traces.push(line.clone());
        let mut edits = fixed.clone();
        for (n, x) in [("B", 30.), ("C", 70.)] {
            edits.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: format!("ar-{n}"),
                net_name: Some(n.into()),
                x1: x,
                x2: x,
                y1: 10.,
                y2: 40.,
                ..line.clone()
            });
        }
        let lib = HashMap::new();
        assert!(!preserves(&fixed, &edits, &lib, &[]));
        let groups = [BTreeSet::from(["B".into()]), BTreeSet::from(["C".into()])];
        let result = select_exchanges(
            &fixed,
            &fixed,
            &edits,
            &lib,
            &groups,
            &ProgressReporter::new(None, String::new()),
            |q| preserves(&fixed, q, &lib, &[]),
        );
        assert_eq!(result.board.traces.len(), 2);
        assert_eq!(result.board.traces[1].id, "ar-C");
        assert!(preserves(&fixed, &result, &lib, &[]));
    }
}
