//! Select complete pair escapes jointly. Estimate the cost of cutting off
//! unrelated BGA launches, then check the selected copper after a real refill.
use super::*;

struct OptionSet {
    traces: Vec<BoardTrace>,
    vias: Vec<BoardVia>,
    paths: Vec<reservation::Corridor>,
    blocked: BTreeSet<usize>,
    cost: usize,
}

#[derive(Default, Clone)]
struct Selection {
    chosen: Vec<usize>,
    blocked: BTreeSet<usize>,
    cost: usize,
}

fn rank(s: &Selection, weights: &[usize]) -> (Reverse<usize>, usize, usize, Vec<usize>) {
    (
        Reverse(s.chosen.len()),
        s.blocked.iter().map(|&i| weights[i]).sum(),
        s.cost,
        s.chosen.clone(),
    )
}

// Keep the option of skipping an early pair: two later pairs may both
// need its corridor. Charge a lost landing only once across the board.
fn select(
    groups: &[Vec<usize>],
    options: &[OptionSet],
    conflicts: &[BTreeSet<usize>],
    weights: &[usize],
) -> Vec<Selection> {
    let mut beam = vec![Selection::default()];
    for group in groups {
        let mut next = vec![];
        for state in &beam {
            for &i in group {
                if state.chosen.iter().any(|j| conflicts[i].contains(j)) {
                    continue;
                }
                let mut s = state.clone();
                s.chosen.push(i);
                s.cost += options[i].cost;
                s.blocked.extend(&options[i].blocked);
                next.push(s);
            }
        }
        beam.extend(next);
        beam.sort_by_cached_key(|s| rank(s, weights));
        beam.truncate(64);
    }
    beam
}

fn cuts(a: &OptionSet, b: &OptionSet, layers: &[String]) -> bool {
    b.vias.iter().any(|v| {
        layers.iter().enumerate().any(|(z, l)| {
            v.connects_layer(l)
                && reservation::obstructs(&a.paths, v.x, v.y, z, z, v.diameter_on(l))
        })
    }) || b
        .traces
        .iter()
        .any(|t| !reservation::clear(t, layers, &a.paths))
}

pub(in crate::auto_router::islands::hdi) fn seed(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    progress: &ProgressReporter,
) -> Option<Project> {
    let layers = copper_layers(p.board.layer_count);
    let (steps, _) = p.design_rules.hdi_core(layers.len())?;
    if p.board.diff_pair_constraints.len() < 2 || !reservation::corridors(p, &layers).is_empty() {
        return None;
    }
    let pads = resolve_board_pads(p, lib);
    let mut arrays = BTreeMap::<_, Vec<_>>::new();
    for a in &pads {
        if !a.plated && a.round && (2.5..=4.).contains(&a.w) && (a.w - a.h).abs() < 1e-6 {
            arrays.entry(&a.component_id).or_default().push(a);
        }
    }
    let mut sites = vec![];
    let mut weights = vec![];
    for balls in arrays.values().filter(|b| b.len() >= 9) {
        for a in balls {
            let Some(net) = a.net.as_deref() else {
                continue;
            };
            if net.eq_ignore_ascii_case("GND") || fixed.contains(net) {
                continue;
            }
            let count = balls
                .iter()
                .filter(|b| (a.cx - b.cx).hypot(a.cy - b.cy) <= 6.)
                .count();
            let lo = if a.side == "back" {
                layers.len() - steps - 1
            } else {
                0
            };
            sites.push((net, a.cx, a.cy, lo, lo + steps));
            weights.push(count * count);
        }
    }
    if sites.is_empty() {
        return None;
    }
    let (nt, nv) = (p.board.traces.len(), p.board.vias.len());
    let mut options = vec![];
    let mut groups = vec![];
    let mut conflicts: Vec<BTreeSet<usize>> = vec![];
    for (index, pair) in p.board.diff_pair_constraints.iter().enumerate() {
        let mut group = vec![];
        for strategy in [
            Strategy::Direct,
            Strategy::Bypass,
            Strategy::Perimeter,
            Strategy::Split(split::Launch::default()),
        ] {
            if progress.is_cancelled() {
                return None;
            }
            let mut q = p.clone();
            scan(&mut q, lib, routes, fixed, progress, strategy, Some(index));
            if q.board.traces.len() == nt {
                continue;
            }
            let paths = reservation::corridors(&q, &layers);
            let traces = q.board.traces.split_off(nt);
            let vias = q.board.vias.split_off(nv);
            let mut blocked = BTreeSet::new();
            for (i, &(n, x, y, lo, hi)) in sites.iter().enumerate() {
                if n == pair.plus_net || n == pair.minus_net {
                    continue;
                }
                if reservation::obstructs(&paths, x, y, lo, hi, 2.5)
                    || traces.iter().any(|t| {
                        layers[lo..=hi].contains(&t.layer)
                            && point_segment_distance(x, y, t.x1, t.y1, t.x2, t.y2)
                                < 1.25 + t.width / 2. + p.design_rules.via_trace_gap(2.5, 1.) - 1e-6
                    })
                    || vias.iter().any(|v| {
                        (x - v.x).hypot(y - v.y)
                            < 1.25 + v.diameter / 2. + p.design_rules.min_via_clearance - 1e-6
                            && layers[lo..=hi].iter().any(|l| v.connects_layer(l))
                    })
                {
                    blocked.insert(i);
                }
            }
            let cost = traces.len() + vias.len() * 4;
            let option = OptionSet {
                traces,
                vias,
                paths,
                blocked,
                cost,
            };
            let incompatible = options
                .iter()
                .enumerate()
                .filter_map(|(j, b)| {
                    (cuts(&option, b, &layers)
                        || cuts(b, &option, &layers)
                        || option.traces.iter().any(|a| {
                            b.traces.iter().any(|t| {
                                t.layer == a.layer
                                    && segment_segment_distance(
                                        (a.x1, a.y1),
                                        (a.x2, a.y2),
                                        (t.x1, t.y1),
                                        (t.x2, t.y2),
                                    ) < (t.width + a.width) / 2. + p.design_rules.min_clearance
                                        - 1e-6
                            })
                        }))
                    .then_some(j)
                })
                .collect();
            group.push(options.len());
            conflicts.push(incompatible);
            options.push(option);
        }
        if !group.is_empty() {
            groups.push(group);
        }
    }
    if groups.is_empty() {
        return None;
    }
    let baseline = routing_issues(p, lib);
    for state in select(&groups, &options, &conflicts, &weights) {
        if progress.is_cancelled() || state.chosen.is_empty() {
            return None;
        }
        let mut trial = p.clone();
        for i in state.chosen {
            trial.board.traces.extend_from_slice(&options[i].traces);
            trial.board.vias.extend_from_slice(&options[i].vias);
        }
        if reservation::gaps(&trial) <= reservation::gaps(p)
            && routing_issues(&trial, lib).is_subset(&baseline)
            && reservation::supported(&trial, lib, nt)
            && preserves_planes(p, &trial, lib)
            && preserves_pair_rules(p, &trial, lib)
        {
            return Some(trial);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn option(blocked: &[usize], cost: usize) -> OptionSet {
        OptionSet {
            traces: vec![],
            vias: vec![],
            paths: vec![],
            blocked: blocked.iter().copied().collect(),
            cost,
        }
    }
    #[test]
    fn joint_selection_can_skip_a_blocking_pair() {
        let groups = [vec![0], vec![1], vec![2]];
        let options = [option(&[], 0), option(&[], 1), option(&[], 1)];
        let conflicts = [BTreeSet::new(), BTreeSet::from([0]), BTreeSet::from([0])];
        let beam = select(&groups, &options, &conflicts, &[]);
        assert_eq!(beam[0].chosen, vec![1, 2]);
    }
    #[test]
    fn selection_protects_enclosed_sites_and_counts_shared_blockage_once() {
        let options = [
            option(&[0], 0),
            option(&[1], 4),
            option(&[2], 0),
            option(&[1], 1),
        ];
        let groups = [vec![0, 1], vec![2, 3]];
        let conflicts = vec![BTreeSet::new(); 4];
        let beam = select(&groups, &options, &conflicts, &[81, 9, 9]);
        assert_eq!(beam[0].chosen, vec![1, 3]);
        assert_eq!(beam[0].blocked, BTreeSet::from([1]));
    }
}
