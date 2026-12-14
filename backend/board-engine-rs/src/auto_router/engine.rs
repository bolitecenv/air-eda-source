use super::*;
use crate::ComponentFootprint;
use core_rs::Project;
use std::collections::{BTreeSet, HashMap};
pub struct AutorouteOutcome {
    pub nets_routed: usize,
    pub traces_created: usize,
    pub vias_created: usize,
    pub astar_fallbacks: usize,
    pub unrouted_connections: Vec<UnroutedConnection>,
    /// Total copper length of the winning candidate (canvas units).
    pub wirelength: f64,
    /// Optimiser passes actually run before stopping.
    pub iterations: usize,
    /// Copper shorts remaining in the winning candidate (0 = clean).
    pub remaining_shorts: usize,
    pub unresolved_pins: Vec<String>,
    pub skipped_parts: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum RouteMode {
    /// Straight point-to-point tracks (fast, may overlap other copper).
    Direct,
    /// Grid A* that steers around pads and already-placed tracks (single layer).
    Astar,
}

/// Build the same physical transition as A* for an explicitly selected
/// layer pair. Preserve the net's mechanical dimensions for a through via.
pub fn hdi_transfer(
    p: &Project,
    mut candidate: core_rs::BoardVia,
    from: &str,
    to: &str,
) -> Result<core_rs::BoardVia, String> {
    let r = &p.design_rules;
    if let Some(profile) = r.fabrication_profile {
        profile.check(p.board.layer_count, r, p.board.stackup.as_ref())?;
    }
    if r.hdi_steps.is_none() {
        return Ok(candidate);
    }
    let layers = copper_layers(p.board.layer_count);
    let index = |name: &str| {
        layers
            .iter()
            .position(|l| l == name)
            .ok_or_else(|| format!("Unknown copper layer {name}"))
    };
    let (lo, hi, kind) = islands::hdi::transition(r, layers.len(), index(from)?, index(to)?)
        .ok_or("Invalid HDI layer pair or build-up")?;
    if kind != core_rs::ViaKind::Through {
        candidate = islands::hdi::via(
            candidate.id,
            candidate.net_name.as_deref().ok_or("Missing via net")?,
            (candidate.x, candidate.y),
            &layers,
            lo,
            hi,
            kind,
            ViaSpec::from_rules(r).with_stack(p),
        );
    }
    if kind == core_rs::ViaKind::Micro {
        if let Some(depth) = p.board.stackup.as_ref().and_then(|s| s.dielectric_between_mm(&layers[lo], &layers[hi])) {
            if !(0.05..=0.125).contains(&depth) {
                return Err("Laser dielectric outside supported drill range".into());
            }
            if candidate.drill > 1.25 {
                return Err("Stackup exceeds supported HDI laser diameter".into());
            }
        }
    }
    Ok(candidate)
}

/// Resume a dense-board search with an explicit fixed copper prefix.
/// The caller supplies the number of leading traces and vias that must stay
/// fixed. Only the generated suffix is eligible for exchange. Returns the
/// number of search passes executed. Does not regenerate plane stitches.
pub fn refine_generated_routes(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
    fixed_traces: usize,
    fixed_vias: usize,
    progress: &ProgressReporter,
) -> usize {
    if !project.board.diff_pair_constraints.is_empty()
        || !project.board.power_paths.is_empty()
        || fixed_traces > project.board.traces.len()
        || fixed_vias > project.board.vias.len()
        || project.board.traces[fixed_traces..]
            .iter()
            .any(|t| !t.id.starts_with("ar-") && !t.id.starts_with("stitch-"))
        || project.board.vias[fixed_vias..]
            .iter()
            .any(|v| !v.id.starts_with("arv-") && !v.id.starts_with("stitch-"))
    {
        return 0;
    }
    let gaps = crate::common::connectivity::board_connectivity(project, library)
        .open_connections
        .len();
    progress.mark_started(1, gaps, 7);
    if islands::dense::enabled(project) {
        return islands::dense::resume(project, library, fixed_traces, fixed_vias, progress);
    }
    let rounds = islands::finish(
        project,
        library,
        fixed_traces,
        fixed_vias,
        8,
        None,
        progress,
    );
    cleanup::align_joints(project, library, |i, _| i < fixed_traces, progress);
    rounds
}

#[allow(clippy::too_many_arguments)]
pub fn autoroute_project(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
    net_filter: Option<&BTreeSet<String>>,
    layer: &str,
    mode: RouteMode,
    multi_layer: bool,
    optimize: bool,
    max_iterations: usize,
    layer_count: Option<usize>,
    length_targets: Option<&HashMap<String, f64>>,
    progress: &ProgressReporter,
) -> AutorouteOutcome {
    // A route request may not silently change an ordered stack.
    let layer_count = if project.design_rules.fabrication_profile.is_some() || project.board.stackup.is_some() {
        Some(project.board.layer_count)
    } else { layer_count };
    if mode == RouteMode::Astar && project.design_rules.hdi_steps.is_some() {
        if let Some(count) = layer_count {
            project.board.layer_count = count.clamp(2, 20);
        }
        return islands::hdi::route(
            project,
            library,
            net_filter,
            length_targets,
            progress,
            if optimize {
                max_iterations.clamp(1, 8)
            } else {
                1
            },
        );
    }
    // Plane stitching is fixed copper for all remaining nets. Materialize it
    // before grid construction so signal routes keep clearance from the final
    // GND stubs and vias rather than discovering those conflicts afterwards.
    // Only on a blank board may the final search move the stitches created by
    // this call. An existing layout keeps its normal immutable prefix.
    let blank_prefix = (project.board.vias.is_empty()
        && project.board.traces.iter().all(|t| t.net_name.is_none()))
    .then_some(project.board.traces.len());
    stitch_pour_vias(project, library);
    let (routes, unresolved_pins, skipped_parts) = collect_net_routes(project, library, net_filter);

    // Copper stackup size: request override, else the board's layer_count
    // (which the editor Setup panel writes), else the 2-layer default.
    let layers = layer_count
        .or(Some(project.board.layer_count))
        .map(|n| n.clamp(2, 20))
        .unwrap_or(2);
    project.board.layer_count = layers;

    let _ = multi_layer; // the rip-up router always uses both layers when needed
    let use_grid = mode == RouteMode::Astar && !routes.is_empty();
    // `max_iterations` now maps to the number of routing patterns (connection
    // orderings) tried by the optimizer; the best-scoring one is kept.
    let trials = if optimize {
        max_iterations.clamp(1, 8)
    } else {
        1
    };

    let mut kept_traces = collect_kept_traces(project, net_filter);
    let mut kept_vias = collect_kept_vias(project, net_filter);

    // Try a fine component-to-component pass on unconstrained dense boards.
    // A re-route must see only the same retained copper as rip-up and retry.
    let dense = use_grid
        && net_filter.is_none()
        && length_targets.is_none_or(HashMap::is_empty)
        && project.board.diff_pair_constraints.is_empty()
        && project.board.power_paths.is_empty()
        && routes
            .iter()
            .map(|r| r.anchors.len().saturating_sub(1))
            .sum::<usize>()
            >= 200
        && crate::common::geometry::board_outline_polygon(&project.board).is_some();
    let fine = if dense {
        let mut base = project.clone();
        base.board.traces.clone_from(&kept_traces);
        base.board.vias.clone_from(&kept_vias);
        islands::candidate(&base, library, progress)
    } else {
        None
    };
    let used_fine = fine.is_some();
    let (best, iterations, remaining_shorts) = {
        let mut executed = if used_fine { 1 } else { trials };
        let mut cand = if let Some(c) = fine {
            c
        } else if use_grid {
            rip_up_retry_route(
                project,
                library,
                &routes,
                net_filter,
                crate::auto_router::RetryOptions {
                    optimize,
                    max_trials: trials,
                    layer_count: layers,
                },
                length_targets,
                progress,
            )
        } else {
            progress.report(|p| {
                p.running = true;
                p.status = "routing".to_string();
                p.threads = super::parallel::threads();
                p.total_conns = routes.len();
            });
            direct_route_pass(&routes, layer)
        };
        let guarded = used_fine && islands::dense::enabled(project);
        if use_grid && !(guarded && progress.is_cancelled()) {
            progress.report(|p| {
                p.message = "配線を仕上げ中…".to_string();
                p.partial_traces = cand.traces.clone();
                p.partial_vias = cand.vias.clone();
            });
            let eligible = cand.traces.iter().map(|t| t.id.clone()).collect();
            let length_nets = length_targets
                .into_iter()
                .flat_map(|m| m.keys().cloned())
                .collect();
            let mut scratch = project.clone();
            scratch.board.traces = kept_traces.iter().chain(&cand.traces).cloned().collect();
            scratch.board.vias = kept_vias.iter().chain(&cand.vias).cloned().collect();
            let checkpoint = guarded.then(|| scratch.clone());
            let kept_ids: BTreeSet<_> = kept_traces.iter().map(|t| t.id.as_str()).collect();
            let mut eligible: BTreeSet<String> = eligible;
            if guarded {
                scratch.board.traces =
                    cleanup::propose_dense_cleanup(&scratch, library, &eligible, &length_nets);
                eligible = scratch
                    .board
                    .traces
                    .iter()
                    .filter(|t| !kept_ids.contains(t.id.as_str()))
                    .map(|t| t.id.clone())
                    .collect();
            } else {
                let cleaned =
                    super::cleanup::cleanup_routes(&scratch, library, &eligible, &length_nets);
                scratch.board.traces = cleaned;

                eligible = scratch
                    .board
                    .traces
                    .iter()
                    .filter(|t| !kept_ids.contains(t.id.as_str()))
                    .map(|t| t.id.clone())
                    .collect();
                let eligible_vias: BTreeSet<String> =
                    cand.vias.iter().map(|v| v.id.clone()).collect();
                if super::cleanup::collapse_redundant_vias(
                    &mut scratch,
                    library,
                    &mut eligible,
                    &eligible_vias,
                    &length_nets,
                ) {
                    scratch.board.traces =
                        super::cleanup::cleanup_routes(&scratch, library, &eligible, &length_nets);
                    eligible = scratch
                        .board
                        .traces
                        .iter()
                        .filter(|t| !kept_ids.contains(t.id.as_str()))
                        .map(|t| t.id.clone())
                        .collect();
                }
                super::terminal_opt::optimize_terminals(
                    &mut scratch,
                    library,
                    &eligible,
                    &eligible_vias,
                    &length_nets,
                );
            }
            let direct = bridge::close_gaps(&mut scratch, library, &routes, &length_nets);
            let local = bridge::repair_pass(
                &mut scratch,
                library,
                &routes,
                &length_nets,
                Some(&eligible),
            );
            if let Some(updated) = local.or(direct) {
                cand.unrouted_connections = updated;
                cand.fallbacks = cand.unrouted_connections.len();
            }
            if used_fine
                && trials > 1
                && scratch
                    .board
                    .traces
                    .iter()
                    .take(kept_traces.len())
                    .map(|t| &t.id)
                    .eq(kept_traces.iter().map(|t| &t.id))
                && scratch
                    .board
                    .vias
                    .iter()
                    .take(kept_vias.len())
                    .map(|v| &v.id)
                    .eq(kept_vias.iter().map(|v| &v.id))
            {
                executed += islands::finish(
                    &mut scratch,
                    library,
                    kept_traces.len(),
                    kept_vias.len(),
                    trials,
                    blank_prefix,
                    progress,
                );
                if let Some(n) = blank_prefix {
                    if !scratch
                        .board
                        .traces
                        .iter()
                        .take(kept_traces.len())
                        .map(|t| &t.id)
                        .eq(kept_traces.iter().map(|t| &t.id))
                        || !scratch
                            .board
                            .vias
                            .iter()
                            .take(kept_vias.len())
                            .map(|v| &v.id)
                            .eq(kept_vias.iter().map(|v| &v.id))
                    {
                        kept_traces.truncate(n);
                        kept_vias.clear();
                    }
                }
                cand.unrouted_connections =
                    crate::common::connectivity::board_connectivity(&scratch, library)
                        .open_connections
                        .into_iter()
                        .map(|c| UnroutedConnection {
                            net: c.net_name,
                            from: c.from,
                            to: c.to,
                        })
                        .collect();
                cand.fallbacks = cand.unrouted_connections.len();
            }
            let kept_ids: BTreeSet<_> = kept_traces.iter().map(|t| t.id.as_str()).collect();
            if length_nets.is_empty() {
                cleanup::align_joints(
                    &mut scratch,
                    library,
                    |_, id| kept_ids.contains(id),
                    progress,
                );
            }
            if let Some(checkpoint) = checkpoint {
                islands::dense::finalize(
                    &checkpoint,
                    &mut scratch,
                    library,
                    &routes,
                    kept_traces.len(),
                    kept_vias.len(),
                    progress,
                );
                cand.unrouted_connections =
                    crate::common::connectivity::board_connectivity(&scratch, library)
                        .open_connections
                        .into_iter()
                        .map(|c| UnroutedConnection {
                            net: c.net_name,
                            from: c.from,
                            to: c.to,
                        })
                        .collect();
                cand.fallbacks = cand.unrouted_connections.len();
            }
            let kept_via_ids: BTreeSet<_> = kept_vias.iter().map(|v| v.id.as_str()).collect();
            cand.vias = scratch
                .board
                .vias
                .into_iter()
                .filter(|v| !kept_via_ids.contains(v.id.as_str()))
                .collect();
            cand.traces = scratch
                .board
                .traces
                .into_iter()
                .filter(|t| !kept_ids.contains(t.id.as_str()))
                .collect();
            cand.wirelength = cand
                .traces
                .iter()
                .map(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1))
                .sum();
        }
        let shorts = score_candidate(project, library, &kept_traces, &kept_vias, &cand).1;
        (cand, executed, shorts)
    };

    // Apply the winning candidate: replace routed-net traces/vias, keep the rest.
    let RouteCandidate {
        traces,
        vias,
        fallbacks,
        unrouted_connections,
        wirelength,
        nets_routed: attempted_net_count,
    } = best;
    let traces_created = traces.len();
    let mut vias_created = vias.len();
    project.board.traces = kept_traces;
    project.board.traces.extend(traces);
    project.board.vias = kept_vias;
    project.board.vias.extend(vias);

    // Stitch poured-net pads that sit on the opposite layer from their plane
    // (e.g. a front SMD GND pad over a back GND plane) down to the plane with a
    // via — otherwise the plane never reaches them.
    // The fine pass has already connected and verified the stitched
    // copper. Regenerating stitches here could remove an attachment.
    if !used_fine {
        vias_created += stitch_pour_vias(project, library);
    }

    // A candidate's counter is the number attempted, even if the final
    // clearance guard dropped every connection. Report actual endpoint
    // connectivity of the selected nets after all copper has been applied.
    let attempted: BTreeSet<_> = routes.iter().map(|route| route.name.as_str()).collect();
    let nets_routed = crate::common::connectivity::board_connectivity(project, library)
        .nets
        .iter()
        .filter(|net| {
            attempted.contains(net.net_name.as_str())
                && net.required_segments > 0
                && net.connected_segments == net.required_segments
        })
        .count();
    debug_assert!(nets_routed <= attempted_net_count);

    AutorouteOutcome {
        nets_routed,
        traces_created,
        vias_created,
        astar_fallbacks: fallbacks,
        unrouted_connections,
        wirelength,
        iterations,
        remaining_shorts,
        unresolved_pins,
        skipped_parts,
    }
}

#[cfg(test)]
mod profile_tests {
    use super::*;
    use core_rs::fabrication::{FabricationProfile, Finish};
    #[test]
    fn interactive_and_search_lasers_use_the_same_stack_depth() {
        let mut project = Project::new("profile");
        project.initialize_fabrication(FabricationProfile {
            layer_count: 4, hdi_steps: 1, finish: Finish::ENIG, thickness_mm: None,
        }).unwrap();
        let mut layers = vec![];
        for (i, layer) in copper_layers(4).iter().enumerate() {
            if i > 0 {
                layers.push(serde_json::json!({"kind":"core","name":"insulator",
                    "thickness_mm":if i == 2 {0.6} else {0.1125}}));
            }
            layers.push(serde_json::json!({"name":layer,"kind":"copper",
                "copper_layer":layer, "thickness_mm":0.035}));
        }
        project.board.stackup = Some(serde_json::from_value(serde_json::json!({
            "layers":layers, "copper_finish":"ENIG"
        })).unwrap());
        let v = serde_json::from_value(serde_json::json!({"id":"laser","net_name":"D",
            "x":10,"y":10,"diameter":6,"drill":3})).unwrap();
        let via = hdi_transfer(&project, v, "front_copper","in1_copper").unwrap();
        let spec = ViaSpec::from_rules(&project.design_rules).with_stack(&project);
        assert_eq!(via.drill, 1.13);
        assert_eq!((via.drill,via.diameter),(spec.laser_drill,spec.laser_land()));
        assert!(via.stack.unwrap().filling.unwrap());
    }
}
