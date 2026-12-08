//! Lower embedded KiCad custom pad copper to the native same-pin lands used by
//! routing, connectivity and Gerber. Keep the original definition for process layers.
use super::{atom, encode, find_child, required_number, val, SExpr};

struct Land {
    shape: &'static str,
    center: [f64; 2],
    size: [f64; 2],
    corner_radius: f64,
    angle: f64,
}

fn point(items: &[SExpr], key: &str) -> Result<[f64; 2], String> {
    Ok([
        required_number(items, key, 1)?,
        required_number(items, key, 2)?,
    ])
}

fn rectangle(a: [f64; 2], b: [f64; 2], stroke: f64) -> Result<Land, String> {
    let w = (b[0] - a[0]).abs();
    let h = (b[1] - a[1]).abs();
    if w == 0. || h == 0. {
        return Err("degenerate filled rectangle".into());
    }
    Ok(Land {
        shape: if stroke == 0. { "rect" } else { "roundrect" },
        center: [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.],
        size: [w + stroke, h + stroke],
        corner_radius: stroke / 2.,
        angle: 0.,
    })
}

type Segment = ([f64; 2], [f64; 2]);

// Every expanded land is consumed by pad resolution, clearance checks and routing.
const MAX_LANDS: usize = 4096;

fn polygon_edges(items: &[SExpr]) -> Result<Vec<Segment>, String> {
    let pts = find_child(items, "pts").ok_or("missing polygon points")?;
    let mut points = Vec::new();
    for p in &pts[1..] {
        let xy = p.as_list().ok_or("invalid polygon point")?;
        if xy.len() != 3 || atom(&xy[0]) != "xy" {
            return Err("expected polygon xy coordinates".into());
        }
        let coord = |i: usize| {
            atom(&xy[i])
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or("invalid polygon coordinate")
        };
        points.push([coord(1)?, coord(2)?]);
    }
    if points.first() == points.last() {
        points.pop();
    }
    if points.len() < 3 {
        return Err("too few polygon vertices".into());
    }
    if points.len() > MAX_LANDS {
        return Err("polygon has too many vertices for native land expansion".into());
    }
    let edges: Vec<_> = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&a, &b)| (a, b))
        .collect();
    for (i, &(a, b)) in edges.iter().enumerate() {
        let c = edges[(i + 1) % edges.len()].1;
        let ab = [b[0] - a[0], b[1] - a[1]];
        let bc = [c[0] - b[0], c[1] - b[1]];
        if a == b || (ab[0] * bc[1] == ab[1] * bc[0] && ab[0] * bc[0] + ab[1] * bc[1] < 0.) {
            return Err("degenerate polygon edge".into());
        }
        for (j, &(c, d)) in edges.iter().enumerate().skip(i + 2) {
            if i == 0 && j + 1 == edges.len() {
                continue;
            }
            if crate::common::geometry::segment_segment_distance(
                a.into(),
                b.into(),
                c.into(),
                d.into(),
            ) == 0.
            {
                return Err("self-intersecting polygon".into());
            }
        }
    }
    Ok(edges)
}

/// A vertical slab is bounded by two lines. Split along a diagonal, then drop
/// each triangle's altitude onto its longest edge so both pieces are right triangles.
fn triangle_lands(vertices: [[f64; 2]; 3], out: &mut Vec<Land>) {
    let delta = |a: [f64; 2], b: [f64; 2]| [a[0] - b[0], a[1] - b[1]];
    let dot = |a: [f64; 2], b: [f64; 2]| a[0] * b[0] + a[1] * b[1];
    let length = |d: [f64; 2]| d[0].hypot(d[1]);
    let longest = (0..3)
        .max_by(|&i, &j| {
            length(delta(vertices[i], vertices[(i + 1) % 3]))
                .total_cmp(&length(delta(vertices[j], vertices[(j + 1) % 3])))
        })
        .unwrap();
    let (p, q, r) = (
        vertices[longest],
        vertices[(longest + 1) % 3],
        vertices[(longest + 2) % 3],
    );
    let emit = |f: [f64; 2], a: [f64; 2], b: [f64; 2], out: &mut Vec<Land>| {
        let (mut u, mut v) = (delta(a, f), delta(b, f));
        let det = u[0] * v[1] - u[1] * v[0];
        if det == 0. {
            return;
        }
        if det < 0. {
            std::mem::swap(&mut u, &mut v);
        }
        out.push(Land {
            shape: "right_triangle",
            center: [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.],
            size: [length(u), length(v)],
            corner_radius: 0.,
            angle: -u[1].atan2(u[0]).to_degrees(),
        });
    };
    if dot(delta(p, r), delta(q, r)) == 0. {
        emit(r, p, q, out);
    } else {
        let edge = delta(q, p);
        let t = dot(delta(r, p), edge) / dot(edge, edge);
        let f = [p[0] + t * edge[0], p[1] + t * edge[1]];
        emit(f, p, r, out);
        emit(f, q, r, out);
    }
}

/// Decompose the polygon interior in vertical slabs. Stroked edges keep their
/// round caps. Zero-width sloping edges keep their exact triangular boundary.
fn polygon_lands(items: &[SExpr], stroke: f64) -> Result<Vec<Land>, String> {
    let edges = polygon_edges(items)?;
    let sloping = edges.iter().any(|(a, b)| a[0] != b[0] && a[1] != b[1]);
    let mut lands = Vec::new();
    if sloping && stroke > 0. {
        // The exact outer copper boundary is the union of the round-ended
        // edge strokes. Keep the long axis in KiCad's angle convention.
        for &(a, b) in &edges {
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            lands.push(Land {
                shape: "oval",
                center: [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.],
                size: [dx.hypot(dy) + stroke, stroke],
                corner_radius: 0.,
                angle: -dy.atan2(dx).to_degrees(),
            });
        }
    }
    let mut xs: Vec<_> = edges.iter().map(|(a, _)| a[0]).collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    for slab in xs.windows(2) {
        let mut spans = Vec::new();
        for &(a, b) in &edges {
            if a[0].min(b[0]) > slab[0] || a[0].max(b[0]) < slab[1] {
                continue;
            }
            let at = |x| a[1] + (b[1] - a[1]) * ((x - a[0]) / (b[0] - a[0]));
            spans.push([at(slab[0]), at(slab[1])]);
        }
        spans.sort_by(|a, b| (a[0] + a[1]).total_cmp(&(b[0] + b[1])));
        for pair in spans.as_chunks::<2>().0 {
            let (low, high) = (pair[0], pair[1]);
            // The rectangle lies wholly inside the trapezoid. At both
            // boundaries any omitted wedge is within the stroke radius of
            // its edge. No staircase becomes part of the copper outline.
            let drift = (low[1] - low[0]).abs().max((high[1] - high[0]).abs());
            if stroke == 0. && drift > 0. {
                let (x, y) = (slab[0], slab[1]);
                let (a, b, c, d) = ([x, low[0]], [y, low[1]], [y, high[1]], [x, high[0]]);
                triangle_lands([a, b, c], &mut lands);
                triangle_lands([a, c, d], &mut lands);
                if lands.len() > MAX_LANDS {
                    return Err("polygon exceeds the native land expansion limit".into());
                }
                continue;
            }
            let count = if drift == 0. {
                1.
            } else {
                (drift / (stroke / 2.)).ceil().max(1.)
            };
            if count > MAX_LANDS as f64 || lands.len() + count as usize > MAX_LANDS {
                return Err("polygon exceeds the native land expansion limit".into());
            }
            for i in 0..count as usize {
                let t = i as f64 / count;
                let u = (i + 1) as f64 / count;
                let lerp = |p: [f64; 2], t: f64| p[0] + (p[1] - p[0]) * t;
                let bottom = lerp(low, t).max(lerp(low, u));
                let top = lerp(high, t).min(lerp(high, u));
                if bottom < top {
                    lands.push(rectangle(
                        [lerp([slab[0], slab[1]], t), bottom],
                        [lerp([slab[0], slab[1]], u), top],
                        stroke,
                    )?);
                }
            }
        }
    }
    Ok(lands)
}

fn primitive(p: &[SExpr]) -> Result<Vec<Land>, String> {
    let kind = p.first().map(atom).unwrap_or("");
    if find_child(p, "is_proxy").is_some() || val(p, "fill", 1) != "yes" {
        return Err(format!("unsupported {kind} fill or proxy"));
    }
    let width = required_number(p, "width", 1)?;
    if width < 0. {
        return Err(format!("negative {kind} width"));
    }
    match kind {
        "gr_rect" => Ok(vec![rectangle(
            point(p, "start")?,
            point(p, "end")?,
            width,
        )?]),
        "gr_poly" => polygon_lands(p, width).map_err(|e| format!("gr_poly: {e}")),
        "gr_circle" => {
            let center = point(p, "center")?;
            let end = point(p, "end")?;
            let diameter = 2. * (center[0] - end[0]).hypot(center[1] - end[1]) + width;
            Ok(vec![Land {
                shape: "circle",
                center,
                size: [diameter; 2],
                corner_radius: 0.,
                angle: 0.,
            }])
        }
        _ => Err(format!("unsupported {kind} with width {width}")),
    }
}

fn custom_lands(pad: &[SExpr], fp_angle: f64) -> Result<Vec<String>, String> {
    let layers = find_child(pad, "layers").ok_or("missing layers")?;
    let copper: Vec<_> = layers[1..]
        .iter()
        .map(atom)
        .filter(|s| s.ends_with(".Cu"))
        .collect();
    if atom(&pad[2]) != "smd"
        || !matches!(copper.as_slice(), ["F.Cu"] | ["B.Cu"])
        || ["drill", "offset", "padstack"]
            .iter()
            .any(|key| find_child(pad, key).is_some())
    {
        return Err("unsupported pad type, offset or layer stack".into());
    }
    let opts = find_child(pad, "options").ok_or("missing anchor options")?;
    let size = point(pad, "size")?;
    let shape = match val(opts, "anchor", 1) {
        "rect" => "rect",
        "circle" if size[0] == size[1] => "circle",
        _ => return Err("unsupported anchor geometry".into()),
    };
    let mut lands = vec![Land {
        shape,
        center: [0.; 2],
        size,
        corner_radius: 0.,
        angle: 0.,
    }];
    if let Some(primitives) = find_child(pad, "primitives") {
        for p in &primitives[1..] {
            let pieces = primitive(p.as_list().ok_or("invalid primitive")?)?;
            if lands.len() + pieces.len() > MAX_LANDS {
                return Err("custom pad exceeds the native land expansion limit".into());
            }
            lands.extend(pieces);
        }
    }
    let pin = encode(&pad[1]);
    let at = point(pad, "at")?;
    let angle = super::num(pad, "at", 3);
    // The embedded pad angle is absolute. Its anchor position is in footprint
    // coordinates. The normal importer applies the footprint rotation later.
    let (sin, cos) = (fp_angle - angle).to_radians().sin_cos();
    let layers = layers.iter().map(encode).collect::<Vec<_>>().join(" ");
    lands
        .into_iter()
        .map(|land| {
            let [dx, dy] = land.center;
            let x = at[0] + dx * cos - dy * sin;
            let y = at[1] + dx * sin + dy * cos;
            let [w, h] = land.size;
            if ![x, y, w, h].iter().all(|v| v.is_finite()) || w <= 0. || h <= 0. {
                return Err("invalid land geometry".into());
            }
            let corner = if land.corner_radius > 0. {
                format!(" (roundrect_rratio {})", land.corner_radius / w.min(h))
            } else {
                String::new()
            };
            let angle = angle + land.angle;
            Ok(format!(
                "(pad {pin} smd {} (at {x} {y} {angle}) (size {w} {h}){corner} ({layers}))",
                land.shape
            ))
        })
        .collect()
}

pub(super) fn footprint_geometry(
    items: &[SExpr],
    refdes: &str,
) -> Result<(String, Vec<String>), String> {
    let mut fields = Vec::with_capacity(items.len());
    let mut originals = Vec::new();
    for node in items {
        let pad = node
            .as_list()
            .filter(|v| v.first().map(atom) == Some("pad"));
        if pad.and_then(|v| v.get(3)).map(atom) == Some("right_triangle") {
            return Err(format!(
                "Unsupported source pad shape right_triangle in {refdes}"
            ));
        }
        if let Some(pad) = pad.filter(|v| v.get(3).map(atom) == Some("custom")) {
            // Mask/paste-only SMD apertures have no conductive land. Keep the
            // source for review and let the ordinary footprint parser skip them.
            if atom(&pad[2]) == "smd"
                && find_child(pad, "layers").is_some_and(|ls| {
                    ls.len() > 1 && ls[1..].iter().all(|v| !atom(v).ends_with(".Cu"))
                })
            {
                originals.push(encode(node));
                fields.push(encode(node));
                continue;
            }
            fields.extend(custom_lands(pad, super::num(items, "at", 3)).map_err(|e| {
                format!("Unsupported custom pad in {refdes}.{}: {e}", atom(&pad[1]))
            })?);
            originals.push(encode(node));
        } else {
            fields.push(encode(node));
        }
    }
    Ok((format!("({})", fields.join(" ")), originals))
}

#[cfg(test)]
mod tests {
    use super::super::read;

    fn board(primitive: &str) -> String {
        format!(
            r#"(kicad_pcb (version 20251028)
          (footprint "Example" (layer B.Cu) (at 10 20 90) (property "Reference" "U1")
            (pad "1" smd custom (at 2 0 180) (size 2 1) (layers B.Cu B.Mask)
              (net GND) (options (anchor rect)) (primitives {primitive}))))"#
        )
    }

    #[test]
    fn retains_rotated_back_side_lands_and_one_electrical_pin_through_archive() {
        let input = board("(gr_poly (pts (xy 1 -0.5) (xy 3 -0.5) (xy 3 0.5) (xy 1 0.5) (xy 1 -0.5)) (width 0) (fill yes))
            (gr_circle (center -1 0) (end -1 0.5) (width 0.2) (fill yes))");
        let p = read(&input).unwrap();
        let files = crate::project_archive::project_files(&p).unwrap();
        let p = crate::project_archive::files_project(&files).unwrap();
        let part = &p.board.parts[0];
        let fp = &p.library.footprints[&part.footprint_ref];
        assert_eq!(p.schematic.nets[0].pins.len(), 1);
        assert_eq!(fp["source_custom_pads"].as_array().unwrap().len(), 1);
        let pads = fp["pads"].as_array().unwrap();
        assert_eq!(pads.len(), 3);
        for (pad, (x, y, w, h, shape)) in pads.iter().zip([
            (100., 180., 20., 10., "rect"),
            (80., 180., 20., 10., "rect"),
            (110., 180., 12., 12., "circle"),
        ]) {
            assert_eq!(pad["pin"], "1");
            assert_eq!(pad["shape"], shape);
            assert!(!pad["opposite_side"].as_bool().unwrap_or(false));
            let num = |key: &str| pad[key].as_f64().unwrap();
            assert!((part.x + num("x") + w / 2. - x).abs() < 1e-6);
            assert!((part.y + num("y") + h / 2. - y).abs() < 1e-6);
            assert!((num("width") - w).abs() < 1e-6 && (num("height") - h).abs() < 1e-6);
        }
    }

    #[test]
    fn stroked_polygon_preserves_the_notch_and_outline_in_both_windings() {
        use board_engine_rs::common::pad_geometry::Land as Copper;
        let coords = [
            [0., 0.],
            [3., 0.],
            [3., 1.],
            [2., 1.],
            [2., 2.],
            [0.5, 2.],
            [0., 1.5],
        ];
        let area = |pts: Vec<[f64; 2]>| {
            let text = pts
                .iter()
                .map(|p| format!("(xy {} {})", p[0], p[1]))
                .collect::<Vec<_>>()
                .join(" ");
            let node = board_engine_rs::kicad_symbol::parse_sexpr(&format!(
                "(gr_poly (pts {text}) (width 0.1) (fill yes))"
            ))
            .unwrap();
            super::primitive(node.as_list().unwrap())
                .unwrap()
                .into_iter()
                .map(|v| {
                    Copper::new(
                        v.center[0],
                        v.center[1],
                        v.size[0],
                        v.size[1],
                        v.shape,
                        v.corner_radius / v.size[0].min(v.size[1]),
                        -v.angle,
                    )
                })
                .collect::<Vec<_>>()
        };
        for lands in [
            area(coords.to_vec()),
            area(coords.into_iter().rev().collect()),
        ] {
            let touches = |x, y| lands.iter().any(|l| l.point_sdf(x, y) <= 1e-10);
            assert!(touches(0.25, 1.81)); // Within the diagonal 0.05 mm stroke.
            assert!(!touches(0.25, 1.84));
            assert!(touches(2.5, 1.04));
            assert!(!touches(2.5, 1.06)); // Open notch.
            assert!(touches(0.25, 1.72)); // Interior between the diagonal and the anchor.
        }
    }

    #[test]
    fn concave_zero_stroke_pad_keeps_tip_and_notch_in_both_windings() {
        let pts = [
            "0.5 -0.75",
            "-0.65 -0.75",
            "-0.15 0",
            "-0.65 0.75",
            "0.5 0.75",
        ];
        for reversed in [false, true] {
            let mut vertices = pts.to_vec();
            if reversed {
                vertices.reverse();
            }
            let pts = vertices
                .iter()
                .map(|p| format!("(xy {p})"))
                .collect::<Vec<_>>()
                .join(" ");
            let node = board_engine_rs::kicad_symbol::parse_sexpr(&format!(
                "(gr_poly (pts {pts}) (width 0) (fill yes))"
            ))
            .unwrap();
            let pieces = super::primitive(node.as_list().unwrap()).unwrap();
            let contains = |x, y| {
                pieces.iter().any(|p| {
                    crate::common::pad_geometry::Land::new(
                        p.center[0],
                        p.center[1],
                        p.size[0],
                        p.size[1],
                        p.shape,
                        0.,
                        -p.angle,
                    )
                    .point_sdf(x, y)
                        <= 1e-10
                })
            };
            assert!(contains(-0.63, 0.74));
            assert!(!contains(-0.60, 0.65));
            assert!(!contains(-0.40, 0.));
            assert!(contains(-0.10, 0.));
        }
    }

    #[test]
    fn zero_width_mask_rectangle_uses_its_explicit_fill() {
        let input = board("").replace("(pad \"1\"", "(fp_rect (start -1 -2) (end 1 2) (stroke (width 0)) (fill yes) (layer B.Mask)) (pad \"1\"");
        let p = read(&input).unwrap();
        let g = &p.board.mask_graphics[0];
        assert!(g.filled && g.width == 0. && g.points.len() >= 4);
        assert!(read(&input.replace("(fill yes)", "(fill no)")).is_err());
    }

    #[test]
    fn process_only_custom_pad_produces_no_copper() {
        let input = board("(gr_poly (pts (xy 0 0) (xy 1 0) (xy 0 1)) (width 0) (fill yes))")
            .replace("(layers B.Cu B.Mask)", "(layers B.Paste)");
        let p = read(&input).unwrap();
        let fp = &p.library.footprints[&p.board.parts[0].footprint_ref];
        assert!(fp["pads"].as_array().unwrap().is_empty());
        assert_eq!(fp["source_custom_pads"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn never_turns_nonrectangular_or_unfilled_copper_into_a_solid_box() {
        for primitive in [
            "(gr_poly (pts (xy 0 0) (xy 2 1) (xy 2 0) (xy 0 1)) (width 0) (fill yes))",
            "(gr_rect (start 0 0) (end 2 1) (width 0) (fill no))",
            "(gr_poly (pts (xy 0 0) (xy 4 0) (xy 4 2) (xy 2 2) (xy 2 -1) (xy 0 -1)) (width 0.01) (fill yes))",
        ] {
            assert!(read(&board(primitive))
                .unwrap_err()
                .contains("custom pad in U1.1"));
        }
    }
}
