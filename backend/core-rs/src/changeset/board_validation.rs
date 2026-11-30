use super::ChangeSetError;
use crate::model::{BoardPart, BoardTerritory, BoardZone};

/// Whether a locked part may take this placement: unchanged, or — under a
/// tolerance lock — moved within `tolerance_mm` of its anchor on the same side
/// and at the same rotation.
pub(super) fn lock_permits(
    part: &BoardPart,
    x: f64,
    y: f64,
    rotation: f64,
    flipped: bool,
    layer: &str,
) -> bool {
    let Some(lock) = &part.lock else { return true };
    if rotation != part.rotation || flipped != part.flipped || layer != part.layer {
        return false;
    }
    if x == part.x && y == part.y {
        return true;
    }
    match (lock.tolerance_mm, lock.anchor) {
        // Canvas units are 0.1 mm; a hair of float slack for exact boundaries.
        (Some(mm), Some([ax, ay])) => (x - ax).hypot(y - ay) <= mm * 10.0 + 1e-9,
        _ => false,
    }
}

pub(super) fn locked_part_error(part: &BoardPart) -> ChangeSetError {
    let reason = part
        .lock
        .as_ref()
        .and_then(|lock| lock.reason.as_deref())
        .filter(|reason| !reason.trim().is_empty())
        .map(|reason| format!(" ({reason})"))
        .unwrap_or_default();
    ChangeSetError::BoardPartLocked {
        part_id: part.id.clone(),
        refdes: part.refdes.clone(),
        reason,
    }
}

pub(super) fn validate_board_zone(
    zone: &BoardZone,
    board: &crate::model::Board,
) -> Result<(), ChangeSetError> {
    if zone.id.trim().is_empty() {
        return Err(ChangeSetError::InvalidBoardZone {
            zone_id: zone.id.clone(),
            reason: "id must not be empty",
        });
    }
    let is_inner_layer = zone
        .layer
        .strip_prefix("in")
        .and_then(|name| name.strip_suffix("_copper"))
        .and_then(|number| number.parse::<usize>().ok())
        .is_some_and(|number| (1..board.layer_count.saturating_sub(1)).contains(&number));
    if !matches!(zone.layer.as_str(), "front_copper" | "back_copper") && !is_inner_layer {
        return Err(ChangeSetError::InvalidBoardZone {
            zone_id: zone.id.clone(),
            reason: "layer must be a copper layer in the board stackup",
        });
    }
    if zone.net_name.trim().is_empty() {
        return Err(ChangeSetError::InvalidBoardZone {
            zone_id: zone.id.clone(),
            reason: "net name must not be empty",
        });
    }
    if zone.outline.len() < 3 {
        return Err(ChangeSetError::InvalidBoardZone {
            zone_id: zone.id.clone(),
            reason: "outline needs at least three vertices",
        });
    }
    if zone
        .outline
        .iter()
        .flatten()
        .any(|coordinate| !coordinate.is_finite())
    {
        return Err(ChangeSetError::InvalidBoardZone {
            zone_id: zone.id.clone(),
            reason: "outline coordinates must be finite",
        });
    }
    if !zone.clearance.is_finite()
        || !zone.edge_clearance.is_finite()
        || !zone.spoke_width.is_finite()
        || zone.clearance < 0.0
        || zone.edge_clearance < 0.0
        || zone.spoke_width < 0.0
    {
        return Err(ChangeSetError::InvalidBoardZone {
            zone_id: zone.id.clone(),
            reason: "clearances and spoke width must be finite and non-negative",
        });
    }
    let invalid = |reason| ChangeSetError::InvalidBoardZone {
        zone_id: zone.id.clone(),
        reason,
    };
    let area: f64 = zone
        .outline
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let next = zone.outline[(index + 1) % zone.outline.len()];
            point[0] * next[1] - next[0] * point[1]
        })
        .sum();
    if area.abs() <= 1e-9 {
        return Err(invalid("outline must have non-zero area"));
    }
    for index in 0..zone.outline.len() {
        let start = zone.outline[index];
        let end = zone.outline[(index + 1) % zone.outline.len()];
        if (start[0] - end[0]).hypot(start[1] - end[1]) <= 1e-9 {
            return Err(invalid("outline has repeated adjacent points"));
        }
        for other in (index + 1)..zone.outline.len() {
            let next = (index + 1) % zone.outline.len();
            let other_next = (other + 1) % zone.outline.len();
            if next == other || other_next == index {
                continue;
            }
            if closed_segments_intersect(start, end, zone.outline[other], zone.outline[other_next])
            {
                return Err(invalid("outline must not self-intersect"));
            }
        }
    }
    if let Some(board_outline) = board_outline_polygon(board) {
        let full_board = polygons_equivalent(&zone.outline, &board_outline);
        for index in 0..zone.outline.len() {
            let start = zone.outline[index];
            let end = zone.outline[(index + 1) % zone.outline.len()];
            let along = |t: f64| {
                [
                    start[0] + (end[0] - start[0]) * t,
                    start[1] + (end[1] - start[1]) * t,
                ]
            };
            if !point_in_or_on_polygon(start, &board_outline)
                || [0.25, 0.5, 0.75]
                    .iter()
                    .any(|t| !point_in_or_on_polygon(along(*t), &board_outline))
            {
                return Err(invalid("outline must remain inside the board outline"));
            }
            // A zone may share the board edge (a zone drawn around or across
            // the board is cut to it, as in KiCad); it may not pass through it.
            if !full_board
                && (0..board_outline.len()).any(|other| {
                    segments_properly_cross(
                        start,
                        end,
                        board_outline[other],
                        board_outline[(other + 1) % board_outline.len()],
                    )
                })
            {
                return Err(invalid("outline edge crosses the board outline"));
            }
        }
    }
    Ok(())
}

fn board_outline_polygon(board: &crate::model::Board) -> Option<Vec<[f64; 2]>> {
    if let Some(outline) = &board.outline {
        return outline.polygon().ok();
    }
    let segments: Vec<_> = board
        .traces
        .iter()
        .filter(|trace| trace.layer == "board_outline")
        .map(|trace| ([trace.x1, trace.y1], [trace.x2, trace.y2]))
        .collect();
    if segments.len() < 3 {
        return None;
    }
    let mut polygon = vec![segments[0].0, segments[0].1];
    let mut remaining = segments[1..].to_vec();
    while let Some(last) = polygon.last().copied() {
        let Some(index) = remaining
            .iter()
            .position(|(a, b)| near(*a, last) || near(*b, last))
        else {
            break;
        };
        let (a, b) = remaining.remove(index);
        let next = if near(a, last) { b } else { a };
        if near(next, polygon[0]) {
            break;
        }
        polygon.push(next);
    }
    (polygon.len() >= 3).then_some(polygon)
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5
}

fn point_in_or_on_polygon(point: [f64; 2], polygon: &[[f64; 2]]) -> bool {
    let mut inside = false;
    for index in 0..polygon.len() {
        let a = polygon[index];
        let b = polygon[(index + 1) % polygon.len()];
        if point_on_segment(point, a, b) {
            return true;
        }
        if (a[1] > point[1]) != (b[1] > point[1])
            && point[0] < (b[0] - a[0]) * (point[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

fn point_on_segment(point: [f64; 2], a: [f64; 2], b: [f64; 2]) -> bool {
    let cross = (b[0] - a[0]) * (point[1] - a[1]) - (b[1] - a[1]) * (point[0] - a[0]);
    cross.abs() <= 1e-9
        && point[0] >= a[0].min(b[0]) - 1e-9
        && point[0] <= a[0].max(b[0]) + 1e-9
        && point[1] >= a[1].min(b[1]) - 1e-9
        && point[1] <= a[1].max(b[1]) + 1e-9
}

/// The segments cross at a point interior to both; touching does not count.
fn segments_properly_cross(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let cross = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let (ab_c, ab_d, cd_a, cd_b) = (
        cross(a, b, c),
        cross(a, b, d),
        cross(c, d, a),
        cross(c, d, b),
    );
    ((ab_c > 1e-9 && ab_d < -1e-9) || (ab_c < -1e-9 && ab_d > 1e-9))
        && ((cd_a > 1e-9 && cd_b < -1e-9) || (cd_a < -1e-9 && cd_b > 1e-9))
}

fn closed_segments_intersect(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let cross = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let ab_c = cross(a, b, c);
    let ab_d = cross(a, b, d);
    let cd_a = cross(c, d, a);
    let cd_b = cross(c, d, b);
    ((ab_c > 1e-9 && ab_d < -1e-9) || (ab_c < -1e-9 && ab_d > 1e-9))
        && ((cd_a > 1e-9 && cd_b < -1e-9) || (cd_a < -1e-9 && cd_b > 1e-9))
        || point_on_segment(c, a, b)
        || point_on_segment(d, a, b)
        || point_on_segment(a, c, d)
        || point_on_segment(b, c, d)
}

fn polygons_equivalent(left: &[[f64; 2]], right: &[[f64; 2]]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .all(|point| right.iter().any(|other| near(*point, *other)))
}

pub(super) fn validate_board_territory(territory: &BoardTerritory) -> Result<(), ChangeSetError> {
    if territory.path.trim().is_empty() {
        return Err(ChangeSetError::InvalidBoardTerritory {
            path: territory.path.clone(),
            reason: "path must not be empty",
        });
    }
    if let Some(bounds) = territory.bounds {
        if !bounds.x.is_finite()
            || !bounds.y.is_finite()
            || !bounds.width.is_finite()
            || !bounds.height.is_finite()
            || bounds.width < 0.0
            || bounds.height < 0.0
        {
            return Err(ChangeSetError::InvalidBoardTerritory {
                path: territory.path.clone(),
                reason: "bounds must be finite with non-negative size",
            });
        }
    }
    Ok(())
}

/// Minimum distance between two line segments.
pub(super) fn segment_segment_distance(
    a1: (f64, f64),
    a2: (f64, f64),
    b1: (f64, f64),
    b2: (f64, f64),
) -> f64 {
    if segments_intersect(a1, a2, b1, b2) {
        return 0.0;
    }
    // Point-to-segment distances from endpoints
    let da1 = point_seg_dist(a1, b1, b2);
    let da2 = point_seg_dist(a2, b1, b2);
    let db1 = point_seg_dist(b1, a1, a2);
    let db2 = point_seg_dist(b2, a1, a2);
    da1.min(da2).min(db1).min(db2)
}

fn segments_intersect(a1: (f64, f64), a2: (f64, f64), b1: (f64, f64), b2: (f64, f64)) -> bool {
    fn cross(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
        (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
    }
    fn on_segment(a: (f64, f64), b: (f64, f64), p: (f64, f64)) -> bool {
        p.0 >= a.0.min(b.0) && p.0 <= a.0.max(b.0) && p.1 >= a.1.min(b.1) && p.1 <= a.1.max(b.1)
    }

    let ab1 = cross(a1, a2, b1);
    let ab2 = cross(a1, a2, b2);
    let ba1 = cross(b1, b2, a1);
    let ba2 = cross(b1, b2, a2);
    ((ab1 > 0.0 && ab2 < 0.0) || (ab1 < 0.0 && ab2 > 0.0))
        && ((ba1 > 0.0 && ba2 < 0.0) || (ba1 < 0.0 && ba2 > 0.0))
        || (ab1 == 0.0 && on_segment(a1, a2, b1))
        || (ab2 == 0.0 && on_segment(a1, a2, b2))
        || (ba1 == 0.0 && on_segment(b1, b2, a1))
        || (ba2 == 0.0 && on_segment(b1, b2, a2))
}

fn point_seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (px, py) = p;
    let (ax, ay) = a;
    let (bx, by) = b;
    let abx = bx - ax;
    let aby = by - ay;
    if abx == 0.0 && aby == 0.0 {
        return (px - ax).hypot(py - ay);
    }
    let t = ((px - ax) * abx + (py - ay) * aby) / (abx * abx + aby * aby);
    if t <= 0.0 {
        (px - ax).hypot(py - ay)
    } else if t >= 1.0 {
        (px - bx).hypot(py - by)
    } else {
        let proj_x = ax + t * abx;
        let proj_y = ay + t * aby;
        (px - proj_x).hypot(py - proj_y)
    }
}
