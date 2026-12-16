//! Authored board legend must survive rendering/export, or fail DRC explicitly.
//! Unlike optional library outlines it must never be silently clipped away.
use super::{footprint::resolve_board_pads, geometry::*};
use crate::{
    board::{build_project_mask, MaskOpening, RenderMask},
    ComponentFootprint,
};
use core_rs::{IssueLocation, Project, ValidationIssue, ValidationSeverity};
use std::collections::HashMap;

pub fn silk_side(layer: &str) -> Option<&'static str> {
    match layer {
        "front_silkscreen" => Some("front"),
        "back_silkscreen" => Some("back"),
        _ => None,
    }
}

/// Board units (10 per mm). A missing policy uses the legacy legend minimum.
pub fn legend_min_width(board: &core_rs::Board) -> f64 {
    board.silkscreen_policy.as_ref().map_or(1.5, |p| p.min_line_width)
}

/// Compact preview ledger: avoid returning thousands of font segments.
pub fn silk_summary(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> serde_json::Value {
    let pads = resolve_board_pads(project, library);
    let silk = crate::board::build_board_silk(project, library, &pads);
    let authored: std::collections::HashSet<_> = project
        .board
        .traces
        .iter()
        .filter(|t| silk_side(&t.layer).is_some())
        .map(|t| t.id.as_str())
        .collect();
    let mut parts = std::collections::BTreeMap::<String, usize>::new();
    let mut widths = Vec::<f64>::new();
    let mut authored_segments = 0;
    for stroke in silk {
        widths.push(stroke.width / 10.0);
        if authored.contains(stroke.part_id.as_str()) {
            authored_segments += stroke.points.len().saturating_sub(1);
        } else {
            *parts
                .entry(format!("{}:{}", stroke.side, stroke.part_id))
                .or_default() += stroke.points.len().saturating_sub(1);
        }
    }
    widths.sort_by(f64::total_cmp);
    widths.dedup();
    serde_json::json!({ "authored_segments": authored_segments,
        "library_segments": parts.values().sum::<usize>(),
        "library_segments_by_part": parts, "line_widths_mm": widths })
}

pub fn authored_silk_drc(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<ValidationIssue> {
    let mask = build_project_mask(project, library, &resolve_board_pads(project, library));
    let mut issues = super::silk_art::check(project, &mask);
    issues.extend(legend_drc(project, library, &mask, None));
    issues
}

/// Validate a proposed text in isolation using the same policy as full board DRC.
/// A preview must not report errors from unrelated existing legends.
pub fn legend_drc(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    mask: &[RenderMask],
    candidate: Option<&core_rs::BoardText>,
) -> Vec<ValidationIssue> {
    let outline = board_outline_polygon(&project.board);
    let mut issues = Vec::new();
    if project
        .board
        .soldermask_expansion
        .is_some_and(|v| !v.is_finite() || v < 0.0)
    {
        issues.push(ValidationIssue {
            detail: None,
            code: "BOARD_SOLDERMASK_EXPANSION_INVALID".into(),
            severity: ValidationSeverity::Error,
            message: "Solder-mask expansion must be finite and nonnegative".into(),
            hint: Some("Use set_board_soldermask_expansion; null restores 0.05 mm".into()),
            location: None,
        });
        return issues;
    }
    for (path, setting) in &project.board.part_soldermask_expansions {
        let matching: Vec<_> = project
            .board
            .parts
            .iter()
            .filter(|p| {
                p.component_path
                    .as_ref()
                    .is_some_and(|v| v.to_string() == *path)
            })
            .collect();
        if !setting.expansion.is_finite()
            || setting.expansion < 0.0
            || matching.len() != 1
            || matching[0].footprint_ref != setting.footprint_ref
        {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_SOLDERMASK_EXPANSION_INVALID".into(),
                severity: ValidationSeverity::Error,
                message: format!("Part solder-mask setting is invalid or stale: {path}"),
                hint: Some(
                    "Remove or re-review the part-specific setting for its current footprint"
                        .into(),
                ),
                location: None,
            });
        }
    }
    let policy = project.board.silkscreen_policy.as_ref();
    if policy.is_some_and(|p| !p.is_valid()) {
        issues.push(ValidationIssue {
            detail: None,
            code: "BOARD_SILK_POLICY_INVALID".into(),
            severity: ValidationSeverity::Error,
            message: "Invalid saved silkscreen policy".into(),
            hint: None,
            location: None,
        });
        return issues;
    }
    let min_width = legend_min_width(&project.board);
    let min_mask = policy.map_or(1.0, |p| p.mask_clearance);
    let min_edge = policy.map_or(2.0, |p| p.edge_clearance);
    let mut authored = if candidate.is_some() { Vec::new() } else { project.board.traces.clone() };
    let mut text_locations = HashMap::<String, (String, Option<String>)>::new();
    for text in candidate.map(std::slice::from_ref).unwrap_or(&project.board.texts) {
        let layer = crate::common::board_artwork::physical_layer(
            project,
            text.owner_part_id.as_deref(),
            &text.layer,
        );
        if silk_side(&layer).is_none() {
            continue;
        }
        for (i, stroke) in crate::common::board_artwork::text_strokes(project, library, text)
            .iter()
            .enumerate()
        {
            for (j, pair) in stroke.points.windows(2).enumerate() {
                let id = format!("{}-s{i}-{j}", text.id);
                text_locations.insert(id.clone(), (text.id.clone(), text.owner_part_id.clone()));
                authored.push(core_rs::BoardTrace {
                    bulge: 0.0,
                    id,
                    layer: layer.clone(),
                    net_name: None,
                    width: stroke.width,
                    x1: pair[0][0],
                    y1: pair[0][1],
                    x2: pair[1][0],
                    y2: pair[1][1],
                });
            }
        }
    }
    let mut thin_texts = std::collections::HashSet::new();
    for t in &authored {
        let Some(side) = silk_side(&t.layer) else {
            continue;
        };
        let a = (t.x1, t.y1);
        let b = (t.x2, t.y2);
        let mut add = |code: &str, message: String| {
            issues.push(ValidationIssue {
                detail: None,
                code: code.into(),
                severity: ValidationSeverity::Error,
                message,
                hint: Some(format!(
                    "Use legend width >={:.3} mm, mask gap >={:.3} mm, and edge gap >={:.3} mm",
                    min_width / 10.0,
                    min_mask / 10.0,
                    min_edge / 10.0
                )),
                location: Some(
                    IssueLocation::default()
                        .with_trace(&t.id)
                        .with_point(t.x1, t.y1),
                ),
            })
        };
        if t.net_name.is_some()
            || ![t.width, t.x1, t.y1, t.x2, t.y2]
                .iter()
                .all(|x| x.is_finite())
            || t.width < min_width - 1e-6
        {
            // One editable width controls all glyph segments. Report that defect
            // once per text, retaining the first location and all unrelated errors.
            let mut id = &t.id;
            if t.width < min_width - 1e-6 && t.net_name.is_none()
                && [t.width, t.x1, t.y1, t.x2, t.y2].iter().all(|v| v.is_finite())
            {
                if let Some((text_id, _)) = text_locations.get(&t.id) {
                    if !thin_texts.insert(text_id) {
                        continue;
                    }
                    id = text_id;
                }
            }
            add("BOARD_SILK_INVALID",format!("Authored legend {} needs finite geometry, width >={:.3} mm, and no electrical net",id,min_width/10.0));
            continue;
        }
        if outline.as_ref().is_none_or(|o| {
            !point_in_polygon(a.0, a.1, o)
                || !point_in_polygon(b.0, b.1, o)
                || segment_polygon_boundary_distance(a, b, o) - t.width / 2.0 < min_edge - 1e-6
        }) {
            add(
                "BOARD_SILK_EDGE",
                format!(
                    "Authored legend {} lacks {:.3} mm board-edge clearance",
                    t.id,
                    min_edge / 10.0
                ),
            );
        }
        let minimum = mask_gap_within(mask, side, [a.0, a.1], [b.0, b.1], t.width, min_mask);
        if minimum < min_mask - 1e-6 {
            add(
                "BOARD_SILK_MASK_CLEARANCE",
                format!(
                    "Authored legend {} is {:.4} mm from a {} mask opening (minimum {:.3} mm)",
                    t.id,
                    minimum / 10.0,
                    side,
                    min_mask / 10.0
                ),
            );
        }
        let hole_gap = via_hole_gap_within(&project.board, [a.0, a.1], [b.0, b.1], t.width, 1.5);
        // Physical holes need a stable rule independent of whether the board
        // opts into optional-library-outline clipping.
        if hole_gap < 1.5 - 1e-6 {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_SILK_HOLE_CLEARANCE".into(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Authored legend {} is {:.4} mm from a via drill (minimum 0.150 mm)",
                    t.id,
                    hole_gap / 10.0,
                ),
                hint: Some("Move the legend at least 0.150 mm from physical via holes".into()),
                location: Some(
                    IssueLocation::default()
                        .with_trace(&t.id)
                        .with_point(t.x1, t.y1),
                ),
            });
        }
    }
    for issue in &mut issues {
        if let Some(location) = issue.location.as_mut() {
            if let Some((_, owner)) = location
                .trace_id
                .as_ref()
                .and_then(|id| text_locations.get(id))
            {
                location.trace_id = None;
                location.part_id = owner.clone();
            }
        }
    }
    issues
}

/// Tented vias still contain physical drill holes and cannot carry legend ink.
pub fn via_hole_gap(board: &core_rs::Board, a: [f64; 2], b: [f64; 2], width: f64) -> f64 {
    board
        .vias
        .iter()
        .map(|via| {
            point_segment_distance(via.x, via.y, a[0], a[1], b[0], b[1])
                - via.drill / 2.0
                - width / 2.0
        })
        .fold(f64::INFINITY, f64::min)
}

/// `via_hole_gap` where only a gap at or below `limit` matters: exact
/// whenever the true gap is at most `limit`, otherwise some value above it.
/// Far vias are skipped on a bounding-box bound instead of measured.
pub fn via_hole_gap_within(
    board: &core_rs::Board,
    a: [f64; 2],
    b: [f64; 2],
    width: f64,
    limit: f64,
) -> f64 {
    let ink = segment_box(a, b);
    board
        .vias
        .iter()
        .filter(|via| {
            !beyond_reach(
                box_gap(ink, [via.x, via.y, via.x, via.y]) - via.drill / 2.0 - width / 2.0,
                limit,
            )
        })
        .map(|via| {
            point_segment_distance(via.x, via.y, a[0], a[1], b[0], b[1])
                - via.drill / 2.0
                - width / 2.0
        })
        .fold(f64::INFINITY, f64::min)
}

/// `mask_gap` where only a gap at or below `limit` matters: exact whenever
/// the true gap is at most `limit`, otherwise some value above it. Far
/// openings are skipped on a bounding-box bound instead of measured.
pub fn mask_gap_within(
    mask: &[RenderMask],
    side: &str,
    a: [f64; 2],
    b: [f64; 2],
    width: f64,
    limit: f64,
) -> f64 {
    let ink = segment_box(a, b);
    mask.iter()
        .filter(|m| m.side == side)
        .flat_map(|m| &m.openings)
        .filter(|opening| !beyond_reach(box_gap(ink, opening_box(opening)) - width / 2.0, limit))
        .map(|opening| opening_gap(opening, a, b) - width / 2.0)
        .fold(f64::INFINITY, f64::min)
}

/// Axis-aligned bounds of a mask opening's window; the whole plane for one
/// whose bounds are not plain (so it is never skipped).
fn opening_box(opening: &MaskOpening) -> [f64; 4] {
    const ALL: [f64; 4] = [
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::INFINITY,
    ];
    match opening {
        MaskOpening::Rect { x, y, w, h } if *w >= 0.0 && *h >= 0.0 => [*x, *y, x + w, y + h],
        MaskOpening::Disc { x, y, r } if *r >= 0.0 => [x - r, y - r, x + r, y + r],
        MaskOpening::Polygon { points } if !points.is_empty() => points.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |b, p| {
                [
                    b[0].min(p[0]),
                    b[1].min(p[1]),
                    b[2].max(p[0]),
                    b[3].max(p[1]),
                ]
            },
        ),
        _ => ALL,
    }
}

/// Centreline distance from segment `a`–`b` to one mask window (0 inside).
fn opening_gap(opening: &MaskOpening, a: [f64; 2], b: [f64; 2]) -> f64 {
    match opening {
        MaskOpening::Rect { x, y, w, h } => segment_rect_distance(
            (a[0], a[1]),
            (b[0], b[1]),
            x + w / 2.0,
            y + h / 2.0,
            w / 2.0,
            h / 2.0,
        ),
        MaskOpening::Disc { x, y, r } => point_segment_distance(*x, *y, a[0], a[1], b[0], b[1]) - r,
        MaskOpening::Polygon { points } => {
            if point_in_polygon(a[0], a[1], points) || point_in_polygon(b[0], b[1], points) {
                0.
            } else {
                segment_polygon_boundary_distance((a[0], a[1]), (b[0], b[1]), points)
            }
        }
    }
}

/// Signed edge gap to actual exported mask windows, including plated pads on both sides.
pub fn mask_gap(mask: &[RenderMask], side: &str, a: [f64; 2], b: [f64; 2], width: f64) -> f64 {
    mask.iter()
        .filter(|m| m.side == side)
        .flat_map(|m| &m.openings)
        .map(|opening| opening_gap(opening, a, b) - width / 2.0)
        .fold(f64::INFINITY, f64::min)
}

/// Independent mask and board-edge gaps, in canvas units.
pub struct SilkClearances {
    pub mask: f64,
    pub edge: f64,
}

/// Keep the printable intervals of an optional library line. Rejecting a whole
/// line for one local collision can erase nearly all outlines on a dense PCB.
/// Obstacles are expanded by the ink radius and the saved clearance; mask
/// rectangles use a conservative square-corner envelope. Authored legend and
/// closed orientation marks are handled separately and are never fragmented.
pub fn clip_library_silk_segment(
    board: &core_rs::Board,
    mask: &[RenderMask],
    side: &str,
    outline: &[[f64; 2]],
    [a, b]: [[f64; 2]; 2],
    width: f64,
    SilkClearances {
        mask: clearance,
        edge: edge_clearance,
    }: SilkClearances,
) -> Vec<[[f64; 2]; 2]> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let length = d[0].hypot(d[1]);
    if length < 1e-9 || outline.len() < 3 {
        return Vec::new();
    }
    let mut blocked = Vec::<(f64, f64)>::new();
    // More than half a 0.0001 mm export grid diagonal plus aperture rounding.
    let guard = 0.002;
    let radius = width / 2.0 + clearance + guard;
    let rect_interval = |start: [f64; 2], delta: [f64; 2], lo: [f64; 2], hi: [f64; 2]| {
        let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
        for axis in 0..2 {
            if delta[axis].abs() < 1e-12 {
                if start[axis] < lo[axis] || start[axis] > hi[axis] {
                    return None;
                }
            } else {
                let t0 = (lo[axis] - start[axis]) / delta[axis];
                let t1 = (hi[axis] - start[axis]) / delta[axis];
                enter = enter.max(t0.min(t1));
                leave = leave.min(t0.max(t1));
                if enter > leave {
                    return None;
                }
            }
        }
        Some((enter, leave))
    };
    let disc_interval = |center: [f64; 2], r: f64| {
        let v = [a[0] - center[0], a[1] - center[1]];
        let dot = v[0] * d[0] + v[1] * d[1];
        let aa = length * length;
        let discriminant = dot * dot - aa * (v[0] * v[0] + v[1] * v[1] - r * r);
        if discriminant < 0.0 {
            return None;
        }
        let root = discriminant.sqrt();
        let enter = ((-dot - root) / aa).max(0.0);
        let leave = ((-dot + root) / aa).min(1.0);
        (enter <= leave).then_some((enter, leave))
    };
    for opening in mask
        .iter()
        .filter(|m| m.side == side)
        .flat_map(|m| &m.openings)
    {
        let interval = match opening {
            MaskOpening::Rect { x, y, w, h } => rect_interval(
                a,
                d,
                [x - radius, y - radius],
                [x + w + radius, y + h + radius],
            ),
            MaskOpening::Disc { x, y, r } => disc_interval([*x, *y], r + radius),
            MaskOpening::Polygon { points } => {
                let mut cuts = vec![0., 1.];
                for (p, q) in points
                    .iter()
                    .zip(points.iter().cycle().skip(1))
                    .take(points.len())
                {
                    let e = [q[0] - p[0], q[1] - p[1]];
                    let len = e[0].hypot(e[1]);
                    if len < 1e-9 {
                        continue;
                    }
                    let local = |v: [f64; 2]| {
                        [
                            (v[0] * e[0] + v[1] * e[1]) / len,
                            (-v[0] * e[1] + v[1] * e[0]) / len,
                        ]
                    };
                    if let Some(interval) = rect_interval(
                        local([a[0] - p[0], a[1] - p[1]]),
                        local(d),
                        [0., -radius],
                        [len, radius],
                    ) {
                        blocked.push(interval);
                        cuts.extend([interval.0, interval.1]);
                    }
                    if let Some(interval) = disc_interval(*p, radius) {
                        blocked.push(interval);
                    }
                    let cross = d[0] * e[1] - d[1] * e[0];
                    if cross.abs() > 1e-12 {
                        let t = ((p[0] - a[0]) * e[1] - (p[1] - a[1]) * e[0]) / cross;
                        let u = ((p[0] - a[0]) * d[1] - (p[1] - a[1]) * d[0]) / cross;
                        if (0. ..=1.).contains(&t) && (0. ..=1.).contains(&u) {
                            cuts.push(t);
                        }
                    }
                }
                cuts.sort_by(f64::total_cmp);
                for pair in cuts.windows(2) {
                    let t = (pair[0] + pair[1]) / 2.;
                    if point_in_polygon(a[0] + d[0] * t, a[1] + d[1] * t, points) {
                        blocked.push((pair[0], pair[1]));
                    }
                }
                None
            }
        };
        if let Some(interval) = interval {
            blocked.push(interval);
        }
    }
    for via in &board.vias {
        if let Some(interval) = disc_interval([via.x, via.y], via.drill / 2.0 + radius) {
            blocked.push(interval);
        }
    }
    // A capsule around each outline edge handles concave boards as well as
    // rectangles. Midpoint containment below discards outside intervals.
    let edge_radius = width / 2.0 + edge_clearance + guard;
    for (p, q) in outline.iter().zip(outline.iter().cycle().skip(1)) {
        let e = [q[0] - p[0], q[1] - p[1]];
        let len = e[0].hypot(e[1]);
        if len < 1e-9 {
            continue;
        }
        let local = |v: [f64; 2]| {
            [
                (v[0] * e[0] + v[1] * e[1]) / len,
                (-v[0] * e[1] + v[1] * e[0]) / len,
            ]
        };
        if let Some(interval) = rect_interval(
            local([a[0] - p[0], a[1] - p[1]]),
            local(d),
            [0.0, -edge_radius],
            [len, edge_radius],
        ) {
            blocked.push(interval);
        }
        if let Some(interval) = disc_interval(*p, edge_radius) {
            blocked.push(interval);
        }
        if let Some(interval) = disc_interval(*q, edge_radius) {
            blocked.push(interval);
        }
    }
    blocked.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut free = Vec::new();
    let mut cursor = 0.0_f64;
    for (start, end) in blocked {
        if start > cursor {
            free.push((cursor, start));
        }
        cursor = cursor.max(end);
    }
    if cursor < 1.0 {
        free.push((cursor, 1.0));
    }
    let point = |t: f64| [a[0] + d[0] * t, a[1] + d[1] * t];
    free.into_iter()
        .filter_map(|(start, end)| {
            // Avoid dots and illegible stubs created by clipping, without dropping
            // an original short, already-clear orientation stroke.
            if (end - start) * length < (2.0 * width).max(3.0) {
                return None;
            }
            let mid = point((start + end) / 2.0);
            point_in_polygon(mid[0], mid[1], outline).then(|| [point(start), point(end)])
        })
        .collect()
}

#[cfg(test)]
mod tests {

    use super::*;

    /// A small deterministic generator, so the property check needs no crate.
    fn lcg(seed: &mut u64) -> f64 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (*seed >> 11) as f64 / (1u64 << 53) as f64
    }

    #[test]
    fn bounded_silk_gaps_are_exact_wherever_they_matter() {
        let mut seed = 7;
        let mut r = |scale: f64| lcg(&mut seed) * scale;
        let mut openings = Vec::new();
        for i in 0..60 {
            let (x, y) = (r(400.), r(400.));
            openings.push(match i % 3 {
                0 => MaskOpening::Rect {
                    x,
                    y,
                    w: r(20.),
                    h: r(20.),
                },
                1 => MaskOpening::Disc { x, y, r: r(10.) },
                _ => MaskOpening::Polygon {
                    points: vec![[x, y], [x + r(25.), y + r(5.)], [x + r(10.), y + r(25.)]],
                },
            });
        }
        let mask = vec![RenderMask {
            side: "front".into(),
            openings,
            regions: vec![],
        }];
        let mut board = core_rs::Board::default();
        for i in 0..60 {
            board.vias.push(core_rs::BoardVia {
                id: format!("v{i}"),
                x: r(400.),
                y: r(400.),
                diameter: 6.,
                drill: 3.,
                net_name: None,
                stack: None,
            });
        }
        for _ in 0..400 {
            let a = [r(400.), r(400.)];
            let b = [a[0] + r(40.) - 20., a[1] + r(40.) - 20.];
            let width = r(3.);
            for limit in [0.5, 1.0, 1.5, 4.0] {
                let exact = mask_gap(&mask, "front", a, b, width);
                let bounded = mask_gap_within(&mask, "front", a, b, width, limit);
                if exact <= limit {
                    assert_eq!(bounded.to_bits(), exact.to_bits());
                } else {
                    assert!(bounded > limit);
                }
                let exact = via_hole_gap(&board, a, b, width);
                let bounded = via_hole_gap_within(&board, a, b, width, limit);
                if exact <= limit {
                    assert_eq!(bounded.to_bits(), exact.to_bits());
                } else {
                    assert!(bounded > limit);
                }
            }
        }
    }

    #[test]
    fn optional_silk_retains_both_clear_sides_of_a_local_obstacle() {
        let mut project = Project::new("silk-clipping");
        project.board.vias.push(core_rs::BoardVia {
            id: "hole".into(),
            x: 70.0,
            y: 50.0,
            diameter: 6.0,
            drill: 3.0,
            net_name: None,
            stack: None,
        });
        let mask = vec![RenderMask {
            side: "front".into(),
            regions: Vec::new(),
            openings: vec![MaskOpening::Rect {
                x: 40.0,
                y: 45.0,
                w: 10.0,
                h: 10.0,
            }],
        }];
        let outline = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        let pieces = clip_library_silk_segment(
            &project.board,
            &mask,
            "front",
            &outline,
            [[10.0, 50.0], [90.0, 50.0]],
            1.5,
            crate::common::board_graphics::SilkClearances {
                mask: 1.5,
                edge: 2.0,
            },
        );
        assert_eq!(
            pieces.len(),
            3,
            "retain both ends plus the clear pad-to-hole interval"
        );
        assert_eq!(pieces.first().unwrap()[0], [10.0, 50.0]);
        assert_eq!(pieces.last().unwrap()[1], [90.0, 50.0]);
        for ab in &pieces {
            // Check after the same coordinate rounding used by fabrication.
            let quantize = |p: [f64; 2]| p.map(|x| (x * 1000.0).round() / 1000.0);
            let (a, b) = (quantize(ab[0]), quantize(ab[1]));
            assert!(mask_gap(&mask, "front", a, b, 1.5) >= 1.5);
            assert!(via_hole_gap(&project.board, a, b, 1.5) >= 1.5);
        }
        let back = clip_library_silk_segment(
            &project.board,
            &mask,
            "back",
            &outline,
            [[10.0, 50.0], [90.0, 50.0]],
            1.5,
            crate::common::board_graphics::SilkClearances {
                mask: 1.5,
                edge: 2.0,
            },
        );
        assert_eq!(
            back.len(),
            2,
            "front SMD window must not block back silk; drill blocks both"
        );
    }
    #[test]
    fn optional_silk_clips_concave_board_crossings_and_drops_tiny_fragments() {
        let project = Project::new("silk-concave");
        let outline = [
            [0.0, 0.0],
            [100.0, 0.0],
            [100.0, 100.0],
            [60.0, 100.0],
            [60.0, 40.0],
            [40.0, 40.0],
            [40.0, 100.0],
            [0.0, 100.0],
        ];
        let pieces = clip_library_silk_segment(
            &project.board,
            &[],
            "front",
            &outline,
            [[-10.0, 60.0], [110.0, 60.0]],
            1.5,
            crate::common::board_graphics::SilkClearances {
                mask: 1.5,
                edge: 2.0,
            },
        );
        assert_eq!(pieces.len(), 2);
        for ab in pieces {
            assert!(
                segment_polygon_boundary_distance(
                    (ab[0][0], ab[0][1]),
                    (ab[1][0], ab[1][1]),
                    &outline
                ) - 0.75
                    >= 2.0
            );
            assert!(point_in_polygon(ab[0][0], ab[0][1], &outline));
            assert!(point_in_polygon(ab[1][0], ab[1][1], &outline));
        }
        assert!(clip_library_silk_segment(
            &project.board,
            &[],
            "front",
            &outline,
            [[3.0, 60.0], [4.0, 60.0]],
            1.5,
            crate::common::board_graphics::SilkClearances {
                mask: 1.5,
                edge: 2.0
            }
        )
        .is_empty());
    }


}
