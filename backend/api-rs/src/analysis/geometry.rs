//! Shared fabrication geometry for thermal and electromagnetic adapters.
use super::types::Snapshot;
use crate::{
    common::{
        footprint::{collect_part_pad_flashes, resolve_part_geometry},
        pour_geometry::{contour_area2, resolved_copper_regions, with_board_copper, CopperRegion},
    },
    dc_analysis::{circle, drill_contour, overlay, Shape},
};
use i_overlay::{core::overlay_rule::OverlayRule, i_float::int::point::IntPoint};
pub(super) struct Geometry {
    pub substrate: Shape,
    pub copper: Vec<Shape>,
    pub barrels: Vec<Shape>,
    pub regions: Vec<CopperRegion>,
}
fn area(s: &Shape) -> f64 {
    s.iter().map(|p| contour_area2(p)).sum::<i128>().abs() as f64 / 2e8
}
fn positive(mut s: Shape) -> Shape {
    if s.len() == 1 && contour_area2(&s[0]) < 0 {
        s[0].reverse();
    }
    s
}
pub(super) fn union(s: &Shape) -> Shape {
    overlay(s, &vec![], OverlayRule::Subject)
        .into_iter()
        .flatten()
        .collect()
}
pub(super) fn polygon(points: impl Iterator<Item = [f64; 2]>) -> Shape {
    positive(vec![points
        .map(|p| IntPoint::new((p[0] * 1000.).round() as i64, (p[1] * 1000.).round() as i64))
        .collect()])
}
pub(super) fn geometry(
    s: &Snapshot,
    layers: &[super::types::Layer],
    plating_um: f64,
) -> Result<Geometry, String> {
    let p = &s.project;
    if p.board.parts.len() + p.board.traces.len() + p.board.vias.len() + p.board.zones.len() > 10000
    {
        return Err("analysis input feature limit exceeded".into());
    }
    let coordinate_ok = |v: f64| v.is_finite() && v.abs() <= 100000.;
    if p.board.zones.iter().any(|z| {
        z.outline.len() > 10000
            || z.outline.iter().flatten().any(|v| !coordinate_ok(*v))
            || [z.clearance, z.edge_clearance, z.spoke_width]
                .iter()
                .any(|v| !coordinate_ok(*v) || *v < 0.)
    }) {
        return Err("invalid/out-of-range zone geometry".into());
    }
    if p.board
        .parts
        .iter()
        .any(|p| resolve_part_geometry(&p.footprint_ref, &s.library).is_none())
    {
        return Err("unresolved footprint: cannot reconstruct copper/holes".into());
    }
    // Existing pad extraction only guarantees exact lands for cardinal rotations.
    if p.board
        .parts
        .iter()
        .any(|p| !p.rotation.is_finite() || p.rotation.rem_euclid(90.).abs() > 1e-7)
    {
        return Err(
            "analysis conductor extraction currently requires cardinal footprint rotations".into(),
        );
    }
    let poly = if let Some(outline) = &p.board.outline {
        outline.polygon().map_err(|e| e.to_string())?
    } else {
        let mut segments: Vec<_> = p
            .board
            .traces
            .iter()
            .filter(|t| t.layer == "board_outline")
            .map(|t| ([t.x1, t.y1], [t.x2, t.y2]))
            .collect();
        if segments.len() < 3 {
            return Err("a closed board outline is required".into());
        }
        let (start, next) = segments.remove(0);
        let mut poly = vec![start, next];
        let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 0.001;
        while !near(*poly.last().unwrap(), start) {
            let last = *poly.last().unwrap();
            let matches: Vec<_> = segments
                .iter()
                .enumerate()
                .filter(|(_, (a, b))| near(*a, last) || near(*b, last))
                .map(|(i, _)| i)
                .collect();
            if matches.len() != 1 {
                return Err("outline must be one unambiguous closed contour; gaps/cutout contours are unsupported".into());
            }
            let (a, b) = segments.remove(matches[0]);
            poly.push(if near(a, last) { b } else { a });
        }
        if !segments.is_empty() {
            return Err(
                "multiple outline contours require explicit supported cutout geometry".into(),
            );
        }
        poly.pop();
        core_rs::board_outline::BoardOutline::Polygon {
            vertices: poly
                .iter()
                .map(|point| core_rs::board_outline::OutlineVertex {
                    point: *point,
                    corner: Default::default(),
                })
                .collect(),
        }
        .polygon()
        .map_err(|e| e.to_string())?
    };
    if poly
        .iter()
        .flatten()
        .any(|x| !x.is_finite() || x.abs() > 100000.)
    {
        return Err("invalid board coordinates".into());
    }
    let mut pads = collect_part_pad_flashes(p, &s.library);
    let mut holes = Vec::new();
    let mut barrels = Vec::new();
    let plating = plating_um / 100.; // micrometres -> canvas
    for v in &p.board.vias {
        if [v.x, v.y, v.diameter, v.drill]
            .iter()
            .any(|v| !v.is_finite() || v.abs() > 100000.)
            || v.drill <= 0.
            || v.diameter <= v.drill + 2. * plating
        {
            return Err("invalid via drill/land or plating exceeds land".into());
        }
        let hole = positive(circle(v.x, v.y, v.drill / 2.));
        barrels.extend(overlay(
            &positive(circle(v.x, v.y, v.drill / 2. + plating)),
            &hole,
            OverlayRule::Difference,
        ));
        holes.extend(hole);
    }
    for (p, _) in &mut pads {
        if [
            p.cx,
            p.cy,
            p.w,
            p.h,
            p.hole_width,
            p.hole_height,
            p.hole_angle,
        ]
        .iter()
        .any(|x| !x.is_finite() || x.abs() > 100000.)
        {
            return Err("invalid pad geometry".into());
        }
        if p.plated || p.npth {
            if p.hole_width <= 0. || p.hole_height <= 0. {
                return Err("missing drill metadata".into());
            }
            let hole = positive(drill_contour(p));
            if p.plated {
                p.hole_width += 2. * plating;
                p.hole_height += 2. * plating;
                let outer = positive(drill_contour(p));
                p.hole_width -= 2. * plating;
                p.hole_height -= 2. * plating;
                barrels.extend(overlay(&outer, &hole, OverlayRule::Difference));
            }
            holes.extend(hole);
        }
        // Unassigned copper still conducts heat.
        if p.net.is_none() {
            p.net = Some("__analysis_unassigned".into());
        }
    }
    let substrate: Shape = overlay(
        &polygon(poly.into_iter()),
        &union(&holes),
        OverlayRule::Difference,
    )
    .into_iter()
    .flatten()
    .collect();
    if area(&substrate) <= 0. {
        return Err("empty substrate".into());
    }
    let pours = resolved_copper_regions(p, &s.library);
    let mut copper_project = p.clone();
    for t in &mut copper_project.board.traces {
        if ![t.x1, t.y1, t.x2, t.y2, t.width]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 100000.)
        {
            return Err("invalid trace geometry".into());
        }
        if t.net_name.is_none() {
            t.net_name = Some("__analysis_unassigned".into());
        }
    }
    for v in &mut copper_project.board.vias {
        if v.net_name.is_none() {
            v.net_name = Some("__analysis_unassigned".into());
        }
    }
    let regions = with_board_copper(&copper_project, &pads, &pours);
    let copper = layers
        .iter()
        .map(|l| {
            union(
                &regions
                    .iter()
                    .filter(|r| r.layer == l.layer)
                    .flat_map(|r| r.dc_contours().clone())
                    .collect(),
            )
        })
        .collect();
    Ok(Geometry {
        substrate,
        copper,
        barrels,
        regions,
    })
}
