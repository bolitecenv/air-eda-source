//! All Boolean operations use the same 0.1 µm grid as the Gerber writer.
use super::{geometry::board_outline_polygon, pour_geometry::contour_area2};
use crate::board::{MaskOpening, RenderMask};
use core_rs::{model::BoardArtwork, Board, Project, ValidationIssue, ValidationSeverity};
use i_overlay::{
    core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule},
    i_float::int::{angle::Angle, point::IntPoint},
    i_shape::int::shape::IntShapes,
    mesh::int::{
        arc::ArcOptions,
        outline::offset::IntOutlineOffset,
        style::{IntLineJoin, IntOutlineStyle},
    },
};
pub type Shapes = IntShapes<i64>;
pub type Pt = IntPoint<i64>;
pub fn pt(x: f64, y: f64) -> Pt {
    Pt::new((x * 1000.).round() as i64, (y * 1000.).round() as i64)
}
pub fn union(s: &Shapes) -> Shapes {
    if s.is_empty() {
        return vec![];
    }
    let mut o = Overlay::from_subj(s);
    o.options.ogc = true;
    o.overlay(OverlayRule::Subject, FillRule::NonZero)
}
pub fn diff(a: &Shapes, b: &Shapes) -> Shapes {
    if b.is_empty() || a.is_empty() {
        return a.clone();
    }
    let mut o = Overlay::from_subj_and_clip(a, b);
    o.options.ogc = true;
    o.overlay(OverlayRule::Difference, FillRule::NonZero)
}
pub fn canonical(mut s: Shapes) -> Shapes {
    for shape in &mut s {
        for (i, c) in shape.iter_mut().enumerate() {
            if (contour_area2(c) > 0) != (i == 0) {
                c.reverse()
            }
        }
    }
    s
}
pub fn offset(s: &Shapes, d: i64) -> Result<Shapes, String> {
    if s.is_empty() {
        return Ok(vec![]);
    }
    let style = IntOutlineStyle::new(d).line_join(IntLineJoin::Round(ArcOptions {
        max_step: Angle::from_bits(1 << 27),
        rotation_precision: 32,
    }));
    canonical(s.clone())
        .outline(&style)
        .map_err(|e| e.to_string())
}
pub fn regions(s: &Shapes) -> Vec<Vec<Vec<[f64; 2]>>> {
    s.iter()
        .map(|shape| {
            shape
                .iter()
                .map(|c| {
                    c.iter()
                        .map(|p| [p.x as f64 / 1000., p.y as f64 / 1000.])
                        .collect()
                })
                .collect()
        })
        .collect()
}
fn ring(v: &[[f64; 2]]) -> Vec<Pt> {
    v.iter().map(|p| pt(p[0], p[1])).collect()
}
pub fn shapes(a: &BoardArtwork) -> Shapes {
    canonical(
        a.regions
            .iter()
            .map(|s| s.iter().map(|c| ring(c)).collect())
            .collect(),
    )
}
pub fn combined(b: &Board, side: &str) -> Shapes {
    union(
        &b.artworks
            .iter()
            .filter(|a| a.side == side && a.valid())
            .flat_map(shapes)
            .collect(),
    )
}
fn disc(x: f64, y: f64, r: f64) -> Vec<Pt> {
    (0..32)
        .map(|i| {
            let t = std::f64::consts::TAU * i as f64 / 32.;
            pt(x + r * 1.005 * t.cos(), y + r * 1.005 * t.sin())
        })
        .collect()
}
pub struct Rules {
    pub allowed: Shapes,
    pub radius: i64,
}
pub fn rules(b: &Board, mask: &[RenderMask], side: &str) -> Result<Rules, String> {
    let pol = b.silkscreen_policy.as_ref();
    let gap = pol.map_or(1.5, |p| p.mask_clearance.max(1.)) * 1000.;
    let edge = pol.map_or(2., |p| p.edge_clearance.max(2.)) * 1000.;
    let radius = (pol.map_or(1.5, |p| p.min_line_width.max(1.5)) * 500.).ceil() as i64;
    let border = board_outline_polygon(b).ok_or("Set a closed board outline first")?;
    let inside = offset(
        &union(&vec![vec![ring(&border)]]),
        -((edge.ceil() as i64) + 5),
    )?;
    let mut blocks = vec![];
    for m in mask.iter().filter(|m| m.side == side) {
        for op in &m.openings {
            let c = match op {
                MaskOpening::Rect { x, y, w, h } => {
                    vec![pt(*x, *y), pt(x + w, *y), pt(x + w, y + h), pt(*x, y + h)]
                }
                MaskOpening::Disc { x, y, r } => disc(*x, *y, *r),
                MaskOpening::Polygon { points } => ring(points),
            };
            blocks.push(vec![c])
        }
        for r in &m.regions {
            let mut s = vec![ring(&r.outline)];
            s.extend(r.holes.iter().map(|c| ring(c)));
            blocks.push(s)
        }
    }
    let layer = format!("{side}_copper");
    for v in &b.vias {
        if v.stack.as_ref().is_some_and(|s| {
            (s.capping == Some(true) && s.filling == Some(true))
                || (s.start_layer != layer && s.end_layer != layer)
        }) {
            continue;
        }
        blocks.push(vec![disc(v.x, v.y, v.drill / 2.)])
    }
    let keepout = offset(&union(&canonical(blocks)), (gap * 1.006).ceil() as i64 + 5)?;
    Ok(Rules {
        allowed: diff(&inside, &keepout),
        radius,
    })
}
pub fn area(s: &Shapes) -> f64 {
    s.iter()
        .map(|shape| {
            shape
                .iter()
                .enumerate()
                .map(|(i, c)| contour_area2(c).abs() as f64 * if i == 0 { 1. } else { -1. })
                .sum::<f64>()
        })
        .sum::<f64>()
        / 2e8
}
// Closing detects disappearing slots. Ignore small round-off at concave corners.
pub fn tight_gap(s: &Shapes, r: i64) -> Result<bool, String> {
    Ok(!gap_regions(s, r)?.is_empty())
}
pub fn gap_regions(s: &Shapes, r: i64) -> Result<Shapes, String> {
    let d = r - 8;
    let closed = offset(&offset(s, d)?, -d - 15)?;
    Ok(diff(&closed, s)
        .into_iter()
        .filter(|part| area(&vec![part.clone()]) > 0.003)
        .collect())
}
pub fn narrow(s: &Shapes, r: i64) -> Result<bool, String> {
    Ok(!thin_regions(s, r)?.is_empty())
}
pub fn thin_regions(s: &Shapes, r: i64) -> Result<Shapes, String> {
    // Opening is distributive over mutually disconnected islands. Avoid
    // intersecting each tiny island with the full board for every preview.
    let d = r - 8;
    let mut bad = vec![];
    for shape in s {
        let island = vec![shape.clone()];
        let opened = offset(&offset(&island, -d)?, d + 15)?;
        let missing = diff(&island, &opened);
        if !missing.is_empty() && (area(&missing) > 0.003 || area(&island) < 0.01) {
            bad.extend(missing);
        }
    }
    Ok(bad)
}
pub fn check(project: &Project, mask: &[RenderMask]) -> Vec<ValidationIssue> {
    let mut issues = vec![];
    let b = &project.board;
    if b.needs_color_print() {
        let errors = b
            .color_silk
            .as_ref()
            .map(|s| s.problems(b.layer_count))
            .unwrap_or_else(|| vec!["invalid"]);
        for problem in errors {
            issues.push(ValidationIssue {
                code: "BOARD_COLOR_SILK".into(),
                severity: ValidationSeverity::Error,
                message: format!("Color silkscreen: {problem}"),
                hint: None,
                location: None,
                detail: None,
            });
        }
    }
    for a in &b.artworks {
        let test = || -> Result<(), String> {
            if !a.valid() {
                return Err("Invalid artwork data".into());
            }
            let r = rules(b, mask, &a.side)?;
            let s = shapes(a);
            if !diff(&s, &r.allowed).is_empty() {
                return Err("Ink outside the printable area or on a mask opening".into());
            }
            if tight_gap(&s, r.radius)? {
                return Err("Silk spacing below minimum".into());
            }
            if narrow(&s, r.radius)? {
                return Err("Silk feature below minimum width".into());
            }
            Ok(())
        };
        if let Err(e) = test() {
            issues.push(ValidationIssue {
                code: "BOARD_SILK_ARTWORK".into(),
                severity: ValidationSeverity::Error,
                message: format!("{}: {e}", a.name),
                hint: Some("Re-preview or reposition the artwork.".into()),
                location: None,
                detail: None,
            })
        }
    }
    issues
}
