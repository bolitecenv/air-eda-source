//! Gerber-style pad candidates. This never alters native DRC or copper.
use super::*;
use crate::common::pour_geometry::CopperRegion;

struct PadObject {
    land: Land,
    label: String,
    layer: &'static str,
    roundrect: bool,
    physical_pin: Option<(String, String)>,
}

fn recognized_land(p: &PadObject) -> Land {
    let l = p.land;
    // Routing's pad recognizer reports the observed 0.05/0.14-mm macro
    // corners as rectangles, including SMD/SMD pairs. The 0.20-mm witness
    // retains its round corner. This is an observed-coverage boundary, not
    // a universal vendor threshold or a change to manufacturing geometry.
    if p.roundrect && l.r <= 1.4 + EPS {
        Land::new(
            l.x,
            l.y,
            2. * (l.hx + l.r),
            2. * (l.hy + l.r),
            "rect",
            0.,
            l.angle,
        )
    } else {
        l
    }
}

fn bridge(a: Land, b: Land) -> ([f64; 2], [f64; 2]) {
    let (ac, bc) = (a.core_corners(), b.core_corners());
    let mut best = (f64::INFINITY, (0., 0.), (0., 0.));
    for i in 0..4 {
        for j in 0..4 {
            let (p, q) =
                closest_points_segment_segment(ac[i], ac[(i + 1) % 4], bc[j], bc[(j + 1) % 4]);
            let d = (p.0 - q.0).hypot(p.1 - q.1);
            if d < best.0 {
                best = (d, p, q);
            }
        }
    }
    let (d, p, q) = best;
    (
        [p.0 + (q.0 - p.0) * a.r / d, p.1 + (q.1 - p.1) * a.r / d],
        [q.0 + (p.0 - q.0) * b.r / d, q.1 + (p.1 - q.1) * b.r / d],
    )
}

pub(crate) fn body_copper(
    project: &Project,
    pads: &[(GerberFlash, bool)],
    mut pours: Vec<CopperRegion>,
) -> Vec<CopperRegion> {
    // Gerber geometry has no schematic-net exemption. Union every primitive
    // under a temporary, constant label, including unassigned copper.
    let mut geometry = Project::new("comparison-copper-union");
    geometry.board.layer_count = project.board.layer_count;
    geometry.board.traces = project.board.traces.clone();
    geometry.board.vias = project.board.vias.clone();
    for t in &mut geometry.board.traces {
        t.net_name = Some("copper".into());
    }
    for v in &mut geometry.board.vias {
        v.net_name = Some("copper".into());
    }
    let pads = pads
        .iter()
        .map(|(p, b)| {
            let mut p = p.clone();
            p.net = Some("copper".into());
            (p, *b)
        })
        .collect::<Vec<_>>();
    for r in &mut pours {
        r.net_name = "copper".into();
    }
    crate::common::pour_geometry::with_board_copper(&geometry, &pads, &pours)
}

pub(crate) fn evaluate_pads(
    project: &Project,
    pads: &[(GerberFlash, bool)],
    pours: Vec<CopperRegion>,
    category: &mut Category,
) {
    let mut objects = vec![];
    for (p, back) in pads.iter().filter(|(p, _)| !p.npth) {
        for back in if p.plated {
            vec![false, true]
        } else {
            vec![*back]
        } {
            objects.push(PadObject {
                land: Land::from_pad(p),
                label: pad_label(p),
                layer: side(back),
                roundrect: p.shape == "roundrect",
                physical_pin: p.component_path.clone().map(|path| (path, p.pin.clone())),
            });
        }
    }
    for v in &project.board.vias {
        for back in [false, true] {
            objects.push(PadObject {
                land: Land::new(v.x, v.y, v.diameter, v.diameter, "circle", 0., 0.),
                label: v.id.clone(),
                layer: side(back),
                roundrect: false,
                physical_pin: None,
            });
        }
    }
    // Coincident emitted flashes (including BGA pad + via) are one object.
    let mut seen = std::collections::BTreeSet::new();
    objects.retain(|p| {
        let l = p.land;
        let angle = if l.hx.abs() < EPS && l.hy.abs() < EPS {
            0.
        } else {
            l.angle.rem_euclid(180.)
        };
        let key = (
            p.layer,
            [l.x, l.y, l.hx, l.hy, l.r, angle].map(|v| (v * 1000.).round() as i64),
        );
        seen.insert(key)
    });
    let copper = body_copper(project, pads, pours);
    let radius = category.search_radius_mm.unwrap() * 10.;
    let bounds = |l: Land| {
        let (s, c) = l.angle.to_radians().sin_cos();
        let (x, y) = (
            l.hx * c.abs() + l.hy * s.abs() + l.r,
            l.hx * s.abs() + l.hy * c.abs() + l.r,
        );
        [l.x - x, l.y - y, l.x + x, l.y + y]
    };
    let boxes = objects.iter().map(|p| bounds(p.land)).collect::<Vec<_>>();
    for (i, p) in objects.iter().enumerate() {
        for (j, q) in objects.iter().enumerate().skip(i + 1) {
            if p.layer != q.layer
                || (p.physical_pin.is_some() && p.physical_pin == q.physical_pin)
                || bbox_gap(boxes[i], boxes[j]) > radius + EPS
            {
                continue;
            }
            let (a, b) = (recognized_land(p), recognized_land(q));
            let gap = measure::land_gap::<Copper, Copper>(a, b).canvas();
            if gap <= EPS || gap > radius + EPS {
                continue;
            }
            let (from, to) = bridge(a, b);
            // The 39-case coupon retains a connected dogleg but omits a
            // dead-end stub entering the facing gap. Test open-gap obstruction,
            // not electrical connectedness or complete copper coverage.
            let length = (to[0] - from[0]).hypot(to[1] - from[1]);
            let trim = 0.004_f64.min(length / 4.);
            let link = core_rs::BoardTrace {
                bulge: 0.0,
                id: String::new(),
                x1: from[0] + (to[0] - from[0]) * trim / length,
                y1: from[1] + (to[1] - from[1]) * trim / length,
                x2: to[0] + (from[0] - to[0]) * trim / length,
                y2: to[1] + (from[1] - to[1]) * trim / length,
                width: 0.002_f64.min(trim / 2.),
                layer: p.layer.into(),
                net_name: None,
            };
            if length > 0.008
                && copper
                    .iter()
                    .any(|r| r.layer == p.layer && r.contacts_trace(&link))
            {
                continue;
            }
            category.measure(
                gap,
                p.layer,
                p.label.clone(),
                Some(q.label.clone()),
                IssueLocation::default().with_point(p.land.x, p.land.y),
            );
        }
    }
}

// Read-only hypothesis instrumentation. Not used by the deployed evaluator.

// Experimental read-only diagnostics for the observed direction dependence.
// This hypothesis is not called by the production comparison evaluator.
