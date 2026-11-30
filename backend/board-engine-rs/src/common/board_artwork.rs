//! Portable authored artwork: one world geometry feeds display, DRC and fabrication.
use crate::{
    common::{footprint::resolve_part_geometry, geometry::transform_footprint_point},
    ComponentFootprint,
};
use core_rs::{ArtworkStroke, BoardMaskGraphic, BoardText, Project};
use std::collections::HashMap;

pub fn world_points(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    owner: Option<&str>,
    points: &[[f64; 2]],
) -> Option<Vec<[f64; 2]>> {
    let Some(id) = owner else {
        return Some(points.to_vec());
    };
    let part = project.board.parts.iter().find(|p| p.id == id)?;
    let geom = resolve_part_geometry(&part.footprint_ref, library)?;
    Some(
        points
            .iter()
            .map(|p| {
                let (x, y) = transform_footprint_point(
                    geom.width,
                    geom.height,
                    part.rotation,
                    part.flipped,
                    p[0],
                    p[1],
                );
                [part.x + x, part.y + y]
            })
            .collect(),
    )
}
pub fn physical_layer(project: &Project, owner: Option<&str>, layer: &str) -> String {
    let back = owner
        .and_then(|id| project.board.parts.iter().find(|p| p.id == id))
        .is_some_and(|p| p.layer == "back" || p.flipped);
    if back {
        match layer {
            "front_silkscreen" => "back_silkscreen",
            "back_silkscreen" => "front_silkscreen",
            "front_fab" => "back_fab",
            "back_fab" => "front_fab",
            "front_mask" => "back_mask",
            "back_mask" => "front_mask",
            "front" => "back",
            "back" => "front",
            _ => layer,
        }
        .into()
    } else {
        layer.into()
    }
}
pub fn text_strokes(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    text: &BoardText,
) -> Vec<ArtworkStroke> {
    if text.hidden {
        return Vec::new();
    }
    text.strokes
        .iter()
        .filter_map(|s| {
            Some(ArtworkStroke {
                width: s.width,
                points: world_points(project, library, text.owner_part_id.as_deref(), &s.points)?,
            })
        })
        .collect()
}
pub fn mask_points(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    g: &BoardMaskGraphic,
) -> Option<Vec<[f64; 2]>> {
    world_points(project, library, g.owner_part_id.as_deref(), &g.points)
}
/// Capsules approximate a round-cap mask stroke at <=0.0001 mm sagitta.
pub fn capsule(a: [f64; 2], b: [f64; 2], width: f64) -> Vec<[f64; 2]> {
    let r = width / 2.;
    if r <= 0. {
        return Vec::new();
    }
    let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
    let step = 2. * (1. - (0.001 / r).min(1.)).acos();
    let n = (std::f64::consts::PI / step).ceil().clamp(8., 512.) as usize;
    let mut out = Vec::new();
    for (c, start) in [
        (b, angle - std::f64::consts::FRAC_PI_2),
        (a, angle + std::f64::consts::FRAC_PI_2),
    ] {
        for i in 0..=n {
            let t = start + std::f64::consts::PI * i as f64 / n as f64;
            out.push([c[0] + r * t.cos(), c[1] + r * t.sin()]);
        }
    }
    out
}

pub fn mask_union(openings: &[crate::board::MaskOpening]) -> Vec<crate::board::MaskRegion> {
    use crate::board::{MaskOpening, MaskRegion};
    use i_overlay::{
        core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule},
        i_float::int::point::IntPoint,
    };
    let contours: Vec<Vec<IntPoint<i64>>> = openings
        .iter()
        .map(|o| {
            let points = match o {
                MaskOpening::Rect { x, y, w, h } => {
                    vec![[*x, *y], [x + w, *y], [x + w, y + h], [*x, y + h]]
                }
                MaskOpening::Disc { x, y, r } => (0..128)
                    .map(|i| {
                        let a = std::f64::consts::TAU * i as f64 / 128.;
                        [x + r * a.cos(), y + r * a.sin()]
                    })
                    .collect(),
                MaskOpening::Polygon { points } => points.clone(),
            };
            let mut contour: Vec<_> = points
                .iter()
                .map(|p| {
                    IntPoint::new((p[0] * 1000.).round() as i64, (p[1] * 1000.).round() as i64)
                })
                .collect();
            contour.dedup();
            if contour.first() == contour.last() {
                contour.pop();
            }
            if crate::common::pour_geometry::contour_area2(&contour) < 0 {
                contour.reverse();
            }
            contour
        })
        .filter(|p| p.len() >= 3)
        .collect();
    let mut overlay = Overlay::from_subj(&contours);
    overlay
        .overlay(OverlayRule::Subject, FillRule::NonZero)
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(|shape| {
            let mut rings = shape.into_iter().map(|ring| {
                ring.into_iter()
                    .map(|p| [p.x as f64 / 1000., p.y as f64 / 1000.])
                    .collect()
            });
            MaskRegion {
                outline: rings.next().unwrap(),
                holes: rings.collect(),
            }
        })
        .collect()
}

pub fn validation_issues(project: &Project) -> Vec<core_rs::ValidationIssue> {
    use core_rs::{IssueLocation, ValidationIssue, ValidationSeverity};
    let mut issues = Vec::new();
    let mut ids = std::collections::HashSet::new();
    let mut add = |id: &str, owner: Option<&str>, point: [f64; 2], message: &str| {
        let mut location = IssueLocation::default().with_point(point[0], point[1]);
        if let Some(owner) = owner {
            location = location.with_part(owner);
        }
        issues.push(ValidationIssue{code:"MFG_ARTWORK_INVALID".into(),severity:ValidationSeverity::Error,message:format!("Artwork {id}: {message}"),hint:Some("Repair the authored text/mask geometry; imported vectors are retained without clipping or invented replacements.".into()),location:Some(location),detail:None});
    };
    for text in &project.board.texts {
        if !ids.insert(&text.id)
            || text
                .position
                .iter()
                .chain(text.size.iter())
                .chain([&text.rotation, &text.thickness])
                .any(|v| !v.is_finite())
            || text.strokes.iter().any(|s| {
                s.width <= 0.
                    || !s.width.is_finite()
                    || s.points.len() < 2
                    || s.points.iter().flatten().any(|v| !v.is_finite())
            })
            || (!text.hidden && !text.shown_text.trim().is_empty() && text.strokes.is_empty())
        {
            add(
                &text.id,
                text.owner_part_id.as_deref(),
                text.position,
                "invalid or missing text vector geometry",
            );
        }
        if let Some(id) = &text.owner_part_id {
            if let Some(part) = project.board.parts.iter().find(|p| &p.id == id) {
                if text.role == "reference" && text.shown_text != part.refdes {
                    add(
                        &text.id,
                        Some(id),
                        text.position,
                        "reference text is stale after a part rename",
                    );
                }
            } else {
                add(
                    &text.id,
                    Some(id),
                    text.position,
                    "text owner no longer exists",
                );
            }
        }
    }
    for g in &project.board.mask_graphics {
        if !ids.insert(&g.id)
            || !matches!(g.side.as_str(), "front" | "back")
            || g.points.len() < if g.filled { 3 } else { 2 }
            || g.points.iter().flatten().any(|v| !v.is_finite())
            || !g.width.is_finite()
            || g.width < 0.
            || (!g.filled && g.width <= 0.)
        {
            add(
                &g.id,
                g.owner_part_id.as_deref(),
                g.points.first().copied().unwrap_or([0., 0.]),
                "invalid mask opening geometry",
            );
        }
        if g.owner_part_id
            .as_ref()
            .is_some_and(|id| !project.board.parts.iter().any(|p| &p.id == id))
        {
            add(
                &g.id,
                g.owner_part_id.as_deref(),
                g.points.first().copied().unwrap_or([0., 0.]),
                "mask graphic owner no longer exists",
            );
        }
    }
    issues
}
