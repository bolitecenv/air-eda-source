use super::*;
use crate::ComponentFootprint;
use core_rs::Project;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
#[derive(Debug, Deserialize)]
pub struct LengthMatchRequest {
    /// Batch mode. Each path lists its tunable net followed by any
    /// fixed series sections. Targets are computed before moving copper.
    #[serde(default)]
    pub dense_groups: Option<Vec<Vec<Vec<String>>>>,
    /// Only simplify existing routes at their current individual lengths.
    #[serde(default)]
    pub reconstruct_only: bool,
    /// Rebuild both meander approaches using cubic splines at fixed length.
    #[serde(default)]
    pub bezier: bool,
    /// Restrict length-matching to these nets; when omitted, every routed net
    /// in the project is matched to the group's longest.
    pub nets: Option<Vec<String>>,
    /// Target length (canvas units, 10 = 1 mm). When omitted, the longest
    /// routed net in the group is used as the target.
    pub target: Option<f64>,
    /// Length tolerance (canvas units); nets within target ± tolerance are left
    /// alone. Default 5 (0.5 mm).
    pub tolerance: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct LengthMatchNetResult {
    pub net: String,
    pub before: f64,
    pub after: f64,
    pub traces_added: usize,
    pub target: f64,
}

#[derive(Debug, Serialize)]
pub struct LengthMatchResponse {
    pub target: f64,
    pub tolerance: f64,
    pub nets_matched: usize,
    pub traces_added: usize,
    pub results: Vec<LengthMatchNetResult>,
}

#[derive(Debug, Serialize)]
pub struct DiffPairMatchResult {
    pub base: String,
    pub plus: String,
    pub minus: String,
    pub before_plus: f64,
    pub after_plus: f64,
    pub before_minus: f64,
    pub after_minus: f64,
    pub traces_added: usize,
}

#[derive(Debug, Deserialize)]
pub struct DiffPairMatchRequest {
    /// Flat manual net-name list; the server pairs entries [0,1], [2,3], … .
    #[serde(default)]
    pub manual_names: Vec<String>,
    /// Shorten the natural longest-net target by this many canvas units.
    #[serde(default)]
    pub offset: f64,
    #[serde(default = "default_diff_pair_tolerance")]
    pub tolerance: f64,
}

fn default_diff_pair_tolerance() -> f64 {
    5.0
}

#[derive(Debug, Serialize)]
pub struct DiffPairMatchResponse {
    pub results: Vec<DiffPairMatchResult>,
    pub board: core_rs::Board,
}

pub fn resolve_diff_pairs(
    project: &Project,
    manual_names: &[String],
) -> Vec<(String, String, String)> {
    let mut nets = BTreeSet::new();
    for trace in &project.board.traces {
        if let Some(net) = &trace.net_name {
            nets.insert(net.clone());
        }
    }
    // Explicit board constraints take precedence over naming conventions.
    let mut pairs = project
        .board
        .diff_pair_constraints
        .iter()
        .filter(|pair| nets.contains(&pair.plus_net) && nets.contains(&pair.minus_net))
        .map(|pair| {
            (
                pair.id.clone(),
                pair.plus_net.clone(),
                pair.minus_net.clone(),
            )
        })
        .collect::<Vec<_>>();
    let suffixes = [
        ("_P", "_N"),
        ("_p", "_n"),
        ("_+", "_-"),
        ("+", "-"),
        ("P", "N"),
        ("p", "n"),
    ];
    let mut used = pairs
        .iter()
        .flat_map(|(_, plus, minus)| [plus.clone(), minus.clone()])
        .collect::<BTreeSet<_>>();
    for plus in &nets {
        if used.contains(plus) {
            continue;
        }
        for (plus_suffix, minus_suffix) in suffixes {
            if plus_suffix.len() == 1 && plus.len() <= 3 {
                continue;
            }
            let Some(base) = plus.strip_suffix(plus_suffix) else {
                continue;
            };
            if base.is_empty() {
                continue;
            }
            let minus = format!("{base}{minus_suffix}");
            if minus != *plus && nets.contains(&minus) && !used.contains(&minus) {
                pairs.push((base.to_string(), plus.clone(), minus.clone()));
                used.insert(plus.clone());
                used.insert(minus);
                break;
            }
        }
    }
    for names in manual_names.as_chunks::<2>().0 {
        let (plus, minus) = (&names[0], &names[1]);
        if plus == minus || used.contains(plus) || used.contains(minus) {
            continue;
        }
        if nets.contains(plus) && nets.contains(minus) {
            pairs.push((format!("{plus}~{minus}"), plus.clone(), minus.clone()));
            used.insert(plus.clone());
            used.insert(minus.clone());
        }
    }
    pairs
}

#[derive(Debug, Deserialize)]
pub struct LengthTunePreviewRequest {
    #[serde(default)]
    pub meander: MeanderSettings,
    pub x: f64,
    pub y: f64,
    pub target: f64,
    pub tolerance: f64,
    #[serde(default)]
    pub trace_id: Option<String>,
    /// Layers visible in the editor when the initial pointer selection happens.
    #[serde(default)]
    pub visible_layers: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
pub struct LengthTuneCommitRequest {
    #[serde(default)]
    pub meander: MeanderSettings,
    pub trace_id: String,
    pub x: f64,
    pub y: f64,
    pub target: f64,
    pub tolerance: f64,
}

#[derive(Debug, Serialize)]
pub struct LengthTuneRunResponse {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

#[derive(Debug, Serialize)]
pub struct LengthTunePreviewResponse {
    pub source_trace_id: String,
    pub net: String,
    pub layer: String,
    pub width: f64,
    pub run: LengthTuneRunResponse,
    pub points: Vec<[f64; 2]>,
    pub teeth: usize,
    pub amplitude: f64,
    pub full_len: f64,
    pub run_len: f64,
    pub net_len: f64,
    pub delta: f64,
    pub horizontal: bool,
}

#[derive(Debug, Serialize)]
pub struct LengthTuneCommitResponse {
    #[serde(flatten)]
    pub preview: LengthTunePreviewResponse,
    pub board: core_rs::Board,
}

pub fn length_tune_response(
    run: LengthTuneRun,
    geometry: MeanderGeometry,
) -> LengthTunePreviewResponse {
    LengthTunePreviewResponse {
        source_trace_id: run.trace_id,
        net: run.net,
        layer: run.layer,
        width: run.width,
        run: LengthTuneRunResponse {
            x0: run.run.x0,
            y0: run.run.y0,
            x1: run.run.x1,
            y1: run.run.y1,
        },
        points: geometry.points.into_iter().map(|(x, y)| [x, y]).collect(),
        teeth: geometry.teeth,
        amplitude: geometry.amplitude,
        full_len: geometry.full_len,
        run_len: geometry.run_len,
        net_len: geometry.net_len,
        delta: geometry.delta,
        horizontal: geometry.horizontal,
    }
}

pub fn compute_match_lengths(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
    nets: &[String],
    target: Option<f64>,
    tolerance: f64,
) -> LengthMatchResponse {
    let lc = project.board.layer_count.clamp(2, 20);
    let matched = match_lengths(project, library, nets, target, tolerance, lc);
    let results: Vec<LengthMatchNetResult> = matched
        .iter()
        .map(|r| LengthMatchNetResult {
            net: r.net.clone(),
            before: r.before,
            after: r.after,
            traces_added: r.traces_added,
            target: r.target,
        })
        .collect();
    let target_len = results
        .first()
        .map(|r| r.target)
        .unwrap_or_else(|| net_group_target(project, nets));

    let nets_matched = results.iter().filter(|r| r.traces_added > 0).count();
    let traces_added = results.iter().map(|r| r.traces_added).sum();
    LengthMatchResponse {
        target: target_len,
        tolerance,
        nets_matched,
        traces_added,
        results,
    }
}
pub fn compute_diff_pairs(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
    request: DiffPairMatchRequest,
) -> Result<DiffPairMatchResponse, String> {
    if !request.offset.is_finite() || !request.tolerance.is_finite() || request.tolerance < 0. {
        return Err("invalid differential tuning parameters".into());
    }
    let pairs = resolve_diff_pairs(project, &request.manual_names);
    if pairs.is_empty() {
        return Err("no differential pairs found".to_string());
    }
    // The stackup is board state, not a client routing preference.  A request
    // cannot tune a pair against a different number of copper layers.
    let layer_count = project.board.layer_count.clamp(2, 20);
    let mut results = Vec::new();
    for (base, plus, minus) in pairs {
        let before_plus = net_total_length(project, &plus);
        let before_minus = net_total_length(project, &minus);
        let target = (before_plus.max(before_minus) - request.offset).max(10.0);
        let matched = match_lengths(
            project,
            library,
            &[plus.clone(), minus.clone()],
            Some(target),
            request.tolerance,
            layer_count,
        );
        let find = |net: &str, before: f64| {
            matched
                .iter()
                .find(|result| result.net == net)
                .map(|result| (result.after, result.traces_added))
                .unwrap_or((before, 0))
        };
        let (after_plus, plus_added) = find(&plus, before_plus);
        let (after_minus, minus_added) = find(&minus, before_minus);
        results.push(DiffPairMatchResult {
            base,
            plus,
            minus,
            before_plus,
            after_plus,
            before_minus,
            after_minus,
            traces_added: plus_added + minus_added,
        });
    }
    let board = project.board.clone();
    Ok(DiffPairMatchResponse { results, board })
}
