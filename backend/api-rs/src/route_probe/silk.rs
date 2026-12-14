//! Authored legend uses physical drill holes on both sides, matching native DRC.
use super::*;
use crate::common::{board_artwork, board_graphics::silk_side};
use std::collections::HashSet;

pub(super) const MIN_HOLE_CLEARANCE: f64 = 1.5; // canvas = 0.15 mm

pub(super) fn resolve(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Result<Vec<BoardTrace>, String> {
    let mut strokes: Vec<_> = project
        .board
        .traces
        .iter()
        .filter(|t| silk_side(&t.layer).is_some())
        .cloned()
        .collect();
    for text in &project.board.texts {
        let layer =
            board_artwork::physical_layer(project, text.owner_part_id.as_deref(), &text.layer);
        if text.hidden || silk_side(&layer).is_none() {
            continue;
        }
        let resolved = board_artwork::text_strokes(project, library, text);
        if resolved.len() != text.strokes.len()
            || (!text.shown_text.trim().is_empty() && resolved.is_empty())
            || resolved.iter().any(|s| s.points.len() < 2)
        {
            return Err(format!("unresolved authored silkscreen text: {}", text.id));
        }
        for (i, stroke) in resolved.iter().enumerate() {
            for (j, points) in stroke.points.windows(2).enumerate() {
                strokes.push(BoardTrace {
                    bulge: 0.0,
                    id: format!("{}-s{i}-{j}", text.id),
                    layer: layer.clone(),
                    net_name: None,
                    width: stroke.width,
                    x1: points[0][0],
                    y1: points[0][1],
                    x2: points[1][0],
                    y2: points[1][1],
                });
            }
        }
    }
    validate(&strokes)?;
    Ok(strokes)
}

pub(super) fn validate(strokes: &[BoardTrace]) -> Result<(), String> {
    let mut ids = HashSet::new();
    for t in strokes {
        if !ids.insert(&t.id)
            || t.id.trim().is_empty()
            || silk_side(&t.layer).is_none()
            || t.net_name.is_some()
            || !valid_point([t.x1, t.y1])
            || !valid_point([t.x2, t.y2])
            || !t.width.is_finite()
            || t.width <= 0.
            || t.width > 1e6
        {
            return Err(format!(
                "invalid or duplicate authored silkscreen stroke: {}",
                t.id
            ));
        }
    }
    Ok(())
}

pub(super) fn rows(
    strokes: &[BoardTrace],
    point: Point,
    drill: f64,
) -> Vec<(f64, String, usize, f64)> {
    strokes
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let exclusion = drill / 2. + t.width / 2. + MIN_HOLE_CLEARANCE;
            (
                distance(point, [t.x1, t.y1], [t.x2, t.y2]) - exclusion,
                t.id.clone(),
                i,
                exclusion,
            )
        })
        .collect()
}
