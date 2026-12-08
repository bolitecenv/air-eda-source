//! Saved KiCad zone copper and settings, read straight from the board file.
//!
//! KiCad stores each filled area "fractured": one ring in which every hole is
//! joined to the outline by a zero-width bridge (two coincident edges walked in
//! opposite directions). Reading it back means removing those bridge pairs,
//! which leaves the outline and hole rings, and then normalising the layer's
//! rings with a non-zero union, the way KiCad's own `Unfracture` does. Nothing
//! is refilled: the copper is exactly what KiCad saved.
use super::{atom, encode, layer, val};
use crate::kicad_symbol::{find_child, parse_sexpr, SExpr};
use core_rs::{CopperShape, ImportedZoneFill, ImportedZoneFills, Project};
use i_overlay::{
    core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule},
    i_float::int::point::IntPoint,
};
use serde::Deserialize;
use std::collections::HashMap;

/// Names the reader in `ImportedZoneFills::engine`.
const ENGINE: &str = "AIR-eda KiCad file reader 1";

/// One copper layer of one saved zone.
#[derive(Deserialize)]
struct SourceZone {
    layer: String,
    net_name: String,
    boundary: Vec<CopperShape>,
    regions: Vec<CopperShape>,
    priority: u32,
    min_thickness: f64,
    thermal_gap: f64,
    spoke_width: f64,
    pad_connection: String,
    fill_mode: String,
    filled: bool,
    needs_refill: bool,
}

/// A KiCad length (millimetres, at most six decimals) in nanometres, exactly.
pub(super) fn nanometres(text: &str) -> Option<i64> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty() && fraction.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let mut value: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    value = value.checked_mul(1_000_000)?;
    let mut scale = 100_000;
    for (i, digit) in fraction.bytes().enumerate() {
        let d = i64::from(digit - b'0');
        if i < 6 {
            value += d * scale;
            scale /= 10;
        } else if i == 6 {
            // Beyond a nanometre: round half away from zero, as KiCad does.
            if d >= 5 {
                value += 1;
            }
        }
    }
    Some(if negative { -value } else { value })
}

/// Canvas units (tenths of a millimetre) of a nanometre coordinate.
fn canvas(p: IntPoint<i64>) -> [f64; 2] {
    [p.x as f64 / 100_000.0, p.y as f64 / 100_000.0]
}

/// The `(pts (xy x y) ...)` of a node, in nanometres. Arcs are refused: the
/// importer's zone outlines carry straight segments only.
fn ring(node: &[SExpr]) -> Result<Vec<IntPoint<i64>>, String> {
    let pts = find_child(node, "pts").ok_or("zone polygon without points")?;
    pts.iter()
        .skip(1)
        .filter_map(SExpr::as_list)
        .map(|p| match p.first().map(atom) {
            Some("xy") => {
                let x = p.get(1).map(atom).and_then(nanometres);
                let y = p.get(2).map(atom).and_then(nanometres);
                x.zip(y)
                    .map(|(x, y)| IntPoint::new(x, y))
                    .ok_or_else(|| "invalid zone point".to_string())
            }
            Some("arc") => Err("zone polygons with arcs are not supported".into()),
            other => Err(format!("unexpected zone point {other:?}")),
        })
        .collect()
}

/// Remove the zero-width bridges of a fractured ring, returning its outline
/// and hole rings (in no particular order). A bridge is an edge whose exact
/// reverse is also an edge of the ring.
fn unfracture(points: &[IntPoint<i64>]) -> Vec<Vec<IntPoint<i64>>> {
    let mut lc: Vec<IntPoint<i64>> = Vec::with_capacity(points.len());
    for &p in points {
        if lc.last() != Some(&p) {
            lc.push(p);
        }
    }
    while lc.len() > 1 && lc.first() == lc.last() {
        lc.pop();
    }
    let n = lc.len();
    if n < 3 {
        return Vec::new();
    }
    let edge = |i: usize| (lc[i], lc[(i + 1) % n]);
    let mut first: HashMap<(IntPoint<i64>, IntPoint<i64>), usize> = HashMap::with_capacity(n);
    for i in 0..n {
        first.entry(edge(i)).or_insert(i);
    }
    let mut next: Vec<usize> = (0..n).map(|i| (i + 1) % n).collect();
    let mut dead = vec![false; n];
    for i in 0..n {
        let (a, b) = edge(i);
        let Some(&j) = first.get(&(b, a)) else {
            continue;
        };
        if j >= i || dead[i] || dead[j] {
            continue;
        }
        // Splice both bridge edges out: the edge before each one now
        // continues after the other.
        next[(j + n - 1) % n] = (i + 1) % n;
        next[(i + n - 1) % n] = (j + 1) % n;
        dead[i] = true;
        dead[j] = true;
    }
    let mut used = vec![false; n];
    let mut loops = Vec::new();
    for start in 0..n {
        if dead[start] || used[start] {
            continue;
        }
        let mut walk = Vec::new();
        let mut e = start;
        while !used[e] && !dead[e] {
            used[e] = true;
            walk.push(lc[e]);
            e = next[e];
        }
        if walk.len() >= 3 {
            loops.push(walk);
        }
    }
    loops
}

/// Files older than this may store each filled area as the centre line of a
/// pen as wide as the zone's minimum thickness (KiCad 5's "stroked" fill).
/// KiCad grows such areas by half that thickness when it opens the file,
/// unless the zone says `(filled_areas_thickness no)`.
const STROKED_FILL_BEFORE: u64 = 20_250_210;
/// KiCad's `ARC_HIGH_DEF`, the board's arc approximation error.
const ARC_HIGH_DEF_NM: i64 = 5_000;

/// KiCad's `GetArcToSegmentCount` for a full circle.
fn circle_segments(radius: i64, max_error: i64) -> i64 {
    let rel = max_error.max(1) as f64 / radius.max(1) as f64;
    let increment = (1.0 - rel).acos().to_degrees() * 2.0;
    // At least eight segments per circle (a NaN increment also yields 45°).
    let increment = if increment.is_nan() || increment > 45.0 {
        45.0
    } else {
        increment
    };
    ((360.0 / increment).round() as i64).max(2)
}

fn shoelace(ring: &[IntPoint<i64>]) -> i128 {
    (0..ring.len())
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            a.x as i128 * b.y as i128 - b.x as i128 * a.y as i128
        })
        .sum()
}

/// Grow shapes by `amount` with round corners, point for point as KiCad's
/// `Inflate(amount, ROUND_ALL_CORNERS, max_error)` does through Clipper2's
/// polygon offset, then merge the result with a positive union.
fn inflate_round(
    shapes: Vec<Vec<Vec<IntPoint<i64>>>>,
    amount: i64,
    max_error: i64,
) -> Vec<Vec<Vec<IntPoint<i64>>>> {
    use std::f64::consts::PI;
    let delta = amount as f64;
    let segments = circle_segments(amount, max_error).max(6) as f64;
    let arc_tolerance = delta * (1.0 - (PI / segments).cos());
    let steps_per_360 = (PI / (1.0 - arc_tolerance.min(delta) / delta).acos()).min(delta * PI);
    let steps_per_rad = steps_per_360 / (2.0 * PI);
    let (step_sin, step_cos) = (2.0 * PI / steps_per_360).sin_cos();
    let round = |x: f64, y: f64| IntPoint::new(x.round() as i64, y.round() as i64);
    let mut out = Vec::new();
    for shape in shapes {
        for (index, mut path) in shape.into_iter().enumerate() {
            // Union output orientation: outline positive, holes negative.
            if (shoelace(&path) > 0) != (index == 0) {
                path.reverse();
            }
            path.dedup();
            while path.len() > 1 && path.first() == path.last() {
                path.pop();
            }
            let n = path.len();
            if n < 3 {
                continue;
            }
            let normals: Vec<(f64, f64)> = (0..n)
                .map(|i| {
                    let (a, b) = (path[i], path[(i + 1) % n]);
                    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
                    let f = 1.0 / dx.hypot(dy);
                    (dy * f, -dx * f)
                })
                .collect();
            let mut offset = Vec::with_capacity(n * 4);
            let mut k = n - 1;
            for j in 0..n {
                let (pt, nj, nk) = (path[j], normals[j], normals[k]);
                let (px, py) = (pt.x as f64, pt.y as f64);
                let sin_a = (nj.1 * nk.0 - nk.1 * nj.0).clamp(-1.0, 1.0);
                let cos_a = nj.0 * nk.0 + nj.1 * nk.1;
                if cos_a > -0.999 && sin_a * delta < 0.0 {
                    // Concave corner: both offset ends and the vertex itself;
                    // the union removes the overlap.
                    offset.push(round(px + nk.0 * delta, py + nk.1 * delta));
                    offset.push(pt);
                    offset.push(round(px + nj.0 * delta, py + nj.1 * delta));
                } else {
                    let angle = sin_a.atan2(cos_a);
                    let (mut vx, mut vy) = (nk.0 * delta, nk.1 * delta);
                    offset.push(round(px + vx, py + vy));
                    let steps = (steps_per_rad * angle.abs()).ceil() as i64;
                    for _ in 1..steps {
                        (vx, vy) = (vx * step_cos - step_sin * vy, vx * step_sin + vy * step_cos);
                        offset.push(round(px + vx, py + vy));
                    }
                    offset.push(round(px + nj.0 * delta, py + nj.1 * delta));
                }
                k = j;
            }
            out.push(offset);
        }
    }
    Overlay::from_subj(&out).overlay(OverlayRule::Subject, FillRule::Positive)
}

/// The filled copper of one layer: every saved area unfractured, then
/// normalised together with a non-zero union. A stroked (legacy) fill is then
/// grown by half the pen width, as KiCad does when it opens the file.
fn layer_regions(
    fills: &[&[SExpr]],
    stroke_width: Option<i64>,
) -> Result<Vec<CopperShape>, String> {
    let mut contours = Vec::new();
    for fill in fills {
        contours.extend(unfracture(&ring(fill)?));
    }
    if contours.is_empty() {
        return Ok(Vec::new());
    }
    let mut shapes = Overlay::from_subj(&contours).overlay(OverlayRule::Subject, FillRule::NonZero);
    if let Some(width) = stroke_width.filter(|w| *w > 0) {
        shapes = inflate_round(shapes, width / 2, ARC_HIGH_DEF_NM / 2);
        shapes = Overlay::from_subj(&shapes).overlay(OverlayRule::Subject, FillRule::NonZero);
    }
    Ok(shapes
        .into_iter()
        .map(|shape| {
            let mut rings = shape
                .into_iter()
                .map(|r| r.into_iter().map(canvas).collect());
            CopperShape {
                outline: rings.next().unwrap_or_default(),
                holes: rings.collect(),
            }
        })
        .collect())
}

/// The board's copper layer names, in file order.
fn board_copper_layers(nodes: &[SExpr]) -> Vec<String> {
    find_child(nodes, "layers")
        .map(|layers| {
            layers
                .iter()
                .skip(1)
                .filter_map(SExpr::as_list)
                .filter_map(|l| l.get(1).map(atom))
                .filter(|name| name.ends_with(".Cu"))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn zone_layers(zone: &[SExpr], board: &[String]) -> Vec<String> {
    let named: Vec<&str> = match find_child(zone, "layers") {
        Some(list) => list.iter().skip(1).map(atom).collect(),
        None => vec![val(zone, "layer", 1)],
    };
    let mut out = Vec::new();
    for name in named {
        let expanded: Vec<String> = match name {
            "*.Cu" => board.to_vec(),
            "F&B.Cu" => vec!["F.Cu".into(), "B.Cu".into()],
            _ if name.ends_with(".Cu") => vec![name.to_owned()],
            _ => vec![],
        };
        for layer in expanded {
            if !out.contains(&layer) {
                out.push(layer);
            }
        }
    }
    out
}

fn mm_to_canvas(text: &str) -> Option<f64> {
    nanometres(text).map(|nm| nm as f64 / 100_000.0)
}

/// Every copper layer of every saved (non rule-area) zone in the file.
fn source_zones(content: &str) -> Result<Vec<SourceZone>, String> {
    let root = parse_sexpr(content).ok_or("Invalid KiCad source")?;
    let nodes = root.as_list().ok_or("Invalid KiCad source")?;
    let board_layers = board_copper_layers(nodes);
    let version: u64 = find_child(nodes, "version")
        .and_then(|v| v.get(1))
        .map(atom)
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut zones = Vec::new();
    for zone in nodes
        .iter()
        .filter_map(SExpr::as_list)
        .filter(|n| n.first().map(atom) == Some("zone"))
    {
        if find_child(zone, "keepout").is_some() || find_child(zone, "rule_area").is_some() {
            continue;
        }
        let net_name = match find_child(zone, "net_name") {
            Some(n) => n.get(1).map(atom).unwrap_or("").to_owned(),
            None => val(zone, "net", 1).to_owned(),
        };
        let mut contours = zone
            .iter()
            .filter_map(SExpr::as_list)
            .filter(|n| n.first().map(atom) == Some("polygon"));
        let outline = ring(contours.next().ok_or("zone without an outline")?)?;
        let holes = contours.map(ring).collect::<Result<Vec<_>, _>>()?;
        let boundary = vec![CopperShape {
            outline: outline.into_iter().map(canvas).collect(),
            holes: holes
                .into_iter()
                .map(|h| h.into_iter().map(canvas).collect())
                .collect(),
        }];
        let fill = find_child(zone, "fill");
        let fill_value = |key: &str| {
            fill.and_then(|f| find_child(f, key))
                .and_then(|v| v.get(1))
                .map(atom)
        };
        let setting = |text: Option<&str>, default: f64| -> Result<f64, String> {
            text.map_or(Ok(default), |t| {
                mm_to_canvas(t).ok_or_else(|| format!("invalid zone setting {t}"))
            })
        };
        let pad_connection = match find_child(zone, "connect_pads")
            .and_then(|c| c.get(1))
            .and_then(SExpr::as_atom)
        {
            Some("yes") => "solid",
            Some("no") => "none",
            Some("thru_hole_only") => "tht_thermal",
            _ => "thermal",
        };
        let fills: Vec<&[SExpr]> = zone
            .iter()
            .filter_map(SExpr::as_list)
            .filter(|n| n.first().map(atom) == Some("filled_polygon"))
            .collect();
        let stroked = version < STROKED_FILL_BEFORE
            && find_child(zone, "filled_areas_thickness")
                .and_then(|v| v.get(1))
                .map(atom)
                != Some("no");
        let stroke_width = if stroked {
            let text = find_child(zone, "min_thickness")
                .and_then(|v| v.get(1))
                .map(atom);
            Some(
                text.and_then(nanometres)
                    .ok_or("a stroked zone fill without a valid min_thickness")?,
            )
        } else {
            None
        };
        for layer in zone_layers(zone, &board_layers) {
            let on_layer: Vec<&[SExpr]> = fills
                .iter()
                .copied()
                .filter(|f| {
                    let named = val(f, "layer", 1);
                    // Old single-layer files omit the fill's layer.
                    named == layer
                        || (named.is_empty() && zone_layers(zone, &board_layers).len() == 1)
                })
                .collect();
            zones.push(SourceZone {
                layer,
                net_name: net_name.clone(),
                boundary: boundary.clone(),
                regions: layer_regions(&on_layer, stroke_width)?,
                priority: find_child(zone, "priority")
                    .and_then(|p| p.get(1))
                    .map(atom)
                    .map_or(Ok(0), |p| {
                        p.parse().map_err(|_| format!("invalid zone priority {p}"))
                    })?,
                min_thickness: setting(
                    find_child(zone, "min_thickness")
                        .and_then(|v| v.get(1))
                        .map(atom),
                    2.5,
                )?,
                thermal_gap: setting(fill_value("thermal_gap"), 5.0)?,
                spoke_width: setting(fill_value("thermal_bridge_width"), 5.0)?,
                pad_connection: pad_connection.into(),
                fill_mode: if fill_value("mode") == Some("hatch") {
                    "hatched"
                } else {
                    "solid"
                }
                .into(),
                filled: fill.and_then(|f| f.get(1)).and_then(SExpr::as_atom) == Some("yes"),
                needs_refill: find_child(zone, "filled_areas_thickness")
                    .and_then(|v| v.get(1))
                    .map(atom)
                    == Some("yes"),
            });
        }
    }
    Ok(zones)
}

fn convert(project: &Project, content: &str) -> Result<ImportedZoneFills, String> {
    bind(project, content, ENGINE.into(), source_zones(content)?)
}

/// Bind each read zone layer to the importer's zone of the same net, layer
/// and outline, and record its saved copper.
fn bind(
    project: &Project,
    content: &str,
    engine: String,
    zones: Vec<SourceZone>,
) -> Result<ImportedZoneFills, String> {
    struct NativeResult {
        engine: String,
        zones: Vec<SourceZone>,
    }
    let native = NativeResult { engine, zones };
    // Fixed copper polygons are zones here but not KiCad zones.
    let is_poly = |id: &str| id.ends_with("-poly");
    let source_zones = project
        .board
        .zones
        .iter()
        .filter(|z| !is_poly(&z.id))
        .count();
    if native.zones.len() != source_zones {
        return Err(format!(
            "Native zone count {} differs from source {}",
            native.zones.len(),
            source_zones
        ));
    }
    let source = parse_sexpr(content).ok_or("Invalid source")?;
    let nodes = source.as_list().unwrap();
    let mut records = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for zone in native.zones {
        if zone.needs_refill
            || zone.boundary.len() != 1
            || zone
                .boundary
                .iter()
                .chain(&zone.regions)
                .any(|s| !crate::common::imported_zones::shape_valid(s))
        {
            return Err("Missing, unsupported or stale native zone shape".into());
        }
        let physical_layer = layer(&zone.layer).ok_or("Unsupported native zone layer")?;
        let boundary = &zone.boundary[0].outline;
        let part = project
            .board
            .zones
            .iter()
            .find(|z| {
                !seen.contains(&z.id)
                    && !is_poly(&z.id)
                    && z.net_name == zone.net_name
                    && z.layer == physical_layer
                    && z.outline.len() == boundary.len()
                    && z.outline
                        .iter()
                        .zip(boundary)
                        .all(|(a, b)| (a[0] - b[0]).abs() < 0.0001 && (a[1] - b[1]).abs() < 0.0001)
            })
            .ok_or("Native zone boundary does not match the source zone")?;
        seen.insert(part.id.clone());
        let source_index: usize = part
            .id
            .split('-')
            .nth(1)
            .ok_or("Invalid source zone id")?
            .parse()
            .map_err(|_| "Invalid zone index")?;
        let definition = nodes.get(source_index).ok_or("Missing source zone")?;
        if definition.as_list().and_then(|n| n.first()).map(atom) != Some("zone") {
            return Err("Invalid source zone binding".into());
        }
        records.push(ImportedZoneFill {
            zone_id: part.id.clone(),
            priority: zone.priority,
            min_thickness: zone.min_thickness,
            thermal_gap: zone.thermal_gap,
            spoke_width: zone.spoke_width,
            pad_connection: zone.pad_connection,
            fill_mode: zone.fill_mode,
            filled: zone.filled,
            boundary: zone.boundary,
            regions: zone.regions,
            source_definition: encode(definition),
        });
    }
    // A fixed copper polygon's copper is exactly its outline.
    for zone in project.board.zones.iter().filter(|z| is_poly(&z.id)) {
        let index: usize = zone
            .id
            .split('-')
            .nth(1)
            .and_then(|i| i.parse().ok())
            .ok_or("Invalid polygon id")?;
        let definition = nodes.get(index).ok_or("Missing source polygon")?;
        if definition.as_list().and_then(|n| n.first()).map(atom) != Some("gr_poly") {
            return Err("Invalid source polygon binding".into());
        }
        let shape = CopperShape {
            outline: zone.outline.clone(),
            holes: vec![],
        };
        if !crate::common::imported_zones::shape_valid(&shape) {
            return Err(format!("Invalid copper polygon {}", zone.id));
        }
        records.push(ImportedZoneFill {
            zone_id: zone.id.clone(),
            priority: 0,
            min_thickness: 0.,
            thermal_gap: 0.,
            spoke_width: 0.,
            pad_connection: "solid".into(),
            fill_mode: "solid".into(),
            filled: true,
            boundary: vec![shape.clone()],
            regions: vec![shape],
            source_definition: encode(definition),
        });
    }
    records.sort_by(|a, b| a.zone_id.cmp(&b.zone_id));
    Ok(ImportedZoneFills {
        source_sha256: crate::project_archive::hash(content.as_bytes()),
        engine: native.engine,
        board_fingerprint: crate::common::imported_zones::board_fingerprint(project),
        geometry_sha256: crate::common::imported_zones::geometry_hash(&records),
        zones: records,
    })
}

pub(super) fn enrich(project: &mut Project, content: &str) {
    if project.board.zones.is_empty() {
        return;
    }
    match convert(project, content) {
        Ok(snapshot) => {
            let count = snapshot.zones.len();
            project.board.imported_zone_fills = Some(snapshot);
            if let Some(report) = &mut project.import_report {
                report
                    .findings
                    .retain(|f| f.code != "ZONE_FILL_REGENERATED");
                report.findings.push(core_rs::CadImportFinding{code:"ZONE_FILL_IMPORTED".into(),count,
                    message:"元のゾーン設定と保存済み銅箔を元ファイルから読み込みました。穴・優先度・サーマル接続を保持し、銅箔に関わる編集後は再充填が必要です。".into(),blocks_fabrication:false});
            }
        }
        Err(error) => {
            project
                .import_report
                .as_mut()
                .unwrap()
                .findings
                .push(core_rs::CadImportFinding {
                    code: "ZONE_NATIVE_IMPORT_UNAVAILABLE".into(),
                    count: project.board.zones.len(),
                    message: format!("元ゾーンの銅箔を取り込めませんでした: {error}"),
                    blocks_fabrication: true,
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nanometres_are_read_exactly() {
        assert_eq!(nanometres("35.338708"), Some(35_338_708));
        assert_eq!(nanometres("-0.5"), Some(-500_000));
        assert_eq!(nanometres("12"), Some(12_000_000));
        assert_eq!(nanometres(".25"), Some(250_000));
        assert_eq!(nanometres("1.0000005"), Some(1_000_001));
        assert_eq!(nanometres("1e3"), None);
        assert_eq!(nanometres(""), None);
    }

    fn p(x: i64, y: i64) -> IntPoint<i64> {
        IntPoint::new(x, y)
    }

    #[test]
    fn a_fractured_square_with_a_hole_comes_back_as_outline_and_hole() {
        // Outline 0..10 walked anticlockwise, bridged at (0,5)-(3,5) to a hole
        // 3..7 walked clockwise, then back over the same bridge.
        let fractured = [
            p(0, 0),
            p(10, 0),
            p(10, 10),
            p(0, 10),
            p(0, 5),
            p(3, 5),
            p(3, 7),
            p(7, 7),
            p(7, 3),
            p(3, 3),
            p(3, 5),
            p(0, 5),
        ];
        let mut loops = unfracture(&fractured);
        loops.sort_by_key(|l| l.len());
        assert_eq!(loops.len(), 2);
        let area = |l: &[IntPoint<i64>]| -> i64 {
            (0..l.len())
                .map(|i| {
                    let (a, b) = (l[i], l[(i + 1) % l.len()]);
                    a.x * b.y - b.x * a.y
                })
                .sum()
        };
        let areas: Vec<i64> = loops.iter().map(|l| area(l)).collect();
        assert!(areas.contains(&200) && areas.contains(&-32), "{areas:?}");
        let shapes = layer_regions_from(&fractured);
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes[0].holes.len(), 1);
    }

    fn layer_regions_from(points: &[IntPoint<i64>]) -> Vec<CopperShape> {
        let contours = unfracture(points);
        Overlay::from_subj(&contours)
            .overlay(OverlayRule::Subject, FillRule::NonZero)
            .into_iter()
            .map(|shape| {
                let mut rings = shape
                    .into_iter()
                    .map(|r| r.into_iter().map(canvas).collect());
                CopperShape {
                    outline: rings.next().unwrap(),
                    holes: rings.collect(),
                }
            })
            .collect()
    }

    /// The KiCad SDK's reading of the same file: the reference the file
    /// reader is compared with. Test-only.
    fn sdk_zones(content: &str) -> Result<(String, Vec<SourceZone>), String> {
        #[derive(Deserialize)]
        struct Sdk {
            engine: String,
            zones: Vec<SourceZone>,
        }
        let bytes = super::super::text::run_native(
            content,
            include_str!("../scripts/kicad_zone_geometry.py"),
        )?;
        let sdk: Sdk = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        Ok((sdk.engine, sdk.zones))
    }

    fn integer(shapes: &[CopperShape]) -> Vec<Vec<Vec<IntPoint<i64>>>> {
        shapes
            .iter()
            .map(|s| {
                std::iter::once(&s.outline)
                    .chain(&s.holes)
                    .enumerate()
                    .map(|(i, r)| {
                        let mut ring: Vec<IntPoint<i64>> = r
                            .iter()
                            .map(|v| {
                                IntPoint::new(
                                    (v[0] * 100_000.).round() as i64,
                                    (v[1] * 100_000.).round() as i64,
                                )
                            })
                            .collect();
                        let a: i128 = (0..ring.len())
                            .map(|k| {
                                let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
                                a.x as i128 * b.y as i128 - b.x as i128 * a.y as i128
                            })
                            .sum();
                        if (a > 0) != (i == 0) {
                            ring.reverse();
                        }
                        ring
                    })
                    .collect()
            })
            .collect()
    }

    fn area_nm2(shapes: &[Vec<Vec<IntPoint<i64>>>]) -> f64 {
        shapes
            .iter()
            .flatten()
            .map(|r| {
                (0..r.len())
                    .map(|k| {
                        let (a, b) = (r[k], r[(k + 1) % r.len()]);
                        a.x as f64 * b.y as f64 - b.x as f64 * a.y as f64
                    })
                    .sum::<f64>()
                    / 2.
            })
            .sum::<f64>()
            .abs()
    }

    /// Compare the file reader with the KiCad SDK on every board of a corpus
    /// directory. Settings must match exactly; copper must cover the same
    /// area to within 2 nm along its perimeter.
    #[test]
    #[ignore = "needs the KiCad SDK; set KICAD_ZONE_CORPUS to a directory of .kicad_pcb files"]
    fn the_file_reader_matches_the_kicad_sdk_on_a_corpus() {
        let dir = std::path::PathBuf::from(std::env::var("KICAD_ZONE_CORPUS").unwrap());
        let mut boards: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "kicad_pcb"))
            .collect();
        boards.sort();
        let mut failures = Vec::new();
        for path in boards {
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            let content = std::fs::read_to_string(&path).unwrap();
            let project = match crate::kicad_import::read(&content) {
                Ok(project) => project,
                Err(error) => {
                    eprintln!(
                        "{name}: the importer refuses the board ({error}); zones not compared"
                    );
                    continue;
                }
            };
            let sdk =
                sdk_zones(&content).and_then(|(engine, z)| bind(&project, &content, engine, z));
            let file =
                source_zones(&content).and_then(|z| bind(&project, &content, ENGINE.into(), z));
            let (sdk, file) = match (sdk, file) {
                (Ok(a), Ok(b)) => (a, b),
                (Err(a), Err(b)) => {
                    eprintln!("{name}: both refuse (sdk: {a}; file: {b})");
                    continue;
                }
                (a, b) => {
                    failures.push(format!("{name}: sdk {:?} vs file {:?}", a.err(), b.err()));
                    continue;
                }
            };
            assert_eq!(sdk.zones.len(), file.zones.len(), "{name}");
            let (mut shapes, mut holes, mut worst) = (0usize, 0usize, 0f64);
            for (a, b) in sdk.zones.iter().zip(&file.zones) {
                assert_eq!(a.zone_id, b.zone_id, "{name}");
                let settings = |z: &ImportedZoneFill| {
                    (
                        z.priority,
                        z.min_thickness,
                        z.thermal_gap,
                        z.spoke_width,
                        z.pad_connection.clone(),
                        z.fill_mode.clone(),
                        z.filled,
                        z.source_definition.clone(),
                    )
                };
                if settings(a) != settings(b) {
                    failures.push(format!(
                        "{name} {}: settings {:?} vs {:?}",
                        a.zone_id,
                        settings(a),
                        settings(b)
                    ));
                }
                if integer(&a.boundary) != integer(&b.boundary) {
                    failures.push(format!("{name} {}: boundary differs", a.zone_id));
                }
                let (ia, ib) = (integer(&a.regions), integer(&b.regions));
                let xor = Overlay::from_subj_and_clip(&ia, &ib)
                    .overlay(OverlayRule::Xor, FillRule::NonZero);
                let perimeter: f64 = ia
                    .iter()
                    .flatten()
                    .map(|r| {
                        (0..r.len())
                            .map(|k| {
                                let (p, q) = (r[k], r[(k + 1) % r.len()]);
                                ((p.x - q.x) as f64).hypot((p.y - q.y) as f64)
                            })
                            .sum::<f64>()
                    })
                    .sum();
                let difference = area_nm2(&xor);
                worst = worst.max(difference / perimeter.max(1.));
                if difference > 2. * perimeter {
                    failures.push(format!("{name} {}: copper differs by {difference:.0} nm2 over a {perimeter:.0} nm perimeter", a.zone_id));
                }
                let count =
                    |s: &[CopperShape]| (s.len(), s.iter().map(|x| x.holes.len()).sum::<usize>());
                if count(&a.regions) != count(&b.regions) {
                    failures.push(format!(
                        "{name} {}: regions/holes {:?} vs {:?}",
                        a.zone_id,
                        count(&a.regions),
                        count(&b.regions)
                    ));
                }
                shapes += b.regions.len();
                holes += b.regions.iter().map(|x| x.holes.len()).sum::<usize>();
            }
            eprintln!(
                "{name}: {} zone layers, {shapes} regions, {holes} holes; largest copper difference {worst:.3} nm2 per nm of edge",
                file.zones.len()
            );
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
