//! JLCPCB sequential build-up rules, distances in canvas units.
//! https://jlcpcb.com/help/article/hdi-pcb-capabilities-faq
use super::*;
use core_rs::{copper_layer_names, ViaKind};

pub(super) fn geometry(p: &Project, pads: &[BoardPad]) -> Vec<ValidationIssue> {
    let r = &p.design_rules;
    if r.hdi_steps.is_none() {
        return vec![];
    }
    let mut out = vec![];
    let mut report = |code: &str, message: String, location: IssueLocation| {
        out.push(ValidationIssue {
            code: code.into(),
            message,
            severity: ValidationSeverity::Error,
            location: Some(location),
            hint: None,
            detail: None,
        })
    };
    let n = p.board.layer_count;
    let Some((first, last)) = r.hdi_core(n) else {
        report(
            "HDI_LAYER_COUNT",
            format!("Invalid HDI build-up for {n} copper layers"),
            IssueLocation::default(),
        );
        return out;
    };
    let layers = copper_layer_names(n);
    let outline = board_outline_polygon(&p.board);
    for v in &p.board.vias {
        let location = || {
            IssueLocation::default()
                .with_via(&v.id)
                .with_point(v.x, v.y)
        };
        let (a, b) = if let Some(s) = &v.stack {
            let index = |name: &str| layers.iter().position(|l| l == name);
            (
                index(&s.start_layer).unwrap_or(n),
                index(&s.end_layer).unwrap_or(n),
            )
        } else {
            (0, n - 1)
        };
        let kind = v.stack.as_ref().map_or(ViaKind::Through, |s| s.kind);
        let valid = a < b
            && b < n
            && match kind {
                ViaKind::Micro => b == a + 1 && (a < first || b > last),
                ViaKind::Buried => (a, b) == (first, last),
                ViaKind::Through => (a, b) == (0, n - 1),
                ViaKind::Blind => false,
            };
        if !valid {
            report(
                "HDI_VIA_SPAN",
                format!(
                    "Via {} has an unsupported {kind:?} span L{}–L{}",
                    v.id,
                    a + 1,
                    b + 1
                ),
                location(),
            );
            continue;
        }
        let min_land = layers[a..=b]
            .iter()
            .map(|l| v.diameter_on(l))
            .fold(f64::INFINITY, f64::min);
        let size_ok = match kind {
            ViaKind::Micro => {
                (0.75..=1.25).contains(&v.drill) && min_land + GEOMETRY_EPSILON >= v.drill + 1.5
            }
            ViaKind::Buried => {
                (1.5..=5.5).contains(&v.drill) && min_land + GEOMETRY_EPSILON >= v.drill + 1.5
            }
            _ => {
                v.drill >= r.min_via_drill.max(1.5)
                    && min_land >= r.min_via_diameter.max(v.drill + 1.)
            }
        };
        if !size_ok {
            report(
                "HDI_VIA_SIZE",
                format!("Via {} violates {kind:?} drill or land limits", v.id),
                location(),
            )
        }
        if !v.is_through()
            && !v
                .stack
                .as_ref()
                .is_some_and(|s| s.filling == Some(true) && s.capping == Some(true))
        {
            report(
                "HDI_VIA_FINISH",
                format!("Via {} requires filling and capping", v.id),
                location(),
            )
        }
        if let Some(depth) = p
            .board
            .stackup
            .as_ref()
            .and_then(|s| s.dielectric_between_mm(&layers[a], &layers[b]))
        {
            if (kind == ViaKind::Micro
                && (!(0.05..=0.127).contains(&depth) || depth > v.drill / 10. + 1e-8))
                || (kind == ViaKind::Buried && depth < 0.3 - 1e-8)
            {
                report(
                    "HDI_VIA_DEPTH",
                    format!(
                        "Via {} has incompatible dielectric thickness {depth:.4} mm",
                        v.id
                    ),
                    location(),
                )
            }
        }
        if outline.as_ref().is_some_and(|o| {
            point_polygon_boundary_distance(v.x, v.y, o) + GEOMETRY_EPSILON < 3.5 + v.drill / 2.
        }) {
            report(
                "HDI_HOLE_EDGE",
                format!(
                    "Via {} drill is less than 0.35 mm from the board edge",
                    v.id
                ),
                location(),
            )
        }
    }
    for (i, a) in pads.iter().enumerate() {
        if a.plated || a.net.is_none() {
            continue;
        }
        for b in &pads[..i] {
            if b.plated || a.side != b.side || b.net.is_none() || a.net == b.net {
                continue;
            }
            if (a.cx - b.cx).abs() > (a.w + a.h + b.w + b.h) / 2. + 1.5
                || (a.cy - b.cy).abs() > (a.w + a.h + b.w + b.h) / 2. + 1.5
            {
                continue;
            }
            let gap = measure::land_gap::<Copper, Copper>(a.land(), b.land()).canvas();
            if gap + GEOMETRY_EPSILON < 1.5 {
                report(
                    "HDI_SMD_PAD_GAP",
                    format!(
                        "{}.{} to {}.{}: {:.4} mm between SMD lands, minimum 0.15 mm",
                        a.refdes,
                        a.pin,
                        b.refdes,
                        b.pin,
                        gap / 10.
                    ),
                    IssueLocation::default().with_point(a.cx, a.cy),
                );
            }
        }
    }
    out
}
