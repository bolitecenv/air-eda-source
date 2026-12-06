//! Checks for rules that only source-CAD imports set today: drilled-hole to
//! copper clearance, per-via-type size limits, and component plated-hole
//! annular width. Each one is off until its rule is present, so native
//! projects are judged exactly as before.
use super::{collision_detail, trace_object, via_object, GEOMETRY_EPSILON};
use crate::common::footprint::{collect_part_pad_flashes, GerberFlash};
use crate::common::geometry::{point_segment_distance, segment_segment_distance};
use crate::common::measurements as measure;
use crate::common::pad_geometry::Land;
use crate::ComponentFootprint;
use core_rs::{
    copper_layer_names, BoardTrace, BoardVia, IssueLocation, IssueObject, Project, ValidationIssue,
    ValidationSeverity,
};
use std::collections::{BTreeMap, HashMap};

pub(super) fn issues(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<ValidationIssue> {
    let dr = &project.design_rules;
    if dr.min_hole_clearance.is_none()
        && dr.min_pth_annular_width.is_none()
        && dr.via_size_rules.is_empty()
    {
        return Vec::new();
    }
    let flashes = collect_part_pad_flashes(project, library);
    let mut issues = Vec::new();
    if let Some(required) = dr.min_hole_clearance {
        issues.extend(hole_clearance(project, library, &flashes, required));
    }
    issues.extend(via_sizes(project));
    if let Some(required) = dr.min_pth_annular_width {
        issues.extend(pth_annular(&flashes, required));
    }
    issues
}

/// A drilled hole as a stadium: centre segment plus radius, on the layers it
/// passes through.
struct Hole<'a> {
    a: [f64; 2],
    b: [f64; 2],
    radius: f64,
    net: Option<&'a str>,
    object: IssueObject,
    /// Copper index of the item that owns the hole, never tested against itself.
    owner: Owner,
    via: Option<&'a BoardVia>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    Via(usize),
    Pad(usize),
}

fn flash_object(p: &GerberFlash) -> IssueObject {
    IssueObject {
        kind: "pad".into(),
        net_name: p.net.clone(),
        part_id: p.component_path.clone(),
        pad: Some(format!("{}.{}", p.refdes, p.pin)),
        ..IssueObject::default()
    }
}

fn hole_reaches(hole: &Hole, layer: &str) -> bool {
    hole.via.is_none_or(|v| v.connects_layer(layer))
}

fn different_net(a: Option<&str>, b: Option<&str>) -> bool {
    !(a.is_some() && a == b)
}

fn hole_clearance(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    flashes: &[(GerberFlash, bool)],
    required: f64,
) -> Vec<ValidationIssue> {
    let board = &project.board;
    let layers = copper_layer_names(board.layer_count);
    let mut holes: Vec<Hole> = Vec::new();
    for (i, via) in board.vias.iter().enumerate() {
        holes.push(Hole {
            a: [via.x, via.y],
            b: [via.x, via.y],
            radius: via.drill / 2.0,
            net: via.net_name.as_deref(),
            object: via_object(via),
            owner: Owner::Via(i),
            via: Some(via),
        });
    }
    for (i, (p, _)) in flashes.iter().enumerate() {
        if !p.plated || p.hole_width <= 0.0 || p.hole_height <= 0.0 {
            continue;
        }
        let half = (p.hole_width - p.hole_height).abs() / 2.0;
        let angle = p.hole_angle.to_radians();
        let (dx, dy) = (half * angle.cos(), half * angle.sin());
        holes.push(Hole {
            a: [p.cx - dx, p.cy - dy],
            b: [p.cx + dx, p.cy + dy],
            radius: p.hole_width.min(p.hole_height) / 2.0,
            // A non-plated hole has no net and clears every copper item.
            net: if p.npth { None } else { p.net.as_deref() },
            object: flash_object(p),
            owner: Owner::Pad(i),
            via: None,
        });
    }
    let regions = crate::common::pour_geometry::resolved_copper_regions(project, library);
    let graphics = crate::common::copper_graphics::resolved(project, library);
    let tracks: Vec<&BoardTrace> = board
        .traces
        .iter()
        .filter(|t| layers.contains(&t.layer))
        .chain(graphics.iter())
        .collect();

    // One finding per item pair, at its smallest gap over layers and over
    // either item's hole (two vias each have a hole and a land).
    type HoleGap = (f64, usize, IssueObject, Option<String>, [f64; 2]);
    let mut worst: BTreeMap<(String, String), HoleGap> = BTreeMap::new();
    let mut note =
        |index: usize, other: IssueObject, layer: Option<String>, gap: f64, at: [f64; 2]| {
            let hole = &holes[index];
            let key_a = format!(
                "{:?}",
                (&hole.object.kind, &hole.object.id, &hole.object.pad)
            );
            let key_b = format!("{:?}", (&other.kind, &other.id, &other.pad));
            let key = if key_a < key_b {
                (key_a, key_b)
            } else {
                (key_b, key_a)
            };
            let entry = worst.entry(key);
            match entry {
                std::collections::btree_map::Entry::Occupied(mut e) if gap < e.get().0 => {
                    *e.get_mut() = (gap, index, other, layer, at);
                }
                std::collections::btree_map::Entry::Vacant(e) => {
                    e.insert((gap, index, other, layer, at));
                }
                _ => {}
            }
        };
    let reach =
        |hole: &Hole| hole.radius + required + (hole.a[0] - hole.b[0]).hypot(hole.a[1] - hole.b[1]);
    for (index, hole) in holes.iter().enumerate() {
        let reach = reach(hole);
        for trace in &tracks {
            // Pure tests; the cheap distance bound runs first.
            let (lo_x, hi_x) = (trace.x1.min(trace.x2), trace.x1.max(trace.x2));
            let (lo_y, hi_y) = (trace.y1.min(trace.y2), trace.y1.max(trace.y2));
            let slack = reach + trace.width / 2.0;
            if hole.a[0] + slack < lo_x
                || hole.a[0] - slack > hi_x
                || hole.a[1] + slack < lo_y
                || hole.a[1] - slack > hi_y
            {
                continue;
            }
            if !different_net(hole.net, trace.net_name.as_deref())
                || !hole_reaches(hole, &trace.layer)
            {
                continue;
            }
            let gap = segment_segment_distance(
                (hole.a[0], hole.a[1]),
                (hole.b[0], hole.b[1]),
                (trace.x1, trace.y1),
                (trace.x2, trace.y2),
            ) - hole.radius
                - trace.width / 2.0;
            if gap + GEOMETRY_EPSILON < required {
                note(
                    index,
                    trace_object(trace),
                    Some(trace.layer.clone()),
                    gap,
                    hole.a,
                );
            }
        }
        for (j, other) in board.vias.iter().enumerate() {
            if hole.owner == Owner::Via(j) || !different_net(hole.net, other.net_name.as_deref()) {
                continue;
            }
            if (hole.a[0] - other.x).abs() > reach + other.max_diameter() / 2.0 {
                continue;
            }
            // The other via's land on the layers this hole passes through.
            let Some((layer, land)) = layers
                .iter()
                .filter(|l| hole_reaches(hole, l))
                .map(|l| (l, other.diameter_on(l)))
                .filter(|(_, d)| *d > 0.0)
                .max_by(|x, y| x.1.total_cmp(&y.1))
            else {
                continue;
            };
            let gap = point_segment_distance(
                other.x, other.y, hole.a[0], hole.a[1], hole.b[0], hole.b[1],
            ) - hole.radius
                - land / 2.0;
            if gap + GEOMETRY_EPSILON < required {
                note(index, via_object(other), Some(layer.clone()), gap, hole.a);
            }
        }
        // Zone fills and imported copper polygons (round holes only; a
        // component slot is measured by its pad check above).
        if hole.a == hole.b {
            for region in &regions {
                if !different_net(hole.net, Some(region.net_name.as_str()))
                    || !hole_reaches(hole, &region.layer)
                {
                    continue;
                }
                if let Some(gap) = region.round_gap(hole.a, hole.radius * 2.0, required) {
                    if gap + GEOMETRY_EPSILON < required {
                        let zone = IssueObject {
                            kind: "zone".into(),
                            id: region.zone_ids.first().cloned(),
                            net_name: Some(region.net_name.clone()),
                            ..IssueObject::default()
                        };
                        note(index, zone, Some(region.layer.clone()), gap, hole.a);
                    }
                }
            }
        }
        for (j, (pad, back)) in flashes.iter().enumerate() {
            if pad.npth
                || hole.owner == Owner::Pad(j)
                || !different_net(hole.net, pad.net.as_deref())
            {
                continue;
            }
            if (hole.a[0] - pad.cx).abs() > reach + pad.w.max(pad.h) {
                continue;
            }
            // SMD copper lies on one outer layer; plated pads on every layer.
            let layer = if pad.plated {
                None
            } else {
                let outer = if *back { "back_copper" } else { "front_copper" };
                if !hole_reaches(hole, outer) {
                    continue;
                }
                Some(outer.to_string())
            };
            let gap = measure::land_stroke_gap::<measure::Copper, measure::Drill>(
                Land::from_pad(pad),
                hole.a,
                hole.b,
                hole.radius * 2.0,
            )
            .canvas();
            if gap + GEOMETRY_EPSILON < required {
                note(index, flash_object(pad), layer, gap, hole.a);
            }
        }
    }
    worst
        .into_values()
        .map(|(gap, index, other, layer, at)| (gap, &holes[index], other, layer, at))
        .map(|(gap, hole, other, layer, at)| ValidationIssue {
            detail: collision_detail(
                "hole_copper",
                layer.as_deref(),
                hole.object.clone(),
                other.clone(),
                gap,
                Some(required),
                Some("min_hole_clearance"),
                None,
            ),
            code: "BOARD_HOLE_CLEARANCE".into(),
            severity: ValidationSeverity::Error,
            message: format!(
                "Drilled hole of {} {} is only {:.4} mm from {} copper of net {} (minimum {:.4} mm)",
                hole.object.kind,
                hole.object.id.as_deref().or(hole.object.pad.as_deref()).unwrap_or("?"),
                gap / 10.0,
                other.kind,
                other.net_name.as_deref().unwrap_or("-"),
                required / 10.0
            ),
            hint: Some("Move the hole or the copper apart; drilling tolerance needs this margin even where the copper clearance is met.".into()),
            location: Some({
                let location = IssueLocation::default().with_point(at[0], at[1]);
                match &hole.object.id {
                    Some(id) if hole.via.is_some() => location.with_via(id),
                    _ => location,
                }
            }),
        })
        .collect()
}

fn via_sizes(project: &Project) -> Vec<ValidationIssue> {
    let dr = &project.design_rules;
    if dr.via_size_rules.is_empty() {
        return Vec::new();
    }
    let layers = copper_layer_names(project.board.layer_count);
    let mut issues = Vec::new();
    for via in &project.board.vias {
        let limits = dr.via_size_limits(via);
        let lands: Vec<f64> = layers
            .iter()
            .map(|l| via.diameter_on(l))
            .filter(|d| *d > 0.0)
            .collect();
        let smallest_land = lands.iter().copied().fold(f64::INFINITY, f64::min);
        let mut push = |what: &str, actual: f64, required: f64, rule: &str, too_large: bool| {
            issues.push(ValidationIssue {
                detail: collision_detail(
                    "via_size",
                    None,
                    via_object(via),
                    IssueObject::default(),
                    actual,
                    Some(required),
                    Some(rule),
                    None,
                ),
                code: "BOARD_VIA_SIZE_RULE".into(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Via {} {what} is {:.4} mm, {} the {:.4} mm limit of rule '{rule}'",
                    via.id,
                    actual / 10.0,
                    if too_large { "above" } else { "below" },
                    required / 10.0
                ),
                hint: Some(
                    "Resize the via to the rule for its via type, or review the imported rule."
                        .into(),
                ),
                location: Some(
                    IssueLocation::default()
                        .with_via(&via.id)
                        .with_point(via.x, via.y),
                ),
            });
        };
        if let Some((min, rule)) = &limits.min_diameter {
            if smallest_land + GEOMETRY_EPSILON < *min {
                push("land diameter", smallest_land, *min, rule, false);
            }
        }
        if let Some((min, rule)) = &limits.min_drill {
            if via.drill + GEOMETRY_EPSILON < *min {
                push("drill", via.drill, *min, rule, false);
            }
        }
        if let Some((max, rule)) = &limits.max_drill {
            if via.drill > *max + GEOMETRY_EPSILON {
                push("drill", via.drill, *max, rule, true);
            }
        }
        if let Some((min, rule)) = &limits.min_annular_width {
            let ring = measure::via_annular_width(smallest_land, via.drill).canvas();
            if ring + GEOMETRY_EPSILON < *min {
                push("annular width", ring, *min, rule, false);
            }
        }
    }
    issues
}

fn pth_annular(flashes: &[(GerberFlash, bool)], required: f64) -> Vec<ValidationIssue> {
    flashes
        .iter()
        .filter(|(p, _)| p.plated && !p.npth && p.hole_width > 0.0)
        .filter_map(|(p, _)| {
            let ring = measure::component_annular_width(p).canvas();
            (ring + GEOMETRY_EPSILON < required).then(|| ValidationIssue {
                detail: collision_detail(
                    "pth_annular",
                    None,
                    flash_object(p),
                    IssueObject::default(),
                    ring,
                    Some(required),
                    Some("min_pth_annular_width"),
                    None,
                ),
                code: "BOARD_PTH_ANNULAR_WIDTH".into(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Plated hole {}.{} has a {:.4} mm annular width (minimum {:.4} mm)",
                    p.refdes,
                    p.pin,
                    ring / 10.0,
                    required / 10.0
                ),
                hint: Some(
                    "Enlarge the land or reduce the hole to the imported annular-width rule."
                        .into(),
                ),
                location: Some(IssueLocation::default().with_point(p.cx, p.cy)),
            })
        })
        .collect()
}
