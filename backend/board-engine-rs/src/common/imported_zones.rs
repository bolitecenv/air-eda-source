//! Native imported pours are physical copper, not polygons to flood again.
use core_rs::{
    CopperShape, ImportedZoneFill, IssueLocation, Project, ValidationIssue, ValidationSeverity,
};
use serde_json::json;

// JSON clients may serialize 5.0 as 5 and -0.0 as 0. These spellings have
// identical physical geometry and must not invalidate a saved pour.
fn normalized_numbers(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Number(n) => n
            .as_f64()
            .map(|n| json!(if n == 0.0 { 0.0 } else { n }))
            .unwrap_or_else(|| value.clone()),
        serde_json::Value::Array(a) => {
            serde_json::Value::Array(a.iter().map(normalized_numbers).collect())
        }
        serde_json::Value::Object(o) => serde_json::Value::Object(
            o.iter()
                .map(|(k, v)| (k.clone(), normalized_numbers(v)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// Per-zone fingerprints of the inputs a native zone is flooded from: the
/// physical board (as `board_fingerprint`) with only that zone's definition.
/// Zones do not knock each other out, so editing one never dates another.
pub fn native_zone_fill_fingerprints(
    project: &Project,
) -> std::collections::HashMap<String, String> {
    let base = fingerprint_with_zones(project, &json!([]));
    project
        .board
        .zones
        .iter()
        .map(|zone| {
            let input = json!([
                base,
                normalized_numbers(&serde_json::to_value(zone).unwrap())
            ]);
            (
                zone.id.clone(),
                crate::project_archive::hash(input.to_string().as_bytes()),
            )
        })
        .collect()
}

pub fn board_fingerprint(project: &Project) -> String {
    fingerprint_with_zones(
        project,
        &serde_json::to_value(&project.board.zones).unwrap(),
    )
}

fn fingerprint_with_zones(project: &Project, zones: &serde_json::Value) -> String {
    let pads: std::collections::BTreeMap<_, _> = project
        .library
        .footprints
        .iter()
        .map(|(id, fp)| {
            (
                id,
                normalized_numbers(&json!([fp["width"], fp["height"], fp["units"], fp["pads"]])),
            )
        })
        .collect();
    let traces: Vec<_> = project
        .board
        .traces
        .iter()
        .filter(|t| t.layer.ends_with("copper") || t.layer == "board_outline")
        .collect();
    let parts: Vec<_> = project
        .board
        .parts
        .iter()
        .map(|p| {
            json!([
                p.id,
                p.component_id,
                p.component_path,
                p.footprint_ref,
                p.x,
                p.y,
                p.rotation,
                p.flipped,
                p.layer
            ])
        })
        .collect();
    let mut inputs = json!([
        parts,
        traces,
        project.board.vias,
        zones,
        project.board.keepouts,
        project.board.layer_count,
        project.schematic.nets,
        pads,
        project.design_rules
    ]);
    if let Some(outline) = &project.board.outline {
        inputs
            .as_array_mut()
            .unwrap()
            .push(serde_json::to_value(outline).unwrap());
    }
    if !project.board.copper_graphics.is_empty() {
        inputs.as_array_mut().unwrap().push(normalized_numbers(
            &serde_json::to_value(&project.board.copper_graphics).unwrap(),
        ));
    }
    crate::project_archive::hash(inputs.to_string().as_bytes())
}

pub fn geometry_hash(zones: &[ImportedZoneFill]) -> String {
    crate::project_archive::hash(&serde_json::to_vec(zones).unwrap())
}

pub fn valid(project: &Project) -> bool {
    project.board.imported_zone_fills.as_ref().is_some_and(|s| {
        s.board_fingerprint == board_fingerprint(project)
            && s.geometry_sha256 == geometry_hash(&s.zones)
    })
}

pub fn shape_valid(s: &CopperShape) -> bool {
    std::iter::once(&s.outline)
        .chain(s.holes.iter())
        .all(|ring| ring.len() >= 3 && ring.iter().flatten().all(|v| v.is_finite()))
}

fn integer_shapes(shapes: &[CopperShape]) -> i_overlay::i_shape::int::shape::IntShapes<i64> {
    use i_overlay::i_float::int::point::IntPoint;
    shapes
        .iter()
        .map(|s| {
            std::iter::once(&s.outline)
                .chain(s.holes.iter())
                .enumerate()
                .map(|(i, ring)| {
                    let mut ring: Vec<_> = ring
                        .iter()
                        .map(|p| {
                            IntPoint::new(
                                (p[0] * 1000.).round() as i64,
                                (p[1] * 1000.).round() as i64,
                            )
                        })
                        .collect();
                    if (super::pour_geometry::contour_area2(&ring) > 0) != (i == 0) {
                        ring.reverse();
                    }
                    ring
                })
                .collect()
        })
        .collect()
}

pub fn overlaps(first: &[CopperShape], second: &[CopperShape]) -> bool {
    use i_overlay::core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule};
    !Overlay::from_subj_and_clip(&integer_shapes(first), &integer_shapes(second))
        .overlay(OverlayRule::Intersect, FillRule::NonZero)
        .is_empty()
}

/// Exact copper-body clearance near the configured threshold. Far-away pairs
/// return infinity; broad zone outlines never establish a physical collision.
pub fn clearance_gap(first: &[CopperShape], second: &[CopperShape], limit: f64) -> f64 {
    if first.is_empty() || second.is_empty() {
        return f64::INFINITY;
    }
    if overlaps(first, second) {
        return 0.;
    }
    let segments = |shapes: &[CopperShape]| -> Vec<([f64; 2], [f64; 2])> {
        shapes
            .iter()
            .flat_map(|s| std::iter::once(&s.outline).chain(s.holes.iter()))
            .flat_map(|ring| {
                ring.iter()
                    .zip(ring.iter().cycle().skip(1))
                    .take(ring.len())
                    .map(|(a, b)| (*a, *b))
            })
            .collect()
    };
    let second = segments(second);
    let cell = (2. * limit).max(10.);
    let bbox = |a: [f64; 2], b: [f64; 2], grow: f64| {
        [
            (a[0].min(b[0]) - grow) / cell,
            (a[1].min(b[1]) - grow) / cell,
            (a[0].max(b[0]) + grow) / cell,
            (a[1].max(b[1]) + grow) / cell,
        ]
        .map(|x| x.floor() as i64)
    };
    let mut buckets = std::collections::HashMap::<(i64, i64), Vec<usize>>::new();
    let mut long = vec![];
    for (i, (a, b)) in second.iter().enumerate() {
        let bb = bbox(*a, *b, limit);
        if (bb[2] - bb[0] + 1) * (bb[3] - bb[1] + 1) > 65536 {
            long.push(i);
            continue;
        }
        for x in bb[0]..=bb[2] {
            for y in bb[1]..=bb[3] {
                buckets.entry((x, y)).or_default().push(i);
            }
        }
    }
    let mut gap = f64::INFINITY;
    for (a, b) in segments(first) {
        let bb = bbox(a, b, 0.);
        let mut candidates: std::collections::HashSet<usize> = long.iter().copied().collect();
        if (bb[2] - bb[0] + 1) * (bb[3] - bb[1] + 1) > 65536 {
            candidates.extend(0..second.len());
        } else {
            for x in bb[0]..=bb[2] {
                for y in bb[1]..=bb[3] {
                    if let Some(ids) = buckets.get(&(x, y)) {
                        candidates.extend(ids);
                    }
                }
            }
        }
        for i in candidates {
            let (c, d) = second[i];
            gap = gap.min(super::geometry::segment_segment_distance(
                (a[0], a[1]),
                (b[0], b[1]),
                (c[0], c[1]),
                (d[0], d[1]),
            ));
        }
    }
    gap
}

pub fn validation_issues(project: &Project) -> Vec<ValidationIssue> {
    let Some(snapshot) = &project.board.imported_zone_fills else {
        return vec![];
    };
    let issue = |code: &str, message: &str| {
        ValidationIssue{code:code.into(),severity:ValidationSeverity::Error,
        message:message.into(),hint:Some("Refill the edited board in KiCad and import it as a new project. Saved source fills must not be replaced by a sketch flood.".into()),
        location:Some(IssueLocation::default()),detail:None}
    };
    let mut result = vec![];
    if snapshot.board_fingerprint != board_fingerprint(project) {
        result.push(issue("MFG_IMPORTED_ZONE_FILL_STALE","Physical copper, pads, zone settings, keepouts, net mapping or design rules changed after the native zone fill was imported"));
    }
    let ids: std::collections::BTreeSet<_> = snapshot.zones.iter().map(|z| &z.zone_id).collect();
    if snapshot.geometry_sha256 != geometry_hash(&snapshot.zones)
        || snapshot.zones.len() != ids.len()
        || snapshot.zones.len() != project.board.zones.len()
        || snapshot.zones.iter().any(|z| {
            !project.board.zones.iter().any(|b| b.id == z.zone_id)
                || z.boundary.is_empty()
                || z.boundary.iter().chain(&z.regions).any(|s| !shape_valid(s))
                || [z.min_thickness, z.thermal_gap, z.spoke_width]
                    .iter()
                    .any(|v| !v.is_finite() || *v < 0.)
        })
    {
        result.push(issue(
            "MFG_IMPORTED_ZONE_FILL_INVALID",
            "Imported native zone geometry or its source binding is invalid",
        ));
    }
    if snapshot.zones.iter().any(|z| !z.filled) {
        result.push(issue(
            "MFG_IMPORTED_ZONE_UNFILLED",
            "Source contains a zone without a saved fill",
        ));
    }
    result
}
