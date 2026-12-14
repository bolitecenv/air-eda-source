//! Read-only redundancy diagnostics. Electrical redundancy is a review warning,
//! not permission to remove intentional current sharing or length compensation.
use super::connectivity::{
    board_connectivity, board_connectivity_with_fill_validity, trace_touches_pad, traces_touch,
    via_touches_trace, BoardConnectivity,
};
use super::footprint::{resolve_board_pads, resolve_part_geometry, BoardPad};
use super::geometry::point_segment_distance;
use crate::auto_router::parallel::{self, *};
use crate::ComponentFootprint;
use core_rs::{
    BoardTrace, IssueDetail, IssueLocation, IssueRequirement, Project, ValidationIssue,
    ValidationSeverity,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const EPS: f64 = 1e-6;
// A local quality heuristic, not a fabrication rule. Do not label a long
// alternate route/power loop redundant merely because its net is connected.
const MAX_RETURN_LENGTH: f64 = 20.0; // 2 mm in canvas coordinates

type Point = (f64, f64);
type Vertex = (String, String, u64, u64);
fn ends(t: &BoardTrace) -> [Point; 2] {
    [(t.x1, t.y1), (t.x2, t.y2)]
}
fn length(t: &BoardTrace) -> f64 {
    (t.x2 - t.x1).hypot(t.y2 - t.y1)
}
fn vertex(t: &BoardTrace, p: Point) -> Vertex {
    (
        t.net_name.clone().unwrap(),
        t.layer.clone(),
        if p.0 == 0.0 { 0 } else { p.0.to_bits() },
        if p.1 == 0.0 { 0 } else { p.1.to_bits() },
    )
}
fn copper(t: &BoardTrace) -> bool {
    t.net_name.as_ref().is_some_and(|n| !n.is_empty())
        && t.layer.ends_with("_copper")
        && t.width.is_finite()
        && t.width > 0.0
        && length(t).is_finite()
        && length(t) > EPS
}
// A round-ended track contains the other capsule if it contains both end disks.
fn contains_trace(outer: &BoardTrace, inner: &BoardTrace, tolerance: f64) -> bool {
    let margin = (outer.width - inner.width) / 2.0;
    margin >= -tolerance
        && ends(inner).iter().all(|p| {
            point_segment_distance(p.0, p.1, outer.x1, outer.y1, outer.x2, outer.y2)
                <= margin + tolerance
        })
}

/// Drop only newly generated tracks whose entire body is already present.
/// This also works on a partially routed supply. Every witness survives the pass.
pub(crate) fn trim_contained_supply_tracks(project: &mut Project, first: usize, net: &str) -> bool {
    if excluded_nets(project).contains(net) {
        return false;
    }
    let traces = &project.board.traces;
    let mut by_layer: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut added = Vec::new();
    for (i, t) in traces.iter().enumerate() {
        if t.net_name.as_deref() != Some(net) || !copper(t) {
            continue;
        }
        if i < first {
            by_layer.entry(&t.layer).or_default().push(i);
        } else {
            added.push(i);
        }
    }
    added.sort_by(|&a, &b| {
        traces[b]
            .width
            .total_cmp(&traces[a].width)
            .then_with(|| length(&traces[b]).total_cmp(&length(&traces[a])))
    });
    let mut remove = BTreeSet::new();
    for i in added {
        let t = &traces[i];
        let retained = by_layer.entry(&t.layer).or_default();
        if retained.iter().any(|&j| contains_trace(&traces[j], t, 0.0)) {
            remove.insert(i);
        } else {
            retained.push(i);
        }
    }
    if remove.is_empty() {
        return false;
    }
    for i in remove.into_iter().rev() {
        project.board.traces.remove(i);
    }
    true
}

struct Candidate {
    indices: Vec<usize>,
    witness: usize,
    code: &'static str,
}

fn excluded_nets(project: &Project) -> BTreeSet<&str> {
    project
        .board
        .diff_pair_constraints
        .iter()
        .flat_map(|p| [p.plus_net.as_str(), p.minus_net.as_str()])
        .chain(
            project
                .board
                .power_paths
                .iter()
                .flat_map(|p| p.nets.iter().map(String::as_str)),
        )
        .chain(
            project
                .board
                .traces
                .iter()
                .filter(|t| t.id.starts_with("lt-") || t.id.starts_with("lm-"))
                .filter_map(|t| t.net_name.as_deref()),
        )
        .collect()
}

fn candidates<'p>(project: &'p Project, pads: &'p [BoardPad]) -> Vec<Candidate> {
    let traces = &project.board.traces;
    let excluded = excluded_nets(project);
    let eligible: Vec<_> = traces
        .iter()
        .enumerate()
        .filter(|(_, t)| copper(t) && !excluded.contains(t.net_name.as_deref().unwrap()))
        .map(|(i, _)| i)
        .collect();
    let mut adjacency: BTreeMap<Vertex, Vec<usize>> = BTreeMap::new();
    for &i in &eligible {
        for p in ends(&traces[i]) {
            adjacency.entry(vertex(&traces[i], p)).or_default().push(i);
        }
    }
    // Every search below compares a trace only with copper of its own net
    // (and layer), so look those up instead of scanning the whole board.
    // Each bucket keeps board order, which keeps every first match the same.
    let mut same_layer: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for &i in &eligible {
        let t = &traces[i];
        same_layer
            .entry((t.net_name.as_deref().unwrap(), t.layer.as_str()))
            .or_default()
            .push(i);
    }
    let mut net_vias: HashMap<&str, Vec<&core_rs::BoardVia>> = HashMap::new();
    for v in &project.board.vias {
        if let Some(net) = v.net_name.as_deref() {
            net_vias.entry(net).or_default().push(v);
        }
    }
    let mut net_pads: HashMap<&str, Vec<&BoardPad>> = HashMap::new();
    for p in pads {
        if let Some(net) = p.net.as_deref() {
            net_pads.entry(net).or_default().push(p);
        }
    }
    let vias_of = |t: &'p BoardTrace| {
        net_vias
            .get(t.net_name.as_deref().unwrap())
            .map_or(&[][..], Vec::as_slice)
    };
    let pads_of = |t: &'p BoardTrace| {
        net_pads
            .get(t.net_name.as_deref().unwrap())
            .map_or(&[][..], Vec::as_slice)
    };
    let layer_of = |t: &'p BoardTrace| {
        same_layer
            .get(&(t.net_name.as_deref().unwrap(), t.layer.as_str()))
            .map_or(&[][..], Vec::as_slice)
    };
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for &start in &eligible {
        let t = &traces[start];
        for tip in ends(t) {
            if adjacency[&vertex(t, tip)].len() != 1 {
                continue;
            }
            // Restrict return detection to a real terminal. Free test stubs and
            // open routes are not claimed redundant by absence of a schematic pin.
            // Pure tests: the cheap distance from the tip runs first.
            let terminal = vias_of(t).iter().any(|v| {
                v.net_name == t.net_name
                    && (v.x - tip.0).hypot(v.y - tip.1) <= (v.diameter + t.width) / 2.0 + EPS
                    && via_touches_trace(v, t)
            }) || pads_of(t).iter().any(|p| {
                p.net == t.net_name
                    && p.land().point_sdf(tip.0, tip.1) <= t.width / 2.0 + EPS
                    && trace_touches_pad(t, p)
            });
            if !terminal {
                continue;
            }
            let mut chain = vec![];
            let (mut current, mut from, mut total) = (start, tip, 0.0);
            loop {
                if chain.contains(&current) {
                    break;
                }
                let c = &traces[current];
                total += length(c);
                if total > MAX_RETURN_LENGTH || c.width != t.width {
                    break;
                }
                chain.push(current);
                let e = ends(c);
                let other = if e[0] == from { e[1] } else { e[0] };
                let incident = &adjacency[&vertex(c, other)];
                if incident.len() == 2 {
                    current = *incident.iter().find(|&&i| i != current).unwrap();
                    from = other;
                    continue;
                }
                // A single short pad/via stub is often deliberate fanout or a
                // thermal connection. Only a multi-segment return is a detour;
                // strict copper containment below still detects true duplicates.
                if incident.len() < 3 || chain.len() < 2 {
                    break;
                }
                let mut identity: Vec<_> = chain.iter().map(|&i| traces[i].id.clone()).collect();
                identity.sort();
                if !seen.insert(identity) {
                    break;
                }
                // One retained trunk must preserve *every* physical contact of
                // the return, not just a convenient endpoint or nearest pad.
                let witness = layer_of(t)
                    .iter()
                    .copied()
                    .filter(|i| !chain.contains(i))
                    .filter(|&i| traces[i].net_name == t.net_name && traces[i].layer == t.layer)
                    // Pure tests: the cheap reach of the branch point runs first.
                    .filter(|&i| {
                        let w = &traces[i];
                        point_segment_distance(other.0, other.1, w.x1, w.y1, w.x2, w.y2)
                            <= w.width / 2.0 + EPS
                    })
                    .filter(|&i| {
                        let w = &traces[i];
                        let has_terminal = vias_of(t).iter().any(|v| {
                            v.net_name == t.net_name
                                && via_touches_trace(v, t)
                                && via_touches_trace(v, w)
                        }) || pads_of(t).iter().any(|p| {
                            p.net == t.net_name
                                && trace_touches_pad(t, p)
                                && trace_touches_pad(w, p)
                        });
                        has_terminal
                            && point_segment_distance(other.0, other.1, w.x1, w.y1, w.x2, w.y2)
                                <= w.width / 2.0 + EPS
                            && pads_of(t).iter().filter(|p| p.net == t.net_name).all(|p| {
                                !chain.iter().any(|&j| trace_touches_pad(&traces[j], p))
                                    || trace_touches_pad(w, p)
                            })
                            && vias_of(t)
                                .iter()
                                .filter(|v| v.net_name == t.net_name)
                                .all(|v| {
                                    !chain.iter().any(|&j| via_touches_trace(v, &traces[j]))
                                        || via_touches_trace(v, w)
                                })
                            && eligible
                                .iter()
                                .filter(|j| {
                                    !chain.contains(j) && traces[**j].net_name == t.net_name
                                })
                                .all(|&j| {
                                    !chain.iter().any(|&k| traces_touch(&traces[k], &traces[j]))
                                        || traces_touch(w, &traces[j])
                                })
                    })
                    .min_by_key(|&i| &traces[i].id);
                if let Some(witness) = witness {
                    out.push(Candidate {
                        indices: chain.clone(),
                        witness,
                        code: "BOARD_REDUNDANT_BRANCH",
                    });
                }
                break;
            }
        }
    }
    let grouped: BTreeSet<_> = out.iter().flat_map(|c| c.indices.iter().copied()).collect();
    for &i in &eligible {
        if grouped.contains(&i) {
            continue;
        }
        let t = &traces[i];
        let witness = layer_of(t)
            .iter()
            .copied()
            .filter(|&j| j != i)
            .filter(|&j| {
                let w = &traces[j];
                if t.net_name != w.net_name || t.layer != w.layer {
                    return false;
                }
                // A strict rank prevents near-equal geometry within EPS from
                // reporting A redundant to B and B redundant to A.
                let retains_preferred = w.width > t.width
                    || (w.width == t.width
                        && (length(w) > length(t) || (length(w) == length(t) && w.id < t.id)));
                retains_preferred && contains_trace(w, t, EPS)
            })
            .min_by_key(|&j| &traces[j].id);
        if let Some(witness) = witness {
            out.push(Candidate {
                indices: vec![i],
                witness,
                code: "BOARD_REDUNDANT_TRACE",
            });
        }
    }
    out.sort_by_key(|c| {
        c.indices
            .iter()
            .map(|&i| traces[i].id.as_str())
            .min()
            .unwrap()
    });
    out
}

/// Simplify only proposals created by this search. Recheck each removal on
/// the current draft: independent redundancy judgements cannot be batched.
pub fn simplify_supply_draft(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
    pads: &[BoardPad],
    first_new_trace: usize,
    net: &str,
) -> bool {
    if project
        .board
        .parts
        .iter()
        .any(|p| resolve_part_geometry(&p.footprint_ref, library).is_none())
    {
        return false;
    }
    let mut changed = false;
    let mut before = board_connectivity(project, library);
    if !before.nets.iter().any(|n| {
        n.net_name == net && n.required_segments > 0 && n.connected_segments == n.required_segments
    }) {
        return false;
    }
    loop {
        let removable = candidates(project, pads).into_iter().find(|c| {
            c.indices.iter().all(|&i| {
                i >= first_new_trace && project.board.traces[i].net_name.as_deref() == Some(net)
            }) && judge(project, library, &before, None, c).is_some()
        });
        let Some(mut c) = removable else {
            return changed;
        };
        c.indices.sort_unstable();
        for i in c.indices.into_iter().rev() {
            project.board.traces.remove(i);
        }
        changed = true;
        before = board_connectivity(project, library);
    }
}

pub fn issues(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<ValidationIssue> {
    issues_with_connectivity(project, library, None)
}

pub fn issues_with_connectivity(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    baseline: Option<&BoardConnectivity>,
) -> Vec<ValidationIssue> {
    if project
        .board
        .parts
        .iter()
        .any(|p| resolve_part_geometry(&p.footprint_ref, library).is_none())
    {
        return vec![];
    }
    let pads = resolve_board_pads(project, library);
    let candidates = candidates(project, &pads);
    if candidates.is_empty() {
        return vec![];
    }
    let computed;
    let before = match baseline {
        Some(b) => b,
        None => {
            computed = board_connectivity(project, library);
            &computed
        }
    };
    // Every candidate is judged on its own clone of the board, so the
    // judgements are independent. Run them in parallel, in bounded batches
    // because each holds a whole project copy, and keep the candidate order.
    // Imported KiCad fills that are valid now cannot stay valid on a clone:
    // their fingerprint hashes the copper track list, and every candidate
    // removes copper tracks. Hand that answer to the clone instead of
    // hashing the whole board again for each candidate.
    let fills_invalid_after = (project.board.imported_zone_fills.is_some()
        && super::imported_zones::valid(project))
    .then_some(false);
    let batch = parallel::threads().clamp(1, 16);
    let mut out = vec![];
    for chunk in candidates.chunks(batch) {
        let judged: Vec<Option<ValidationIssue>> = chunk
            .par_iter()
            .map(|candidate| judge(project, library, before, fills_invalid_after, candidate))
            .collect();
        out.extend(judged.into_iter().flatten());
    }
    out
}

/// The warning for one candidate, or `None` when removing it on a clone
/// would leave any net less connected than `before`.
fn judge(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    before: &BoardConnectivity,
    fill_validity_after: Option<bool>,
    candidate: &Candidate,
) -> Option<ValidationIssue> {
    let net = project.board.traces[candidate.indices[0]]
        .net_name
        .as_deref()
        .unwrap();
    let progress = before.nets.iter().find(|n| {
        n.net_name == net && n.required_segments > 0 && n.connected_segments == n.required_segments
    })?;
    let mut ids: Vec<_> = candidate
        .indices
        .iter()
        .map(|&i| project.board.traces[i].id.clone())
        .collect();
    ids.sort();
    let mut scratch = project.clone();
    scratch.board.traces.retain(|t| !ids.contains(&t.id));
    // Pours are regenerated on the clone, so even a thermal-spoke change
    // on another net vetoes the diagnostic. No live mutation or auto-delete.
    // Pour regions of groups the removal leaves untouched come from the
    // region cache, already resolved for this board.
    let after = board_connectivity_with_fill_validity(&scratch, library, fill_validity_after);
    if before.nets.iter().any(|n| {
        !after.nets.iter().any(|m| {
            m.net_name == n.net_name
                && m.required_segments == n.required_segments
                && m.connected_segments >= n.connected_segments
        })
    }) {
        return None;
    }
    let witness = &project.board.traces[candidate.witness];
    let first = project
        .board
        .traces
        .iter()
        .find(|t| t.id == ids[0])
        .unwrap();
    Some(ValidationIssue {
        code:candidate.code.into(), severity:ValidationSeverity::Warning,
        message:format!("{net}: possibly redundant {} ({}); retained track {} already provides the contact",
            if candidate.code=="BOARD_REDUNDANT_BRANCH" {"short return branch"}else{"contained track"},ids.join(", "),witness.id),
        hint:Some("Review current sharing and length intent before removal. Pad connectivity is unchanged on a read-only clone; this is not automatic deletion approval. Preview the exact removal.".into()),
        location:Some(IssueLocation::net(net).with_trace(&first.id).with_point((first.x1+first.x2)/2.0,(first.y1+first.y2)/2.0)),
        detail:Some(IssueDetail {collision:None,requirements:vec![
            IssueRequirement{field:"redundant_trace_ids".into(),actual_value:Some(serde_json::to_string(&ids).unwrap()),required_value:"review routing intent".into()},
            IssueRequirement{field:"retained_witness_trace_id".into(),actual_value:Some(witness.id.clone()),required_value:"preserve the existing contact".into()},
            IssueRequirement{field:"pad_connectivity_before_after".into(),actual_value:Some(format!("{0}/{1} -> {0}/{1}",progress.connected_segments,progress.required_segments)),required_value:"all affected nets remain connected".into()},
        ]}),
    })
}

#[cfg(test)]
mod tests {

    use super::*;

    fn trace(id: &str, a: Point, b: Point) -> BoardTrace {
        BoardTrace {
            bulge: 0.0,
            id: id.into(),
            net_name: Some("N".into()),
            layer: "front_copper".into(),
            width: 2.4,
            x1: a.0,
            y1: a.1,
            x2: b.0,
            y2: b.1,
        }
    }
    fn returning_branch() -> Project {
        let mut p = Project::default();
        p.board.traces = vec![
            trace("trunk", (57.5, 115.5), (73., 115.5)),
            trace("onward", (73., 115.5), (87., 129.5)),
            trace("return-1", (73., 115.5), (71., 117.5)),
            trace("return-2", (71., 117.5), (67.375, 117.5)),
            trace("return-3", (67.375, 117.5), (67.375, 117.)),
        ];
        p.board.vias.push(core_rs::BoardVia {
            id: "v".into(),
            net_name: Some("N".into()),
            x: 67.375,
            y: 117.,
            diameter: 5.,
            drill: 3.,
            stack: None,
        });
        p
    }
    fn branches(p: &Project) -> Vec<Candidate> {
        candidates(p, &[])
            .into_iter()
            .filter(|c| c.code == "BOARD_REDUNDANT_BRANCH")
            .collect()
    }



    #[test]
    fn open_supply_cleanup_keeps_input_branches_and_other_layers() {
        let mut p = Project::default();
        let mut back = trace("back", (2., 0.), (8., 0.));
        back.layer = "back_copper".into();
        p.board.traces = vec![
            trace("original", (0., 0.), (3., 0.)),
            trace("nested", (2., 0.), (8., 0.)),
            trace("trunk", (0., 0.), (10., 0.)),
            trace("partial-overlap", (8., 0.), (12., 0.)),
            back,
        ];
        assert!(trim_contained_supply_tracks(&mut p, 1, "N"));
        assert_eq!(
            p.board
                .traces
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            ["original", "trunk", "partial-overlap", "back"]
        );
        assert!(!trim_contained_supply_tracks(&mut p, 1, "N"));
    }

    #[test]
    fn recognizes_physical_annular_contact_not_just_coincident_endpoints() {
        let p = returning_branch();
        let c = branches(&p);
        assert_eq!(c.len(), 1);
        assert_eq!(
            c[0].indices
                .iter()
                .map(|&i| p.board.traces[i].id.as_str())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["return-1", "return-2", "return-3"])
        );
        assert_eq!(p.board.traces[c[0].witness].id, "trunk");
    }
    #[test]
    fn rejects_necessary_branch_foreign_net_wrong_layer_and_drill_void() {
        for mode in 0..4 {
            let mut p = returning_branch();
            match mode {
                0 => {
                    p.board.traces[0].x1 = 71.5;
                }
                1 => {
                    p.board.traces[0].net_name = Some("OTHER".into());
                }
                2 => {
                    p.board.traces[0].layer = "back_copper".into();
                }
                _ => {
                    p.board.vias[0].diameter = 3.;
                    p.board.vias[0].drill = 3.;
                }
            }
            assert!(branches(&p).is_empty(), "mode {mode}");
        }
    }
    #[test]
    fn interior_branch_contact_must_survive() {
        let mut p = returning_branch();
        p.board
            .traces
            .push(trace("interior-tap", (69., 119.8), (69., 140.)));
        // Tap meets the return body but not the horizontal trunk.
        assert!(branches(&p).is_empty());
    }
    #[test]
    fn explicit_pair_power_and_tuning_intent_are_excluded() {
        for mode in 0..3 {
            let mut p = returning_branch();
            match mode {
                0=>p.board.diff_pair_constraints.push(serde_json::from_value(serde_json::json!({"id":"pair","plus_net":"N","minus_net":"M","spacing":1.5})).unwrap()),
                1=>p.board.power_paths.push(serde_json::from_value(serde_json::json!({"id":"supply","name":"Power","nets":["N"],"current_a":2.})).unwrap()),
                _=>p.board.traces[2].id="lt-N-1-1".into(),
            }
            assert!(candidates(&p, &[]).is_empty());
        }
    }
    #[test]
    fn only_complete_capsule_containment_is_a_duplicate() {
        let mut p = Project::default();
        p.board.traces = vec![
            trace("a", (0., 0.), (10., 0.)),
            trace("b", (10., 0.), (0., 0.)),
            trace("c", (3., 0.), (7., 0.)),
        ];
        let c = candidates(&p, &[]);
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(|c| p.board.traces[c.witness].id == "a"));
        p.board.traces[1].y1 = 0.1;
        p.board.traces[1].y2 = 0.1;
        p.board.traces[2].width = 3.;
        assert!(
            candidates(&p, &[]).is_empty(),
            "partial overlap and thicker copper are not removable duplicates"
        );
    }
    #[test]
    fn no_unanchored_or_long_parallel_return_claims() {
        let mut p = returning_branch();
        p.board.vias.clear();
        assert!(branches(&p).is_empty());
        let mut p = returning_branch();
        p.board.traces[2].x2 = 100.;
        p.board.traces[3].x1 = 100.;
        assert!(branches(&p).is_empty());
    }
    #[test]
    fn almost_identical_tracks_never_reference_each_other_as_removable() {
        let mut p = Project::default();
        p.board.traces = vec![
            trace("a", (0., 0.), (10., 0.)),
            trace("b", (0., 0.), (10. + EPS / 2., 0.)),
        ];
        let c = candidates(&p, &[]);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].indices, vec![0]);
        assert_eq!(c[0].witness, 1);
    }
    #[test]
    fn a_single_terminal_fanout_is_not_labeled_a_return_detour() {
        let mut p = returning_branch();
        p.board.traces.truncate(2);
        p.board
            .traces
            .push(trace("fanout", (73., 115.5), (67.375, 117.)));
        assert!(candidates(&p, &[]).is_empty());
    }
}
