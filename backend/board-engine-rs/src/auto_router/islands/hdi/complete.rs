//! Final HDI pass. Make a private reservation, reconnect the displaced
//! nets, then validate all original pad partitions against the new pours.
use super::*;
mod launch;
mod trim;
use crate::auto_router::diagnostics::hdi::RecoveryStage;

#[derive(Clone, Copy, PartialEq)]
enum Exchange {
    Tracks,
    InternalVias,
    // Use both build-up layers for fine pitch balls and only one for larger lands.
    SplitDepth,
    WideWindow,
    Reverse,
    ReverseSplit,
    Restore,
}
impl Exchange {
    fn split(self) -> bool {
        matches!(self, Self::SplitDepth | Self::ReverseSplit)
    }
    fn reverse(self) -> bool {
        matches!(self, Self::Reverse | Self::ReverseSplit | Self::Restore)
    }
    fn moves_vias(self) -> bool {
        matches!(
            self,
            Self::InternalVias | Self::WideWindow | Self::Reverse | Self::Restore
        )
    }
}

// Leave headroom under the global raster size limit. A fixed fine step
// would discard long connector-to-BGA windows before the search starts.
fn retry_step(lo: P, hi: P, layers: usize, depth: usize) -> f64 {
    let area = (hi.0 - lo.0) * (hi.1 - lo.1);
    ((area * layers as f64 / 21_000_000.).sqrt() + 0.005).max(if depth == 2 { 0.2 } else { 0.33 })
}

fn in_window(
    v: &BoardVia,
    ends: &[(f64, f64, bool)],
    depth: usize,
    layers: usize,
    gap: f64,
) -> bool {
    let (lo, hi) = v.layer_span();
    if lo == 0 || hi >= layers - 1 {
        return false;
    }
    ends.iter().any(|&(x, y, back)| {
        let reach = if back { layers - 1 - hi } else { lo };
        reach <= depth && (v.x - x).hypot(v.y - y) < (v.max_diameter() + 2.5) / 2. + gap - 1e-6
    })
}

type Lib = HashMap<String, ComponentFootprint>;

struct Search<'a> {
    lib: &'a Lib,
    routes: &'a [NetRoute],
    fixed: &'a BTreeSet<String>,
    nt: usize,
    nv: usize,
    progress: &'a ProgressReporter,
}
impl Search<'_> {
    fn valid(&self, p: &Project, q: &Project, names: &BTreeSet<String>) -> bool {
        if self.progress.is_cancelled() || reservation::gaps(q) > reservation::gaps(p) {
            return false;
        }
        let old = board_connectivity(p, self.lib);
        let new = board_connectivity(q, self.lib);
        let gain = old
            .open_connections
            .len()
            .saturating_sub(new.open_connections.len());
        // Bound the extra stack and turn cost per actual new connection.
        if gain == 0
            || q.board.vias.len() > p.board.vias.len() + 10 * gain
            || cluster::jogs(q) > cluster::jogs(p) + 8 * gain
        {
            return false;
        }
        let a = resolved_copper_regions(p, self.lib);
        let b = resolved_copper_regions(q, self.lib);
        names.iter().all(|n| {
            bridge::preserves_groups(
                &pour_pad_components(p, self.lib, &a, n).pads,
                &pour_pad_components(q, self.lib, &b, n).pads,
            )
        }) && preserves_planes(p, q, self.lib)
            && routing_issues(q, self.lib).is_subset(&routing_issues(p, self.lib))
            && reservation::supported(q, self.lib, 0)
    }
    fn join(
        &self,
        p: &mut Project,
        r: &NetRoute,
        cell: f64,
        depth: usize,
        mode: Exchange,
        window: (P, P),
    ) -> bool {
        let n = &r.name;
        let names = BTreeSet::from([n.clone()]);
        let corridors = reservation::corridors(p, &copper_layers(p.board.layer_count));
        let (nt, nv) = (p.board.traces.len(), p.board.vias.len());
        let mut trial = p.clone();
        for index in 0..=usize::from(mode.split()) {
            let pins = r
                .anchors
                .iter()
                .filter(|a| {
                    (!mode.split() || usize::from(a.pw.min(a.ph) <= 2.5 + 1e-6) == index)
                        && a.x >= window.0 .0
                        && a.x <= window.1 .0
                        && a.y >= window.0 .1
                        && a.y <= window.1 .1
                })
                .map(|a| a.label.as_str())
                .collect();
            fanout_depth(
                &mut trial,
                self.lib,
                &names,
                &pins,
                3,
                self.progress,
                &corridors,
                Some(if index == 0 { depth } else { 2 }),
            );
        }
        let end = trial.board.vias.len();
        let regions = resolved_copper_regions(&trial, self.lib);
        let roots = pour_pad_components(&trial, self.lib, &regions, n);
        let Some(mut m) = raster(
            &trial,
            self.lib,
            std::slice::from_ref(r),
            r.width,
            cell,
            &p.design_rules,
            None,
            Some(window),
            true,
        ) else {
            return false;
        };
        reservation::paint_map(&mut m, &corridors);
        m.prefer_smooth = true;
        m.tuning = Some(exchange::Tuning::economical());
        let mut groups = endpoints(&m, &trial, self.lib, n, 1, &roots);
        groups.sort_by_key(|g| Reverse(g.len()));
        while groups.len() > 1 && !self.progress.is_cancelled() {
            // A bounded weighted search can exhaust its node budget from the
            // smaller island. Try the opposite direction on the final pass.
            let start = if mode.reverse() && groups.len() == 2 {
                groups.remove(0)
            } else {
                groups.pop().unwrap()
            };
            let Some((_, path)) = m.search(
                1,
                &start,
                &groups,
                if mode.reverse() { 1_800_000 } else { 850_000 },
            ) else {
                continue;
            };
            let Some((ts, vs)) = emit(&m, &path, n, r.width, &mut |s| s.to_owned()) else {
                continue;
            };
            let mut q = trial.clone();
            q.board.traces.extend(ts);
            q.board.vias.extend(vs);
            cluster::fresh_ids(p, &mut q, nt, nv, "finish");
            let fill = resolved_copper_regions(&q, self.lib);
            prune(&mut q, nv, end, &fill);
            merge::finish(&mut q, self.lib, nt, self.progress);
            if !preserves_planes(p, &q, self.lib) {
                merge::ground(&mut q, self.lib, self.routes, self.fixed, nt, self.progress);
            }
            if self.valid(p, &q, &names) {
                *p = q;
                return true;
            }
        }
        false
    }
    // Clear a window on both mounting faces and the two build-up foils.
    // The first attempt only disturbs segments that cross a planned laser.
    fn release(&self, p: &mut Project, rad: f64, depth: usize, mode: Exchange) {
        let layers = copper_layers(p.board.layer_count);
        let state = board_connectivity(p, self.lib);
        for r in self.routes {
            if self.progress.is_cancelled() {
                return;
            }
            let n = &r.name;
            if !bridge::unconstrained(p, n, self.fixed)
                || !state.open_connections.iter().any(|c| &c.net_name == n)
            {
                continue;
            }
            if (mode == Exchange::SplitDepth && r.width <= p.design_rules.default_track_width)
                || (mode.reverse()
                    && mode != Exchange::Restore
                    && r.width > p.design_rules.default_track_width)
                || (matches!(mode, Exchange::WideWindow | Exchange::Restore)
                    && r.width <= p.design_rules.default_track_width)
            {
                continue;
            }
            let groups = pour_pad_components(p, self.lib, &resolved_copper_regions(p, self.lib), n);
            if groups.pads.len() != r.anchors.len() {
                continue;
            }
            let mut ends = vec![];
            for (i, a) in r.anchors.iter().enumerate() {
                if a.pw.max(a.ph) > 8. || a.layer == crate::common::footprint::PadLayer::Both {
                    continue;
                }
                if groups
                    .pads
                    .iter()
                    .filter(|&&root| root == groups.pads[i])
                    .count()
                    > 3
                {
                    continue;
                }
                let side = a.layer == crate::common::footprint::PadLayer::Back;
                ends.push((a.x, a.y, side));
            }
            if ends.is_empty() {
                continue;
            }
            let batches = if r.anchors.len() == 2 {
                vec![ends]
            } else {
                ends.into_iter().map(|a| vec![a]).collect()
            };
            for batch in batches {
                if self.progress.is_cancelled() {
                    return;
                }
                let mut affected = BTreeSet::new();
                let mut removed = vec![];
                let mut holes = vec![];
                let mut q = p.clone();
                let mut idx = 0;
                if mode.moves_vias() {
                    q.board.vias.retain(|v| {
                        idx += 1;
                        if idx <= self.nv
                            || !in_window(
                                v,
                                &batch,
                                depth,
                                layers.len(),
                                p.design_rules.min_via_clearance
                                    + match mode {
                                        Exchange::WideWindow => rad * 0.45,
                                        Exchange::Reverse => 0.1,
                                        Exchange::Restore => rad * 0.3,
                                        _ => 0.,
                                    },
                            )
                        {
                            return true;
                        }
                        let Some(name) = v.net_name.as_ref() else {
                            return true;
                        };
                        if name == n
                            || !bridge::unconstrained(p, name, self.fixed)
                            || !self.routes.iter().any(|r| &r.name == name)
                        {
                            return true;
                        }
                        if mode == Exchange::Restore {
                            holes.push(v.clone());
                        }
                        affected.insert(name.clone());
                        false
                    });
                    if mode == Exchange::InternalVias && affected.is_empty() {
                        continue;
                    }
                    idx = 0;
                }
                q.board.traces.retain(|t| {
                    idx += 1;
                    if idx <= self.nt {
                        return true;
                    }
                    let Some(net) = t.net_name.as_ref() else {
                        return true;
                    };
                    if net == n
                        || !bridge::unconstrained(p, net, self.fixed)
                        || !self.routes.iter().any(|r| &r.name == net)
                    {
                        return true;
                    }
                    let dist = rad + t.width / 2. + p.design_rules.via_trace_gap(2.5, 1.);
                    if batch.iter().any(|&(x, y, back)| {
                        let depth = if mode.split() { 2 } else { depth };
                        let span = if back {
                            &layers[layers.len() - 1 - depth..]
                        } else {
                            &layers[..=depth]
                        };
                        span.contains(&t.layer)
                            && point_segment_distance(x, y, t.x1, t.y1, t.x2, t.y2) < dist - 1e-6
                    }) {
                        affected.insert(net.clone());
                        removed.push(t.clone());
                        return false;
                    }
                    true
                });
                if (mode == Exchange::Tracks && depth == 2 && removed.is_empty())
                    || affected.len() > 20
                {
                    continue;
                }
                let margin = if mode.reverse() {
                    18.
                } else if depth == 2 {
                    22.
                } else {
                    58.
                };
                let mut lo = (f64::INFINITY, f64::INFINITY);
                let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
                for a in &r.anchors {
                    lo = (lo.0.min(a.x - margin), lo.1.min(a.y - margin));
                    hi = (hi.0.max(a.x + margin), hi.1.max(a.y + margin));
                }
                if r.anchors.len() > 2 {
                    let (x, y, _) = batch[0];
                    lo = (x - 80., y - 80.);
                    hi = (x + 80., y + 80.);
                }
                let cell = if matches!(mode, Exchange::Reverse | Exchange::Restore) {
                    retry_step(lo, hi, layers.len(), depth)
                } else if mode == Exchange::WideWindow {
                    0.31
                } else if mode.split() {
                    0.25
                } else if depth != 2 {
                    0.35
                } else if (hi.0 - lo.0) * (hi.1 - lo.1) > 150000. {
                    0.4
                } else {
                    0.28
                };
                let old = board_connectivity(p, self.lib)
                    .open_connections
                    .iter()
                    .filter(|c| &c.net_name == n)
                    .count();
                if old == 0 || !self.join(&mut q, r, cell, depth, mode, (lo, hi)) {
                    continue;
                }
                if board_connectivity(&q, self.lib)
                    .open_connections
                    .iter()
                    .filter(|c| &c.net_name == n)
                    .count()
                    >= old
                {
                    continue;
                }
                if mode == Exchange::Restore {
                    self.restore(p, &mut q, &mut removed, holes);
                }
                let corridors = reservation::corridors(&q, &layers);
                let tr = q.board.traces.len();
                let vi = q.board.vias.len();
                for t in removed {
                    if let Some(ts) = merge::bend(&q, self.lib, self.routes, &t, &corridors) {
                        q.board.traces.extend(ts);
                    }
                }
                cluster::fresh_ids(p, &mut q, tr, vi, "around");
                let mut blocked = self.fixed.clone();
                blocked.extend(
                    self.routes
                        .iter()
                        .filter(|r| !affected.contains(&r.name))
                        .map(|r| r.name.clone()),
                );
                let steps: &[f64] = if mode.moves_vias() {
                    &[0.4, 0.25]
                } else {
                    &[0.4]
                };
                for &step in steps {
                    connect_tuned(
                        &mut q,
                        self.lib,
                        self.routes,
                        &blocked,
                        step,
                        true,
                        self.progress,
                        Some(exchange::Tuning::economical()),
                        &corridors,
                        Some(&affected),
                    );
                }
                merge::finish(&mut q, self.lib, tr, self.progress);
                if mode == Exchange::Restore {
                    self.reconnect(p, &mut q, &affected);
                }
                affected.insert(n.clone());
                if reservation::gaps(&q) > reservation::gaps(p) {
                    cleanup::align_selected(
                        &mut q,
                        self.lib,
                        |i, name| i < self.nt || !affected.contains(name),
                        self.progress,
                    );
                }
                if mode.reverse() && !preserves_planes(p, &q, self.lib) {
                    merge::ground(
                        &mut q,
                        self.lib,
                        self.routes,
                        self.fixed,
                        self.nt,
                        self.progress,
                    );
                }
                if self.valid(p, &q, &affected) {
                    *p = q;
                }
            }
        }
    }
    // Restore original segments outside the actual collision set before
    // searching again. A window can include multiple unrelated supply rails.
    fn restore(
        &self,
        p: &Project,
        q: &mut Project,
        removed: &mut Vec<BoardTrace>,
        holes: Vec<BoardVia>,
    ) {
        let start = q.board.traces.len();
        let via = q.board.vias.len();
        q.board.traces.extend(removed.iter().cloned());
        q.board.vias.extend(holes);
        cluster::fresh_ids(p, q, start, via, "restore");
        let mut hit = BTreeSet::new();
        for issue in board_copper_drc_uncapped(q, self.lib) {
            if let Some(c) = issue.detail.and_then(|d| d.collision) {
                for obj in [c.subject, c.other] {
                    if let Some(id) = obj.id {
                        hit.insert(id);
                    }
                }
            }
        }
        removed.clear();
        let mut index = 0;
        q.board.traces.retain(|t| {
            index += 1;
            if index > start && hit.contains(&t.id) {
                removed.push(t.clone());
                false
            } else {
                true
            }
        });
        index = 0;
        q.board.vias.retain(|v| {
            index += 1;
            index <= via || !hit.contains(&v.id)
        });
    }
    fn reconnect(&self, p: &Project, q: &mut Project, affected: &BTreeSet<String>) {
        let old_state = board_connectivity(p, self.lib);
        let after = board_connectivity(q, self.lib);
        for blocker in self.routes.iter().filter(|b| affected.contains(&b.name)) {
            if after
                .open_connections
                .iter()
                .filter(|c| c.net_name == blocker.name)
                .count()
                <= old_state
                    .open_connections
                    .iter()
                    .filter(|c| c.net_name == blocker.name)
                    .count()
            {
                continue;
            }

            let mut bounds = (
                (f64::INFINITY, f64::INFINITY),
                (f64::NEG_INFINITY, f64::NEG_INFINITY),
            );
            for a in &blocker.anchors {
                bounds.0 .0 = bounds.0 .0.min(a.x - 24.);
                bounds.0 .1 = bounds.0 .1.min(a.y - 24.);
                bounds.1 .0 = bounds.1 .0.max(a.x + 24.);
                bounds.1 .1 = bounds.1 .1.max(a.y + 24.);
            }
            for (step, d) in [(0.34, 1), (0.23, 2)] {
                if self.join(q, blocker, step, d, Exchange::Restore, bounds) {
                    break;
                }
            }
        }
    }
    fn reserve(&self, p: &mut Project, radial: bool) {
        // Reconstruct a pair-only candidate on the input copper. Include
        // reference cutouts as well as physical collisions in the batch.
        let mut donor = p.clone();
        donor.board.traces.truncate(self.nt);
        donor.board.vias.truncate(self.nv);
        pairs::route(&mut donor, self.lib, self.routes, self.fixed, self.progress);
        let layers = copper_layers(p.board.layer_count);
        if radial {
            self.plan(&mut donor, p);
        }
        for pair in &donor.board.diff_pair_constraints {
            if self.progress.is_cancelled() {
                return;
            }
            let names = [&pair.plus_net, &pair.minus_net];
            let member = |n: &Option<String>| n.as_ref().is_some_and(|s| names.contains(&s));
            if p.board.traces.iter().any(|t| member(&t.net_name))
                || p.board.vias.iter().any(|v| member(&v.net_name))
                || !names.iter().all(|n| {
                    donor.board.traces[self.nt..]
                        .iter()
                        .any(|t| t.net_name.as_ref() == Some(*n))
                })
            {
                continue;
            }
            let mut q = p.clone();
            let (tr, vi) = (p.board.traces.len(), p.board.vias.len());
            q.board.traces.extend(
                donor.board.traces[self.nt..]
                    .iter()
                    .filter(|t| member(&t.net_name))
                    .cloned(),
            );
            q.board.vias.extend(
                donor.board.vias[self.nv..]
                    .iter()
                    .filter(|v| member(&v.net_name))
                    .cloned(),
            );
            cluster::fresh_ids(p, &mut q, tr, vi, "reserved");
            self.progress
                .report(|s| s.message = format!("差動ペア {} の経路と参照面を確保中…", pair.id));
            let mut ids = BTreeSet::new();
            for issue in board_copper_drc_uncapped(&q, self.lib) {
                if let Some(c) = issue.detail.and_then(|d| d.collision) {
                    for v in [c.subject, c.other] {
                        if !member(&v.net_name) {
                            if let Some(id) = v.id {
                                ids.insert(id);
                            }
                        }
                    }
                }
            }
            let mut isolated = donor.clone();
            isolated.board.traces.retain(|t| member(&t.net_name));
            let paths = reservation::corridors(&isolated, &layers);
            for t in &p.board.traces[self.nt..] {
                if !reservation::clear(t, &layers, &paths) {
                    ids.insert(t.id.clone());
                }
            }
            for v in &p.board.vias[self.nv..] {
                let (a, b) = v.layer_span();
                if !v
                    .net_name
                    .as_deref()
                    .is_some_and(|n| n.eq_ignore_ascii_case("GND"))
                    && reservation::obstructs(
                        &paths,
                        v.x,
                        v.y,
                        a,
                        b.min(layers.len() - 1),
                        v.diameter,
                    )
                {
                    ids.insert(v.id.clone());
                }
            }
            let mut affected = BTreeSet::new();
            for (id, n) in p.board.traces[self.nt..]
                .iter()
                .map(|t| (&t.id, &t.net_name))
                .chain(p.board.vias[self.nv..].iter().map(|v| (&v.id, &v.net_name)))
            {
                if ids.contains(id) {
                    if let Some(n) = n {
                        affected.insert(n.clone());
                    }
                }
            }
            if affected.len() > 20
                || affected.iter().any(|n| {
                    !bridge::unconstrained(p, n, self.fixed)
                        || !self.routes.iter().any(|r| &r.name == n)
                })
            {
                continue;
            }
            // Never use collision IDs to delete fixed or unowned copper.
            let drop_item = |id: &String, n: &Option<String>| {
                ids.contains(id) && n.as_ref().is_some_and(|n| affected.contains(n))
            };
            let mut i = 0;
            q.board.traces.retain(|t| {
                i += 1;
                i <= self.nt || !drop_item(&t.id, &t.net_name)
            });
            i = 0;
            q.board.vias.retain(|v| {
                i += 1;
                i <= self.nv || !drop_item(&v.id, &v.net_name)
            });
            if !routing_issues(&q, self.lib).is_subset(&routing_issues(p, self.lib))
                || !reservation::supported(&q, self.lib, 0)
            {
                continue;
            }
            let corridors = reservation::corridors(&q, &layers);
            let mut blocked = self.fixed.clone();
            blocked.extend(
                self.routes
                    .iter()
                    .filter(|r| !affected.contains(&r.name))
                    .map(|r| r.name.clone()),
            );
            let start = q.board.vias.len();
            let pins = self
                .routes
                .iter()
                .filter(|r| affected.contains(&r.name))
                .flat_map(|r| r.anchors.iter().map(|a| a.label.as_str()))
                .collect();
            fanout_depth(
                &mut q,
                self.lib,
                &affected,
                &pins,
                3,
                self.progress,
                &corridors,
                Some(2),
            );
            let end = q.board.vias.len();
            let tr = q.board.traces.len();
            for cell in [0.4, 0.28] {
                connect_tuned(
                    &mut q,
                    self.lib,
                    self.routes,
                    &blocked,
                    cell,
                    true,
                    self.progress,
                    Some(exchange::Tuning::economical()),
                    &corridors,
                    Some(&affected),
                );
            }
            let fill = resolved_copper_regions(&q, self.lib);
            prune(&mut q, start, end, &fill);
            merge::finish(&mut q, self.lib, tr, self.progress);
            if board_connectivity(&q, self.lib)
                .open_connections
                .iter()
                .any(|c| names.contains(&&c.net_name))
            {
                continue;
            }
            affected.extend(names.into_iter().cloned());
            if self.valid(p, &q, &affected) {
                *p = q;
            }
        }
    }
}
pub(super) fn run(
    p: &mut Project,
    lib: &Lib,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
) {
    execute(
        p,
        lib,
        routes,
        fixed,
        nt,
        nv,
        progress,
        RecoveryStage::Local,
    )
}
pub(super) fn execute(
    p: &mut Project,
    lib: &Lib,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
    start: RecoveryStage,
) {
    if progress.is_cancelled()
        || p.design_rules
            .hdi_core(p.board.layer_count)
            .is_none_or(|(steps, _)| steps != 2)
        || p.board.zones.is_empty()
        || p.board.imported_zone_fills.is_some()
        || !p.board.zone_fills.is_empty()
        || board_connectivity(p, lib).open_connections.is_empty()
    {
        return;
    }
    let s = Search {
        lib,
        routes,
        fixed,
        nt,
        nv,
        progress,
    };
    if start == RecoveryStage::Congestion {
        s.congestion(p);
        return;
    }
    if start == RecoveryStage::Trim {
        s.trim(p);
        return;
    }
    if start == RecoveryStage::Local {
        s.reserve(p, false);
        for radius in [1.25, 3.5, 5.5] {
            if progress.is_cancelled() {
                return;
            }
            progress.report(|st| {
                st.message = format!("BGAの引き出しを再探索中（半径 {:.3} mm）", radius / 10.)
            });
            s.release(p, radius, 2, Exchange::Tracks);
        }
        if !progress.is_cancelled() {
            merge::polish(p, lib, routes, fixed, nt, nv, progress);
            chains::run(p, lib, routes, fixed, nt, nv, progress);
        }
    }
    if progress.is_cancelled() {
        return;
    }
    if start != RecoveryStage::Transitions {
        progress.report(|st| st.message = "差動ペアのランド内の開始位置と隣接ビアを調整中…".into());
        let mut trial = p.clone();
        s.plan(&mut trial, p);
        if reservation::gaps(&trial) <= reservation::gaps(p)
            && routing_issues(&trial, lib).is_subset(&routing_issues(p, lib))
            && preserves_pair_rules(p, &trial, lib)
            && reservation::supported(&trial, lib, 0)
            && board_connectivity(&trial, lib).open_connections.len()
                == board_connectivity(p, lib).open_connections.len()
        {
            *p = trial;
        }
        s.reserve(p, true);
        for (radius, depth) in [(1.25, 1), (4.5, 1), (7.5, 3)] {
            if progress.is_cancelled() {
                return;
            }
            progress.report(|st| st.message = format!("BGA周辺を広域再配線中（ビア深さ {depth}）"));
            s.release(p, radius, depth, Exchange::Tracks);
        }
        s.polish(p);
    }
    if progress.is_cancelled() || board_connectivity(p, lib).open_connections.is_empty() {
        return;
    }
    progress.report(|st| st.message = "BGA周辺の内層ビアを再配置中…".into());
    for (radius, depth) in [(1.25, 1), (2.8, 2), (4.5, 3), (6.5, 1)] {
        if progress.is_cancelled() {
            return;
        }
        s.release(p, radius, depth, Exchange::InternalVias);
    }
    s.release(p, 5.5, 1, Exchange::SplitDepth);
    s.polish(p);
    s.trim(p);
    s.congestion(p);
}
impl Search<'_> {
    fn congestion(&self, p: &mut Project) {
        if self.progress.is_cancelled() {
            return;
        }
        self.progress
            .report(|slot| slot.message = "電源の内層ビア周辺を再配線中…".into());
        self.release(p, 3.5, 2, Exchange::WideWindow);
        self.polish(p);
        self.trim(p);
        if self.progress.is_cancelled() {
            return;
        }
        self.progress
            .report(|slot| slot.message = "BGAとコネクタ間を反対側から再探索中…".into());
        self.release(p, 3.25, 3, Exchange::Reverse);
        self.release(p, 5.5, 1, Exchange::ReverseSplit);
        self.polish(p);
        self.trim(p);
        if self.progress.is_cancelled() {
            return;
        }
        self.progress
            .report(|st| st.message = "電源と周辺の信号配線をまとめて復旧中…".into());
        self.release(p, 3.5, 1, Exchange::Restore);
        self.polish(p);
        self.trim(p);
    }
}
impl Search<'_> {
    fn polish(&self, p: &mut Project) {
        let (lib, routes, fixed, nt, nv, progress) = (
            self.lib,
            self.routes,
            self.fixed,
            self.nt,
            self.nv,
            self.progress,
        );
        if !progress.is_cancelled() {
            merge::polish(p, lib, routes, fixed, nt, nv, progress);
            chains::run(p, lib, routes, fixed, nt, nv, progress);
        }

        for _ in 0..3 {
            if progress.is_cancelled() {
                return;
            }
            let old = cluster::jogs(p);
            let mut clean = p.clone();
            chains::simplify(&mut clean, lib, routes, fixed, nt, nv, progress, true);
            if cluster::jogs(&clean) >= old
                || reservation::gaps(&clean) > reservation::gaps(p)
                || !reservation::supported(&clean, lib, 0)
                || !routing_issues(&clean, lib).is_subset(&routing_issues(p, lib))
            {
                break;
            }
            *p = clean;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore_preserves_the_new_route_and_retries_only_collisions() {
        let mut p = Project::new("exchange");
        p.board.outline = Some(core_rs::BoardOutline::rectangle(
            0.,
            0.,
            150.,
            150.,
            Default::default(),
        ));
        let track = |id: &str, x: f64| BoardTrace {
            bulge: 0.0,
            id: id.into(),
            net_name: Some(id.into()),
            layer: "front_copper".into(),
            width: 1.,
            x1: x,
            y1: 40.,
            x2: x,
            y2: 100.,
        };
        let mut q = p.clone();
        let mut fresh = track("new", 70.);
        fresh.x1 = 20.;
        fresh.x2 = 80.;
        fresh.y1 = 65.;
        fresh.y2 = 65.;
        q.board.traces.push(fresh);
        let mut removed = vec![track("blocked", 50.), track("clear", 110.)];
        let lib = HashMap::new();
        let fixed = BTreeSet::new();
        let progress = ProgressReporter::new(None, String::new());
        let search = Search {
            lib: &lib,
            routes: &[],
            fixed: &fixed,
            nt: 0,
            nv: 0,
            progress: &progress,
        };
        search.restore(&p, &mut q, &mut removed, vec![]);
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].net_name.as_deref(), Some("blocked"));
        assert_eq!(q.board.traces.len(), 2);
        assert_eq!(q.board.traces[0].id, "new");
        assert_eq!(q.board.traces[1].net_name.as_deref(), Some("clear"));
        assert!(board_copper_drc_uncapped(&q, &lib).is_empty());
    }

    #[test]
    fn reverse_grid_fits_a_long_board() {
        let step = retry_step((0., 0.), (820., 500.), 10, 2);
        assert!((820. / step + 2.) * (500. / step + 2.) * 10. < 22_000_000.);
        assert_eq!(retry_step((0., 0.), (50., 40.), 10, 3), 0.33);
    }
    #[test]
    fn exchange_only_reaches_internal_vias_on_the_correct_side() {
        let layers = copper_layers(10);
        let check = |lo, hi, kind, back, d, depth| {
            let v = via(
                "v".into(),
                "SIG",
                (0., 0.),
                &layers,
                lo,
                hi,
                kind,
                ViaSpec::default(),
            );
            in_window(&v, &[(d, 0., back)], depth, 10, 1.5)
        };
        assert!(!check(0, 1, ViaKind::Micro, false, 0., 2));
        assert!(!check(8, 9, ViaKind::Micro, true, 0., 2));
        assert!(!check(0, 9, ViaKind::Through, false, 0., 3));
        assert!(check(1, 2, ViaKind::Micro, false, 3.9, 1));
        assert!(!check(1, 2, ViaKind::Micro, false, 4., 1));
        assert!(!check(1, 2, ViaKind::Micro, true, 3.9, 1));
        assert!(check(7, 8, ViaKind::Micro, true, 3.9, 1));
        assert!(!check(2, 7, ViaKind::Buried, false, 4.1, 1));
        assert!(check(2, 7, ViaKind::Buried, true, 4.1, 2));
    }
}
