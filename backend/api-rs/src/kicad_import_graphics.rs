//! Import graphic curves as bounded-error polylines in KiCad millimetres.
use super::{atom, num};
use crate::kicad_symbol::{find_child, SExpr};
use std::f64::consts::TAU;

pub(super) fn width(n: &[SExpr]) -> f64 {
    find_child(n, "stroke")
        .map(|s| num(s, "width", 1))
        .unwrap_or_else(|| num(n, "width", 1))
}
fn xy(n: &[SExpr], key: &str) -> Result<[f64; 2], String> {
    let c = find_child(n, key).ok_or_else(|| format!("Missing graphic {key}"))?;
    let value = |i| {
        c.get(i)
            .and_then(SExpr::as_atom)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("Invalid graphic {key}"))
    };
    Ok([value(1)?, value(2)?])
}
fn sample(center: [f64; 2], radius: f64, start: f64, sweep: f64) -> Result<Vec<[f64; 2]>, String> {
    if radius <= 0. || !radius.is_finite() || !sweep.is_finite() {
        return Err("Invalid graphic curve".into());
    }
    // <= 0.005 mm sagitta. The cap is an input resource limit, never a silent loss of tolerance.
    let step = 2. * (1. - (0.005 / radius).min(1.)).acos();
    let count = (sweep.abs() / step).ceil().max(1.) as usize;
    if count > 16384 {
        return Err("Graphic curve exceeds tessellation limit".into());
    }
    Ok((0..=count)
        .map(|i| {
            let t = start + sweep * i as f64 / count as f64;
            [center[0] + radius * t.cos(), center[1] + radius * t.sin()]
        })
        .collect())
}
pub(super) fn points(n: &[SExpr], kind: &str) -> Result<Option<Vec<[f64; 2]>>, String> {
    Ok(Some(match kind {
        "gr_line" => vec![xy(n, "start")?, xy(n, "end")?],
        "gr_rect" => {
            let a = xy(n, "start")?;
            let b = xy(n, "end")?;
            vec![a, [b[0], a[1]], b, [a[0], b[1]], a]
        }
        "gr_circle" => {
            let c = xy(n, "center")?;
            let e = xy(n, "end")?;
            let mut pts = sample(c, (e[0] - c[0]).hypot(e[1] - c[1]), 0., TAU)?;
            let first = pts[0];
            *pts.last_mut().unwrap() = first;
            pts
        }
        "gr_arc" => {
            if find_child(n, "mid").is_none() {
                let center = xy(n, "start")?;
                let first = xy(n, "end")?;
                let angle = super::required_number(n, "angle", 1)?;
                let pts = crate::common::footprint::legacy_arc_points(
                    (center[0], center[1]),
                    (first[0], first[1]),
                    angle,
                );
                if pts.len() < 2 {
                    return Err("Invalid or excessive legacy graphic arc".into());
                }
                return Ok(Some(pts));
            }
            let a = xy(n, "start")?;
            let m = xy(n, "mid")?;
            let b = xy(n, "end")?;
            let d = 2. * (a[0] * (m[1] - b[1]) + m[0] * (b[1] - a[1]) + b[0] * (a[1] - m[1]));
            if d.abs() < 1e-12 {
                return Err("Degenerate graphic arc".into());
            }
            let aa = a[0] * a[0] + a[1] * a[1];
            let mm = m[0] * m[0] + m[1] * m[1];
            let bb = b[0] * b[0] + b[1] * b[1];
            let c = [
                (aa * (m[1] - b[1]) + mm * (b[1] - a[1]) + bb * (a[1] - m[1])) / d,
                (aa * (b[0] - m[0]) + mm * (a[0] - b[0]) + bb * (m[0] - a[0])) / d,
            ];
            let start = (a[1] - c[1]).atan2(a[0] - c[0]);
            let end = (b[1] - c[1]).atan2(b[0] - c[0]);
            let middle = (m[1] - c[1]).atan2(m[0] - c[0]);
            let ccw = (end - start).rem_euclid(TAU);
            let sweep = if (middle - start).rem_euclid(TAU) <= ccw {
                ccw
            } else {
                ccw - TAU
            };
            let mut pts = sample(c, (a[0] - c[0]).hypot(a[1] - c[1]), start, sweep)?;
            pts[0] = a;
            *pts.last_mut().unwrap() = b;
            pts
        }
        "gr_poly" => {
            let Some(pts) = find_child(n, "pts") else {
                return Err("Missing graphic polygon".into());
            };
            if pts
                .iter()
                .skip(1)
                .any(|p| p.as_list().and_then(|v| v.first()).map(atom) != Some("xy"))
            {
                return Ok(None);
            }
            let mut out = Vec::new();
            for p in pts.iter().skip(1).filter_map(SExpr::as_list) {
                let x = p
                    .get(1)
                    .and_then(SExpr::as_atom)
                    .and_then(|s| s.parse::<f64>().ok())
                    .ok_or("Invalid polygon X")?;
                let y = p
                    .get(2)
                    .and_then(SExpr::as_atom)
                    .and_then(|s| s.parse::<f64>().ok())
                    .ok_or("Invalid polygon Y")?;
                if !x.is_finite() || !y.is_finite() {
                    return Err("Invalid polygon point".into());
                }
                out.push([x, y]);
            }
            if out.len() < 3 {
                return Err("Invalid polygon".into());
            }
            out.push(out[0]);
            out
        }
        _ => return Ok(None),
    }))
}

/// Outline of a filled copper `gr_poly`, with `(arc ...)` vertices tessellated
/// to the same 0.005 mm bound as graphic arcs. Millimetres, not closed.
pub(super) fn copper_polygon(n: &[SExpr]) -> Result<Vec<[f64; 2]>, String> {
    let pts = find_child(n, "pts").ok_or("Missing copper polygon")?;
    let mut out: Vec<[f64; 2]> = Vec::new();
    let push = |p: [f64; 2], out: &mut Vec<[f64; 2]>| {
        if out
            .last()
            .is_none_or(|q| (q[0] - p[0]).abs() > 1e-9 || (q[1] - p[1]).abs() > 1e-9)
        {
            out.push(p);
        }
    };
    for item in pts.iter().skip(1).filter_map(SExpr::as_list) {
        match item.first().map(atom) {
            Some("xy") => push(
                xy(&[SExpr::Atom("p".into()), SExpr::List(item.to_vec())], "xy")?,
                &mut out,
            ),
            Some("arc") => {
                for p in points(item, "gr_arc")?.ok_or("Invalid copper polygon arc")? {
                    push(p, &mut out);
                }
            }
            other => return Err(format!("Unsupported copper polygon vertex {other:?}")),
        }
    }
    if out.len() > 1
        && (out[0][0] - out[out.len() - 1][0]).abs() < 1e-9
        && (out[0][1] - out[out.len() - 1][1]).abs() < 1e-9
    {
        out.pop();
    }
    if out.len() < 3 {
        return Err("Invalid copper polygon".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad_symbol::parse_sexpr;
    #[test]
    fn arc_preserves_endpoints_sweep_and_tolerance() {
        let n = parse_sexpr("(gr_arc (start 10 0) (mid 0 -10) (end -10 0))").unwrap();
        let pts = points(n.as_list().unwrap(), "gr_arc").unwrap().unwrap();
        assert_eq!(pts[0], [10., 0.]);
        assert_eq!(*pts.last().unwrap(), [-10., 0.]);
        assert!(pts.iter().all(|p| p[1] <= 1e-10));
        for pair in pts.windows(2) {
            let midpoint = [
                (pair[0][0] + pair[1][0]) / 2.,
                (pair[0][1] + pair[1][1]) / 2.,
            ];
            assert!(10. - midpoint[0].hypot(midpoint[1]) <= 0.0050001);
        }
    }
    #[test]
    fn legacy_arc_matches_kicad_center_start_and_signed_sweep() {
        for (angle, y) in [(90., 1.), (-90., -1.)] {
            let n =
                parse_sexpr(&format!("(gr_arc (start 0 0) (end 1 0) (angle {angle}))")).unwrap();
            let pts = points(n.as_list().unwrap(), "gr_arc").unwrap().unwrap();
            assert_eq!(pts[0], [1., 0.]);
            let end = pts.last().unwrap();
            assert!(end[0].abs() < 1e-9);
            assert!((end[1] - y).abs() < 1e-9);
        }
    }
    #[test]
    fn invalid_and_unimplemented_graphics_are_distinct() {
        let n = parse_sexpr("(gr_circle (center 0 0) (end nan 0))").unwrap();
        assert!(points(n.as_list().unwrap(), "gr_circle").is_err());
        let n = parse_sexpr("(gr_poly (fill solid) (pts (xy 0 0) (xy 1 0) (xy 1 1)))").unwrap();
        assert_eq!(
            points(n.as_list().unwrap(), "gr_poly")
                .unwrap()
                .unwrap()
                .len(),
            4
        );
    }
}
