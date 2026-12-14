//! Unassigned, part-owned physical copper. Never invent a net or approve a tie.
use crate::{common::board_artwork, ComponentFootprint};
use core_rs::{BoardTrace, IssueLocation, Project, ValidationIssue, ValidationSeverity};
use std::collections::{HashMap, HashSet};

pub fn resolved(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<BoardTrace> {
    project
        .board
        .copper_graphics
        .iter()
        .filter_map(|g| {
            if g.width <= 0. || !g.width.is_finite() {
                return None;
            }
            let p = board_artwork::world_points(
                project,
                library,
                Some(&g.owner_part_id),
                &[g.start, g.end],
            )?;
            if p.iter().flatten().any(|v| !v.is_finite()) {
                return None;
            }
            let part = project
                .board
                .parts
                .iter()
                .find(|p| p.id == g.owner_part_id)?;
            let layer = if part.layer == "back" || part.flipped {
                match g.layer.as_str() {
                    "front_copper" => "back_copper",
                    "back_copper" => "front_copper",
                    other => other,
                }
            } else {
                &g.layer
            };
            Some(BoardTrace {
                bulge: 0.0,
                id: g.id.clone(),
                layer: layer.into(),
                net_name: None,
                width: g.width,
                x1: p[0][0],
                y1: p[0][1],
                x2: p[1][0],
                y2: p[1][1],
            })
        })
        .collect()
}

pub fn validation_issues(project: &Project) -> Vec<ValidationIssue> {
    let mut ids: HashSet<_> = project
        .board
        .traces
        .iter()
        .map(|t| t.id.as_str())
        .chain(project.board.vias.iter().map(|v| v.id.as_str()))
        .collect();
    project.board.copper_graphics.iter().map(|g| {
        let owner = project.board.parts.iter().find(|p|p.id==g.owner_part_id);
        let inner = g.layer.strip_prefix("in").and_then(|s|s.strip_suffix("_copper"))
            .and_then(|s|s.parse::<usize>().ok()).is_some_and(|n|n>0&&n+1<project.board.layer_count);
        let valid = ids.insert(&g.id) && owner.is_some()
            && (matches!(g.layer.as_str(),"front_copper"|"back_copper")||inner)
            && g.width.is_finite() && g.width>0.
            && g.start.iter().chain(g.end.iter()).all(|v|v.is_finite());
        ValidationIssue{
            code:if valid{"MFG_COPPER_GRAPHIC_UNREVIEWED"}else{"MFG_COPPER_GRAPHIC_INVALID"}.into(),
            severity:ValidationSeverity::Error,
            message:format!("Copper graphic {} ({}): {}",g.id,owner.map_or("missing owner",|p|p.refdes.as_str()),
                if valid{"physical copper retained; electrical net/tie semantics remain unapproved"}else{"invalid geometry, layer, owner or duplicate copper ID"}),
            hint:Some("Keep the source copper. Review its intended net connections before manufacturing; no net is inferred or short waived.".into()),
            location:Some(IssueLocation::default().with_part(&g.owner_part_id)),detail:None,
        }
    }).collect()
}

/// A read-only physical view for consumers that already understand straight
/// copper traces. Never write these derived traces back into the saved board.
pub fn physical_board<'a>(
    project: &'a Project,
    library: &HashMap<String, ComponentFootprint>,
) -> std::borrow::Cow<'a, core_rs::Board> {
    if project.board.copper_graphics.is_empty() {
        return std::borrow::Cow::Borrowed(&project.board);
    }
    let mut board = project.board.clone();
    board.traces.extend(resolved(project, library));
    std::borrow::Cow::Owned(board)
}
