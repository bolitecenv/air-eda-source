//! Local-only artwork import. Never embed user-controlled SVG markup in the UI.
use crate::{auth::State, projects::apply_changeset_to_project, AppState};
use axum::{extract::Path, http::StatusCode, Json};
use base64::{engine::general_purpose::STANDARD, Engine};
use board_engine_rs::{
    board::{build_board_silk, build_project_mask, RenderSilk},
    common::{footprint::resolve_board_pads, silk_art::*},
};
use core_rs::{model::BoardArtwork, ChangeSet, ChangeSetOperation, Project};
use i_overlay::core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule};
use kurbo::{BezPath, PathEl};
use serde::Deserialize;
use serde_json::{json, Value};
use usvg::tiny_skia_path::{PathSegment as Seg, Point};

type Res<T> = Result<T, String>;
#[derive(Deserialize)]
pub(super) struct Request {
    action: String,
    expected_revision: Option<String>,
    id: Option<String>,
    #[serde(default)]
    artwork: Value,
    #[serde(default)]
    compact: bool,
    #[serde(default)]
    include_copper: bool,
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> Shapes {
    vec![vec![vec![
        pt(x, y),
        pt(x + w, y),
        pt(x + w, y + h),
        pt(x, y + h),
    ]]]
}
fn ink(rgb: [u8; 3], threshold: u8, invert: bool) -> bool {
    let [r, g, b] = rgb.map(u32::from);
    (299 * r + 587 * g + 114 * b < 1000 * threshold as u32) ^ invert
}
fn vector(
    group: &usvg::Group,
    scale: f64,
    a: &BoardArtwork,
    canvas: &mut Shapes,
    budget: &mut usize,
) -> Res<()> {
    if group.clip_path().is_some() || group.mask().is_some() || !group.filters().is_empty() {
        return Err("Expand clipped or filtered SVG before import".into());
    }
    if group.opacity().get() < 0.5 {
        return Ok(());
    }
    for node in group.children() {
        match node {
            usvg::Node::Group(g) => vector(g, scale, a, canvas, budget)?,
            usvg::Node::Path(path) => {
                if !path.is_visible() {
                    continue;
                }
                let point = |mut p: Point| {
                    path.abs_transform().map_point(&mut p);
                    (p.x as f64 * scale, p.y as f64 * scale)
                };
                for stroke in [false, true] {
                    let expanded;
                    let (data, paint, rule) = if stroke {
                        let Some(s) = path.stroke() else { continue };
                        if s.opacity().get() < 0.5 {
                            continue;
                        }
                        if s.dasharray().is_some() {
                            return Err("Expand dashed SVG strokes first".into());
                        }
                        expanded = path
                            .data()
                            .stroke(&s.to_tiny_skia(), (scale * 20.).clamp(1., 256.) as f32)
                            .ok_or("Invalid SVG stroke")?;
                        (&expanded, s.paint(), FillRule::NonZero)
                    } else {
                        let Some(f) = path.fill() else { continue };
                        if f.opacity().get() < 0.5 {
                            continue;
                        }
                        (
                            path.data(),
                            f.paint(),
                            if f.rule() == usvg::FillRule::EvenOdd {
                                FillRule::EvenOdd
                            } else {
                                FillRule::NonZero
                            },
                        )
                    };
                    let usvg::Paint::Color(c) = paint else {
                        return Err("Use solid SVG colors or a PNG".into());
                    };
                    let mut bez = BezPath::new();
                    for seg in data.segments() {
                        match seg {
                            Seg::MoveTo(p) => bez.move_to(point(p)),
                            Seg::LineTo(p) => bez.line_to(point(p)),
                            Seg::QuadTo(p, q) => bez.quad_to(point(p), point(q)),
                            Seg::CubicTo(p, q, r) => bez.curve_to(point(p), point(q), point(r)),
                            Seg::Close => bez.close_path(),
                        }
                    }
                    if bez.elements().len() > *budget
                        || bez.elements().iter().any(|e| !e.is_finite())
                        || bez
                            .control_box()
                            .union_pt((0., 0.))
                            .width()
                            .max(bez.control_box().union_pt((0., 0.)).height())
                            > 1e6
                    {
                        return Err("Invalid SVG coordinates or complexity".into());
                    }
                    let mut rings: Vec<Vec<Pt>> = vec![];
                    kurbo::flatten(bez, 0.015 + a.smooth * 0.09, |e| {
                        if *budget == 0 {
                            return;
                        }
                        if matches!(e, PathEl::MoveTo(_)) {
                            rings.push(vec![])
                        }
                        if let PathEl::MoveTo(p) | PathEl::LineTo(p) = e {
                            if p.x.abs() > 1e6 || p.y.abs() > 1e6 {
                                *budget = 0;
                                return;
                            }
                            *budget -= 1;
                            rings.last_mut().unwrap().push(pt(p.x, p.y))
                        }
                    });
                    if *budget == 0 {
                        return Err("SVG too complex".into());
                    }
                    rings.retain(|r| r.len() >= 3);
                    if rings.is_empty() {
                        continue;
                    }
                    let mut op = Overlay::from_subj(&rings);
                    op.options.ogc = true;
                    let mut layer = canonical(op.overlay(OverlayRule::Subject, rule));
                    if ink([c.red, c.green, c.blue], a.threshold, a.invert) {
                        canvas.append(&mut layer)
                    } else if !canvas.is_empty() {
                        *canvas = canonical(diff(&union(canvas), &layer))
                    }
                }
            }
            _ => return Err("Convert SVG text and embedded images to paths first".into()),
        }
    }
    Ok(())
}
fn convert(a: &BoardArtwork) -> Res<(Shapes, f64, f64)> {
    let (mime, encoded) = a
        .source
        .split_once(";base64,")
        .ok_or("Expected a base64 image data URL")?;
    let bytes = STANDARD.decode(encoded).map_err(|_| "Invalid base64")?;
    if mime == "data:image/svg+xml" {
        let text = std::str::from_utf8(&bytes).map_err(|_| "Expected UTF-8 SVG")?;
        let lc = text.to_ascii_lowercase();
        if [
            "<!doctype",
            "<script",
            "<image",
            "<text",
            "<foreignobject",
            "@import",
            "<pattern",
            "<animate",
            "<set ",
            "<filter",
            "@keyframes",
            "<use",
        ]
        .iter()
        .any(|q| lc.contains(q))
        {
            return Err(
                "Use a self-contained SVG with outlined text, expanded symbols and no scripts"
                    .into(),
            );
        }
        let mut opt = usvg::Options::default();
        opt.image_href_resolver.resolve_string = Box::new(|_, _| None);
        opt.image_href_resolver.resolve_data = Box::new(|_, _, _| None);
        let tree = usvg::Tree::from_str(text, &opt).map_err(|e| e.to_string())?;
        let w = tree.size().width() as f64;
        let h = tree.size().height() as f64;
        let scale = 1000. / w.max(h);
        if a.original_color {
            let mut pixels =
                resvg::tiny_skia::Pixmap::new((w * scale).ceil() as u32, (h * scale).ceil() as u32)
                    .ok_or("Invalid image")?;
            resvg::render(
                &tree,
                resvg::tiny_skia::Transform::from_scale(scale as f32, scale as f32),
                &mut pixels.as_mut(),
            );
            let img = image::RgbaImage::from_raw(pixels.width(), pixels.height(), pixels.take())
                .ok_or("Invalid image")?;
            return raster(&img, a);
        }
        let mut result = vec![];
        vector(tree.root(), scale, a, &mut result, &mut 100_000)?;
        let bounds = rect(0., 0., w * scale, h * scale);
        return Ok((
            diff(&bounds, &diff(&bounds, &union(&result))),
            w * scale,
            h * scale,
        ));
    }
    let fmt = match mime {
        "data:image/png" => image::ImageFormat::Png,
        "data:image/jpeg" => image::ImageFormat::Jpeg,
        "data:image/webp" => image::ImageFormat::WebP,
        _ => return Err("Expected SVG, PNG, JPEG or WebP".into()),
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), fmt);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 << 20);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|e| e.to_string())?;
    // Upsampling before thresholding can shift a crisp pixel boundary.
    let img = if decoded.width().max(decoded.height()) > 1600 {
        decoded.thumbnail(1600, 1600).to_rgba8()
    } else {
        decoded.into_rgba8()
    };
    raster(&img, a)
}
fn raster(img: &image::RgbaImage, a: &BoardArtwork) -> Res<(Shapes, f64, f64)> {
    let (w, h) = img.dimensions();
    let mut runs = vec![];
    for (y, row) in img.rows().enumerate() {
        let mut start = None;
        for (x, on) in row
            .map(|p| {
                if a.original_color {
                    p[3] > 0
                } else {
                    p[3] >= 128 && ink([p[0], p[1], p[2]], a.threshold, a.invert)
                }
            })
            .chain([false])
            .enumerate()
        {
            if on {
                start.get_or_insert(x);
            } else if let Some(i) = start.take() {
                runs.extend(rect(i as f64, y as f64, (x - i) as f64, 1.));
                if runs.len() > 60000 {
                    return Err("Too many raster details; use a simpler source".into());
                }
            }
        }
    }
    let mut s = union(&runs);
    if a.smooth > 0. {
        let r = (a.smooth * 1400.) as i64;
        if r > 0 {
            s = offset(&offset(&s, -r)?, r)?
        }
    }
    Ok((s, w as f64, h as f64))
}
fn place(s: &Shapes, a: &BoardArtwork, w: f64, h: f64) -> Shapes {
    let (sin, cos) = a.rotation.to_radians().sin_cos();
    let mut out = s.clone();
    for p in out.iter_mut().flatten().flatten() {
        let x = (p.x as f64 / 1000. / w - 0.5) * a.width * if a.side == "back" { -1. } else { 1. };
        let y = (p.y as f64 / 1000. / h - 0.5) * a.height;
        *p = pt(a.x + x * cos - y * sin, a.y + x * sin + y * cos)
    }
    union(&canonical(out))
}
fn bbox(s: &Shapes) -> [f64; 4] {
    s.iter().flatten().flatten().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |[l, t, r, b], p| {
            let x = p.x as f64 / 1000.;
            let y = p.y as f64 / 1000.;
            [x.min(l), y.min(t), x.max(r), y.max(b)]
        },
    )
}
// Clipping a solid fill around dense mask openings can introduce new
// pinches even when the original image had no narrow slots. Widen those
// slots by removing local ink, never by painting across a mask opening.
fn print_geometry(raw: &Shapes, r: &Rules, correct: bool) -> Res<(Shapes, Vec<&'static str>)> {
    let d = r.radius + 12;
    let mut clipped = if correct {
        let closed = offset(&offset(raw, d)?, -d)?;
        diff(&closed, &diff(&closed, &r.allowed))
    } else {
        raw.clone()
    };
    // Always re-open the original clipped geometry. Repeatedly offsetting
    // already rounded contours multiplies vertices and creates new slivers.
    let dense = clipped.iter().flatten().map(Vec::len).sum::<usize>() > 10000;
    for pass in 0..=4 {
        let ink = if !correct {
            raw.clone()
        } else if pass == 0 && !dense {
            let opened = offset(&offset(&clipped, -d)?, d)?;
            diff(&opened, &diff(&opened, &r.allowed))
        } else {
            // 2 µm extra clearance absorbs integer-grid and arc rounding.
            let radius = r.radius + 50;
            offset(&offset(&clipped, -radius)?, radius - 20)?
        };
        if ink.is_empty() {
            return Ok((ink, vec!["No printable ink remains"]));
        }
        let outside = diff(&ink, &r.allowed);
        let gaps = gap_regions(&ink, r.radius)?;
        let thin = thin_regions(&ink, r.radius)?;
        let mut errors = vec![];
        if !outside.is_empty() {
            errors.push("Mask or outline clearance")
        }
        if !gaps.is_empty() {
            errors.push("Ink spacing below minimum")
        }
        if !thin.is_empty() {
            errors.push("Ink below minimum line width")
        }
        if !correct || errors.is_empty() || pass == 4 {
            return Ok((ink, errors));
        }
        let mut defects = gaps;
        defects.extend(thin);
        if dense || pass > 0 {
            defects.extend(outside);
        }
        if !defects.is_empty() {
            let relief = offset(&union(&canonical(defects)), (r.radius + 50) * (2 + pass))?;
            clipped = diff(&clipped, &relief);
        }
    }
    unreachable!()
}
pub(crate) fn reserved_ink(
    p: &Project,
    lib: &std::collections::HashMap<String, crate::ComponentFootprint>,
    arts: &[BoardArtwork],
    face: &str,
    pads: &[board_engine_rs::common::footprint::BoardPad],
) -> Vec<[f64; 4]> {
    let silk = build_board_silk(p, lib, pads);
    let mut reserved: Vec<[f64; 4]> = arts
        .iter()
        .filter(|v| v.side == face)
        .map(|v| bbox(&shapes(v)))
        .collect();
    for RenderSilk {
        side,
        points,
        width,
        ..
    } in silk
    {
        if side == face && !points.is_empty() {
            let [x, y, u, v] = bbox(&vec![vec![points.iter().map(|q| pt(q[0], q[1])).collect()]]);
            reserved.push([
                x - width / 2.,
                y - width / 2.,
                u + width / 2.,
                v + width / 2.,
            ]);
        }
    }
    reserved
}

pub(crate) fn overlaps(reserved: &[[f64; 4]], [x, y, u, v]: [f64; 4]) -> usize {
    reserved
        .iter()
        .filter(|z| z[0] < u && z[1] < v && z[2] > x && z[3] > y)
        .count()
}

pub(crate) fn free_center(r: &Rules, reserved: &[[f64; 4]], w: f64, h: f64) -> Res<[f64; 2]> {
    let [l, t, right, bottom] = bbox(&r.allowed);
    for i in 0..625 {
        let f = |n: i32| if n % 2 == 0 { n / 2 } else { -(n + 1) / 2 };
        let x = (l + right) / 2. + f(i % 25) as f64 * (right - l) / 25.;
        let y = (t + bottom) / 2. + f(i / 25) as f64 * (bottom - t) / 25.;
        if x - w >= l
            && y - h >= t
            && x + w <= right
            && y + h <= bottom
            && overlaps(reserved, [x - w, y - h, x + w, y + h]) == 0
            && diff(&rect(x - w, y - h, w * 2., h * 2.), &r.allowed).is_empty()
        {
            return Ok([x, y]);
        }
    }
    Err("No free rectangle found; reduce size".into())
}

// EasyEDA solid fills accept one contour. Decompose holes on the same integer
// grid used by Gerber, without relying on the editor's cached flood or outlines.
fn transfer_polygons(
    shape: &i_overlay::i_shape::int::shape::IntShape<i64>,
) -> Res<Vec<Vec<[i64; 2]>>> {
    use crate::common::pour_geometry::contour_area2;
    let outer = shape.first().ok_or("Missing pour contour")?;
    if shape.len() == 1 {
        return Ok(vec![outer.iter().map(|v| [v.x, v.y]).collect()]);
    }
    let points: Vec<_> = shape.iter().flatten().copied().collect();
    let coords: Vec<_> = points
        .iter()
        .flat_map(|p| [p.x as f64, p.y as f64])
        .collect();
    let holes: Vec<_> = shape
        .iter()
        .take(shape.len() - 1)
        .scan(0, |n, ring| {
            *n += ring.len();
            Some(*n)
        })
        .collect();
    let indices = earcutr::earcut(&coords, &holes, 2).map_err(|e| e.to_string())?;
    let expected = contour_area2(outer).abs()
        - shape[1..]
            .iter()
            .map(|ring| contour_area2(ring).abs())
            .sum::<i128>();
    let mut area = 0;
    let mut result = Vec::new();
    for t in indices.as_chunks::<3>().0 {
        let triangle = [points[t[0]], points[t[1]], points[t[2]]];
        let size = contour_area2(&triangle).abs();
        if size > 0 {
            area += size;
            result.push(triangle.iter().map(|v| [v.x, v.y]).collect());
        }
    }
    if expected <= 0 || area != expected {
        return Err("Incomplete copper fill".into());
    }
    Ok(result)
}

fn transfer_pours(
    p: &Project,
    lib: &std::collections::HashMap<String, crate::ComponentFootprint>,
    [ox, oy]: [f64; 2],
) -> Res<Vec<Value>> {
    use crate::common::pour_geometry::filled_pour_shapes;
    if p.board.zones.is_empty() {
        return Ok(Vec::new());
    }
    let model = board_engine_rs::board::build_board_render_model(p, lib);
    let mut result = Vec::new();
    for pour in model.pours {
        if pour.fill_stale {
            return Err("Stale copper fill".into());
        }
        let mut polygons = Vec::new();
        for shape in filled_pour_shapes(&pour, &|x| (x - ox) / 10., &|y| (oy - y) / 10.) {
            polygons.extend(transfer_polygons(&shape)?);
        }
        result.push(json!({"id":pour.id,"layer":pour.layer,"net":pour.net,"polygons":polygons}));
    }
    Ok(result)
}

fn prepare(
    p: &Project,
    lib: &std::collections::HashMap<String, crate::ComponentFootprint>,
    req: &Request,
    stamp: &str,
) -> Res<(Value, Option<Vec<BoardArtwork>>)> {
    let b = &p.board;
    if req.action == "registration" {
        let color = b.color_silk.as_ref().ok_or("Color printing is disabled")?;
        let profile = board_engine_rs::common::geometry::board_outline_polygon(b)
            .ok_or("Missing closed outline")?;
        let mask = build_project_mask(p, lib, &resolve_board_pads(p, lib));
        let origin = crate::export::silk_registration_origin(p, lib);
        let pours = if req.include_copper {
            Some(transfer_pours(p, lib, origin)?)
        } else {
            None
        };
        return Ok((
            json!({
                "copper_polygons_01um": pours,
                "profile": profile,
                "origin": origin,
                "layers": b.layer_count,
                "problems": color.problems(b.layer_count),
                "issues": check(p, &mask),
                "direct_color_submission": false
            }),
            None,
        ));
    }
    let mut arts = b.artworks.clone();
    let idx = req
        .id
        .as_ref()
        .map(|id| {
            arts.iter()
                .position(|a| a.id == *id)
                .ok_or("Unknown artwork")
        })
        .transpose()?;
    let prev = idx.map(|i| arts.remove(i));
    let locked = prev.as_ref().is_some_and(|a| a.locked);
    if req.action == "remove" {
        if prev.is_none() || locked {
            return Err("Select an unlocked artwork".into());
        }
        return Ok((json!({"removed":req.id}), Some(arts)));
    }
    let pads = resolve_board_pads(p, lib);
    let mask = build_project_mask(p, lib, &pads);
    if req.action == "check" {
        return Ok((
            json!({"color_silk":b.color_silk,"layers":b.layer_count,"color_problems":b.color_silk.as_ref().map(|s|s.problems(b.layer_count)),"direct_color_submission":false,"issues":check(p,&mask),"items":b.artworks.iter().map(|a|json!({"id":a.id,"name":a.name,"side":a.side,"original_color":a.original_color,"x":a.x,"y":a.y,"width":a.width,"height":a.height,"rotation":a.rotation,"locked":a.locked})).collect::<Vec<_>>()}),
            None,
        ));
    }
    if !matches!(
        req.action.as_str(),
        "preview" | "find" | "import" | "update"
    ) {
        return Err("Unknown action".into());
    }
    if (req.action == "update" && prev.is_none()) || (req.action == "import" && prev.is_some()) {
        return Err("Specify id only for updates".into());
    }
    let mut opts=prev.as_ref().map(|a|json!(a)).unwrap_or_else(||json!({"id":format!("art-{stamp}"),"name":"Artwork","side":"front","source":"data:image/","width":150.0,"height":150.0,"x":0.0,"y":0.0,"rotation":0.0,"threshold":128,"invert":false,"correct":true,"smooth":0.25,"locked":false}));
    for (k, v) in req.artwork.as_object().ok_or("Missing artwork settings")? {
        if k != "id" && k != "regions" {
            opts[k] = v.clone()
        }
    }
    opts["regions"] = json!([[[[0, 0], [1, 0], [0, 1]]]]);
    let mut a: BoardArtwork = serde_json::from_value(opts).map_err(|e| e.to_string())?;
    if a.original_color && b.color_silk.is_none() {
        return Err("Enable color silk first".into());
    }
    if !a.valid() {
        return Err("Invalid size, side or image (maximum 3 MiB)".into());
    }
    if locked {
        let mut original = prev.clone().unwrap();
        original.regions = a.regions.clone();
        original.locked = a.locked;
        if original != a || (a.locked && req.action != "preview") {
            return Err("Unlock the artwork before editing".into());
        }
    }
    let r = rules(b, &mask, &a.side)?;
    let [l, t, right, bottom] = bbox(&r.allowed);
    let reserved = reserved_ink(p, lib, &arts, &a.side, &pads);
    if req.action == "find" {
        let (sn, cs) = a.rotation.to_radians().sin_cos();
        let w = (a.width * cs.abs() + a.height * sn.abs()) / 2. + 2.;
        let h = (a.height * cs.abs() + a.width * sn.abs()) / 2. + 2.;
        let [x, y] = free_center(&r, &reserved, w, h)?;
        return Ok((json!({"x":x,"y":y,"side":a.side}), None));
    }
    let (src, w, h) = convert(&a)?;
    if prev.is_none() && req.artwork.get("height").is_none() {
        a.height = a.width * h / w
    }
    if prev.is_none() && req.artwork.get("x").is_none() {
        a.x = (l + right) / 2.
    }
    if prev.is_none() && req.artwork.get("y").is_none() {
        a.y = (t + bottom) / 2.
    }
    if !a.valid() {
        return Err("Invalid image dimensions".into());
    }
    let raw = place(&src, &a, w, h);
    if raw.is_empty() {
        return Err("No ink. Adjust threshold or invert.".into());
    }
    let cut = diff(&raw, &r.allowed);
    let (result, errors) = print_geometry(&raw, &r, a.correct)?;
    a.regions = regions(&result);
    if !a.valid() && !result.is_empty() {
        return Err("Too many vertices".into());
    }
    let mut report = json!({"id":a.id,"width":a.width,"height":a.height,"x":a.x,"y":a.y,"aspect":w/h,"errors":errors,"possible_overlaps":overlaps(&reserved,bbox(&result)),"before_mm2":area(&raw),"after_mm2":area(&result),"outside_mm2":area(&cut),"min_width_mm":r.radius as f64/5000.});
    if !req.compact {
        report["regions"] = json!(a.regions);
        report["before"] = json!(regions(&raw))
    }
    let write = matches!(req.action.as_str(), "update" | "import");
    if write {
        if !errors.is_empty() {
            return Err(errors.join(", "));
        }
        arts.insert(idx.unwrap_or(arts.len()), a);
    }
    Ok((report, write.then_some(arts)))
}
pub(super) async fn handle(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<Request>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let err = |e: String| (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"error":e})));
    let stale = || {
        (
            StatusCode::CONFLICT,
            Json(json!({"error":"Board changed. Preview again."})),
        )
    };
    let p = state
        .projects
        .read()
        .await
        .get(&id)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({"error":"Project not found"})),
            )
        })?;
    let rev = crate::project_revision(&p).to_string();
    if matches!(
        req.action.as_str(),
        "import" | "update" | "remove" | "color"
    ) && req.expected_revision.as_ref() != Some(&rev)
    {
        return Err(stale());
    }
    let color = if req.action == "color" {
        let settings: Option<core_rs::model::ColorSilk> =
            serde_json::from_value(req.artwork.clone()).map_err(|e| err(e.to_string()))?;
        if settings.is_none() && p.board.artworks.iter().any(|a| a.original_color) {
            return Err(err("Convert color images before disabling color".into()));
        }
        Some(ChangeSetOperation::SetColorSilk { settings })
    } else {
        None
    };
    let lib = state.project_footprints(&p).await;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .to_string();
    let token = stamp.clone();
    let compact = req.compact;
    let (mut report, edit) = if color.is_some() {
        (json!({}), None)
    } else {
        tokio::task::spawn_blocking(move || prepare(&p, &lib, &req, &token))
            .await
            .map_err(|e| err(e.to_string()))?
            .map_err(err)?
    };
    report["revision"] = json!(rev);
    if let Some(op) =
        color.or_else(|| edit.map(|artworks| ChangeSetOperation::SetBoardArtworks { artworks }))
    {
        let mut projects = state.projects.write().await;
        let project = projects.get_mut(&id).ok_or_else(stale)?;
        if crate::project_revision(project).to_string() != rev {
            return Err(stale());
        }
        let cs = ChangeSet {
            id: format!("cs-art-{stamp}"),
            author: "pcb-artwork".into(),
            rationale: Some("Silkscreen artwork".into()),
            created_at: String::new(),
            operations: vec![op],
        };
        let new_rev = apply_changeset_to_project(&state, &id, project, &cs)
            .await
            .map_err(err)?;
        report["revision"] = json!(new_rev.to_string());
        if !compact {
            report["board"] = json!(project.board)
        }
    }
    Ok(Json(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn color_transfer_keeps_both_clearances_empty() {
        use i_overlay::i_float::int::point::IntPoint;
        let rect = |x, y, r, b| {
            vec![
                IntPoint::new(x, y),
                IntPoint::new(r, y),
                IntPoint::new(r, b),
                IntPoint::new(x, b),
            ]
        };
        let polygons = transfer_polygons(&vec![
            rect(0, 0, 100, 100),
            rect(10, 10, 30, 40),
            rect(60, 50, 90, 80),
        ])
        .unwrap();
        let mut area = 0;
        for triangle in polygons {
            assert_eq!(triangle.len(), 3);
            let cross = |a: [i64; 2], b: [i64; 2], p: [i64; 2]| {
                (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
            };
            area += cross(triangle[0], triangle[1], triangle[2]).abs();
            for center in [[20, 25], [75, 65]] {
                let sides = [0, 1, 2].map(|i| cross(triangle[i], triangle[(i + 1) % 3], center));
                assert!(sides.iter().any(|v| *v < 0) && sides.iter().any(|v| *v > 0));
            }
        }
        assert_eq!(area, 2 * (10000 - 600 - 900));
    }
    fn art(mime: &str, bytes: &[u8]) -> BoardArtwork {
        BoardArtwork {
            original_color: false,
            id: "test".into(),
            name: "Mark".into(),
            side: "front".into(),
            source: format!("data:image/{mime};base64,{}", STANDARD.encode(bytes)),
            x: 100.,
            y: 100.,
            width: 100.,
            height: 100.,
            rotation: 0.,
            threshold: 128,
            invert: false,
            smooth: 0.,
            correct: true,
            locked: false,
            regions: vec![],
        }
    }
    #[test]
    fn color_uses_opacity_not_luminance() {
        let mut a=art("svg+xml",br##"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="6"><defs><linearGradient id="g"><stop stop-color="#fff"/><stop offset="1" stop-color="#ff0"/></linearGradient></defs><rect width="6" height="6" fill="url(#g)"/></svg>"##);
        a.original_color = true;
        let (s, w, h) = convert(&a).unwrap();
        let front = place(&s, &a, w, h);
        assert!((area(&front) - 50.).abs() < 0.1);
        a.side = "back".into();
        assert!(bbox(&place(&s, &a, w, h))[0] >= 99.9);
        assert!(bbox(&front)[2] <= 100.1);
    }

    #[test]
    fn color_requirements_and_legacy_serialization() {
        let mut p = Project::new("proof");
        assert!(!p.board.needs_color_print());
        assert!(json!(p.board).get("color_silk").is_none());
        let mut s:core_rs::model::ColorSilk=serde_json::from_value(json!({"front":{"base":"#123456","ink":"#ffffff"},"back":{"base":"#ffffff","ink":"#112233"},"overrides":{},"mask":"white","finish":"enig","outer_oz":1})).unwrap();
        assert!(s.problems(4).is_empty());
        assert_eq!(s.problems(8), vec!["layers"]);
        s.front.ink = "url(http://example.org)".into();
        assert!(!s.valid());
        p.board.color_silk = Some(s);
        assert!(p.board.needs_color_print());
        assert!(check(&p, &[]).iter().any(|i| i.code == "BOARD_COLOR_SILK"));
    }

    #[test]
    fn vector_hole_and_back_mirror() {
        let mut a=art("svg+xml",br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><path fill-rule="evenodd" d="M0 0H4V10H0Z M1 1H3V3H1Z"/></svg>"#);
        let (s, w, h) = convert(&a).unwrap();
        assert_eq!(s[0].len(), 2);
        let f = place(&s, &a, w, h);
        assert_eq!(bbox(&f), [50., 50., 90., 150.]);
        a.side = "back".into();
        let b = place(&s, &a, w, h);
        assert_eq!(bbox(&b), [110., 50., 150., 150.]);
        assert_eq!(area(&b), 36.);
        a.regions = regions(&b);
        assert_eq!(area(&shapes(&a)), area(&f));
    }
    #[test]
    fn raster_formats_and_transparency() {
        for (fmt, mime) in [
            (image::ImageFormat::Png, "png"),
            (image::ImageFormat::WebP, "webp"),
            (image::ImageFormat::Jpeg, "jpeg"),
        ] {
            let mut buf = std::io::Cursor::new(Vec::new());
            let mut img =
                image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(32, 32, |x, _| {
                    if x < 16 {
                        image::Rgba([0, 0, 0, 255])
                    } else if mime == "jpeg" {
                        image::Rgba([255; 4])
                    } else {
                        image::Rgba([0; 4])
                    }
                }));
            if mime == "jpeg" {
                img = image::DynamicImage::ImageRgb8(img.to_rgb8())
            }
            img.write_to(&mut buf, fmt).unwrap();
            let a = art(mime, buf.get_ref());
            let (s, w, h) = convert(&a).unwrap();
            let ink = area(&place(&s, &a, w, h));
            assert!((ink - 50.).abs() < 0.1, "{mime}: {ink}");
            let color = BoardArtwork {
                original_color: true,
                ..a
            };
            let (s, w, h) = convert(&color).unwrap();
            let expected = if mime == "jpeg" { 100. } else { 50. };
            assert!((area(&place(&s, &color, w, h)) - expected).abs() < 0.1);
        }
    }
    #[test]
    fn reject_active_svg_and_detect_fine_features() {
        assert!(convert(&art("svg+xml", b"<svg><script/></svg>")).is_err());
        assert!(narrow(&rect(1., 1., 0.5, 10.), 750).unwrap());
        let mut s = rect(0., 0., 10., 10.);
        s.extend(rect(11., 0., 10., 10.));
        assert!(tight_gap(&s, 750).unwrap());
        assert!(!tight_gap(&s, 400).unwrap());
    }

    #[test]
    fn clipping_does_not_close_narrow_mask_slots() {
        let raw = rect(0., 0., 60., 60.);
        let mut slots = vec![];
        for i in 1..=5 {
            slots.extend(rect(10. * i as f64, 5., 1., 50.));
        }
        let rules = Rules {
            allowed: diff(&raw, &slots),
            radius: 750,
        };
        assert!(!print_geometry(&raw, &rules, false).unwrap().1.is_empty());
        let (ink, errors) = print_geometry(&raw, &rules, true).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert!(area(&ink) > 20.);
        assert!(diff(&ink, &rules.allowed).is_empty());
        assert!(!tight_gap(&ink, 750).unwrap());
        assert!(!narrow(&ink, 750).unwrap());
    }
}
