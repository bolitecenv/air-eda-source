//! KiCad board-first import with project-owned embedded footprints.
use crate::kicad_symbol::{find_child, parse_sexpr, SExpr};
use core_rs::{CadImportFinding, CadImportReport, Component, Net, Project};
#[path = "kicad_import_graphics.rs"]
mod graphics;
#[path = "kicad_import_pads.rs"]
mod pads;
#[path = "kicad_import_rules.rs"]
mod rules;
#[path = "kicad_import_settings.rs"]
mod settings;
#[path = "kicad_import_stackup.rs"]
mod stackup;
#[path = "kicad_import_text.rs"]
mod text;
#[path = "kicad_import_zones.rs"]
mod zones;
use serde_json::json;
use std::collections::BTreeMap;
pub(crate) const LEGACY_IMPORT_RULE: &str = "KiCad board import: sheets reconstructed from pad nets; zone fills are regenerated; text, mask graphics and project rules require review; non-cardinal pad angles render but need downstream DRC/export review. Not fabrication approval.";
pub(crate) const IMPORT_RULE: &str = "KiCad board import: schematic reconstructed from pad nets; consult the saved import report for fidelity gaps. Native saved zone copper is retained when available and invalidated by copper-related edits. Not fabrication approval.";
fn atom(n: &SExpr) -> &str {
    n.as_atom().unwrap_or("")
}
fn val<'a>(n: &'a [SExpr], k: &str, i: usize) -> &'a str {
    find_child(n, k)
        .and_then(|v| v.get(i))
        .map(atom)
        .unwrap_or("")
}
fn num(n: &[SExpr], k: &str, i: usize) -> f64 {
    val(n, k, i).parse().unwrap_or(0.)
}
fn required_number(n: &[SExpr], key: &str, i: usize) -> Result<f64, String> {
    find_child(n, key)
        .and_then(|v| v.get(i))
        .and_then(SExpr::as_atom)
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("Invalid or missing {key}[{i}]"))
}
fn validate_geometry(n: &[SExpr], kind: &str) -> Result<(), String> {
    let fields: &[(&str, usize)] = match kind {
        "module" | "footprint" => &[("at", 1), ("at", 2)],
        "pad" => &[("at", 1), ("at", 2), ("size", 1), ("size", 2)],
        "segment" => &[
            ("start", 1),
            ("start", 2),
            ("end", 1),
            ("end", 2),
            ("width", 1),
        ],
        "via" => &[("at", 1), ("at", 2), ("size", 1), ("drill", 1)],
        _ => &[],
    };
    for &(key, i) in fields {
        let v = required_number(n, key, i)?;
        if matches!(key, "size" | "width" | "drill") && v <= 0. {
            return Err(format!("Non-positive {key}"));
        }
    }
    if matches!(kind, "module" | "footprint" | "pad")
        && find_child(n, "at").is_some_and(|v| v.len() > 3)
    {
        required_number(n, "at", 3)?;
    }
    if matches!(kind, "module" | "footprint") {
        for child in n
            .iter()
            .filter_map(SExpr::as_list)
            .filter(|v| v.first().map(atom) == Some("pad"))
        {
            validate_geometry(child, "pad")?;
        }
    }
    Ok(())
}
fn mask_graphic(
    n: &[SExpr],
    kind: &str,
    id: String,
    owner_part_id: Option<String>,
    map: impl Fn([f64; 2]) -> [f64; 2],
    back: bool,
) -> Result<Option<core_rs::BoardMaskGraphic>, String> {
    let side = match val(n, "layer", 1) {
        "F.Mask" => "front",
        "B.Mask" => "back",
        _ => return Ok(None),
    };
    let kind = kind.replacen("fp_", "gr_", 1);
    let Some(points) = graphics::points(n, &kind)? else {
        return Ok(None);
    };
    let filled = match val(n, "fill", 1) {
        "yes" | "solid" => true,
        "" => kind == "gr_poly", // Legacy KiCad polygons default to filled.
        _ => false,
    };
    let width = graphics::width(n) * 10.;
    if !width.is_finite() || width < 0. || (!filled && width <= 0.) {
        return Err("Invalid mask graphic width".into());
    }
    Ok(Some(core_rs::BoardMaskGraphic {
        id,
        side: if back {
            if side == "front" {
                "back"
            } else {
                "front"
            }
        } else {
            side
        }
        .into(),
        owner_part_id,
        points: points.into_iter().map(map).collect(),
        filled,
        width,
    }))
}
fn encode(n: &SExpr) -> String {
    match n {
        SExpr::Atom(s) => serde_json::to_string(s).unwrap(),
        SExpr::List(v) => format!("({})", v.iter().map(encode).collect::<Vec<_>>().join(" ")),
    }
}
fn layer(s: &str) -> Option<String> {
    Some(match s {
        "F.Cu" => "front_copper".into(),
        "B.Cu" => "back_copper".into(),
        "Edge.Cuts" => "board_outline".into(),
        "F.SilkS" => "front_silkscreen".into(),
        "B.SilkS" => "back_silkscreen".into(),
        _ if s.starts_with("In") && s.ends_with(".Cu") => {
            format!("in{}_copper", &s[2..s.len() - 3])
        }
        _ => return None,
    })
}
/// Layer span, per-layer lands and hole treatment of a KiCad via. `None` for a
/// plain through via with one land size and no hole treatment, so boards that
/// never used HDI vias save exactly as before.
fn via_stack(n: &[SExpr], layer_count: usize) -> Result<Option<core_rs::ViaStack>, String> {
    use core_rs::{copper_layer_names, copper_layer_order, ViaKind, ViaStack};
    let kind = match n.get(1).and_then(SExpr::as_atom) {
        Some("micro") => ViaKind::Micro,
        Some("blind") => ViaKind::Blind,
        Some("buried") => ViaKind::Buried,
        _ => ViaKind::Through,
    };
    let (start, end) = match find_child(n, "layers") {
        Some(ls) => {
            let names: Vec<&str> = ls.iter().skip(1).map(atom).collect();
            let [a, b] = names.as_slice() else {
                return Err(format!("Via layers must name two copper layers: {names:?}"));
            };
            let (Some(a), Some(b)) = (layer(a), layer(b)) else {
                return Err(format!("Via layers are not copper layers: {a} {b}"));
            };
            (a, b)
        }
        None => ("front_copper".to_string(), "back_copper".to_string()),
    };
    let copper = copper_layer_names(layer_count);
    let order = |l: &str| copper.iter().position(|c| c == l);
    let (Some(i), Some(j)) = (order(&start), order(&end)) else {
        return Err(format!(
            "Via layer pair {start}-{end} is outside the {layer_count}-layer stackup"
        ));
    };
    let (start, end) = if i <= j { (start, end) } else { (end, start) };
    if kind == ViaKind::Through && (start != "front_copper" || end != "back_copper") {
        return Err(format!(
            "Through via declares the partial layer pair {start}-{end}"
        ));
    }
    let through = start == "front_copper" && end == "back_copper";
    let span = |l: &str| {
        let (a, b) = (
            copper_layer_order(&start).unwrap(),
            copper_layer_order(&end).unwrap(),
        );
        copper_layer_order(l).is_some_and(|o| (a..=b).contains(&o))
    };
    let size = num(n, "size", 1) * 10.;
    let mut layer_diameters = BTreeMap::new();
    if let Some(ps) = find_child(n, "padstack") {
        let mode = val(ps, "mode", 1);
        for entry in ps
            .iter()
            .filter_map(SExpr::as_list)
            .filter(|c| c.first().map(atom) == Some("layer"))
        {
            let name = entry.get(1).map(atom).unwrap_or("");
            let d = num(entry, "size", 1) * 10.;
            if d <= 0. {
                continue;
            }
            // `front_inner_back` names one size for every inner layer.
            let targets: Vec<String> = if name == "Inner" {
                copper[1..copper.len() - 1].to_vec()
            } else {
                layer(name).into_iter().collect()
            };
            if targets.is_empty() || !matches!(mode, "custom" | "front_inner_back") {
                return Err(format!(
                    "Unsupported via padstack layer {name} in mode {mode}"
                ));
            }
            for t in targets.into_iter().filter(|t| span(t)) {
                if (d - size).abs() > 1e-9 {
                    layer_diameters.insert(t, d);
                }
            }
        }
    }
    let flag = |k: &str| find_child(n, k).map(|_| val(n, k, 1) == "yes");
    let (filling, capping) = (flag("filling"), flag("capping"));
    if through && layer_diameters.is_empty() && filling.is_none() && capping.is_none() {
        return Ok(None);
    }
    Ok(Some(ViaStack {
        kind: if through { ViaKind::Through } else { kind },
        start_layer: start,
        end_layer: end,
        layer_diameters,
        filling,
        capping,
    }))
}

pub(crate) fn read(content: &str) -> Result<Project, String> {
    // Bound nesting before the recursive parser; reject partial/trailing expressions.
    let (mut depth, mut quoted, mut escaped, mut roots) = (0i32, false, false, 0);
    for c in content.chars() {
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        match c {
            '"' if depth == 0 => return Err("Unexpected string outside KiCad board".into()),
            '"' => quoted = true,
            '(' => {
                if depth == 0 {
                    roots += 1;
                }
                depth += 1;
                if depth > 128 {
                    return Err("KiCad nesting limit exceeded".into());
                }
            }
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return Err("Unbalanced KiCad board".into());
                }
            }
            c if depth == 0 && !c.is_whitespace() => {
                return Err("Unexpected data outside KiCad board".into())
            }
            _ => {}
        }
    }
    if depth != 0 || quoted || roots != 1 {
        return Err("Invalid or truncated KiCad board".into());
    }
    let root = parse_sexpr(content).ok_or("Invalid KiCad expression")?;
    let nodes = root.as_list().ok_or("Invalid board")?;
    if nodes.first().map(atom) != Some("kicad_pcb") {
        return Err("Expected .kicad_pcb".into());
    }
    let mut p = Project::new("kicad-import");
    p.name = find_child(nodes, "title_block")
        .map(|t| val(t, "title", 1))
        .unwrap_or("KiCad board")
        .into();
    let mut report = CadImportReport {
        source_settings: None,
        format: "KiCad PCB".into(),
        source_version: val(nodes, "version", 1).into(),
        source_sha256: crate::project_archive::hash(content.as_bytes()),
        source_counts: BTreeMap::new(),
        findings: Vec::new(),
        omitted_footprint_copper: Vec::new(),
    };
    for n in nodes.iter().filter_map(SExpr::as_list) {
        *report
            .source_counts
            .entry(n.first().map(atom).unwrap_or("unknown").into())
            .or_default() += 1;
    }
    for fp in nodes
        .iter()
        .filter_map(SExpr::as_list)
        .filter(|v| matches!(v.first().map(atom), Some("module" | "footprint")))
    {
        for child in fp.iter().filter_map(SExpr::as_list) {
            let k = child.first().map(atom).unwrap_or("");
            if k == "pad" || k.starts_with("fp_") || k == "property" {
                *report
                    .source_counts
                    .entry(format!("footprint:{k}"))
                    .or_default() += 1;
            }
        }
    }
    let mut finding = |code: String, message: &str, blocks: bool| {
        if let Some(f) = report.findings.iter_mut().find(|f| f.code == code) {
            f.count += 1;
        } else {
            report.findings.push(CadImportFinding {
                code,
                count: 1,
                message: message.into(),
                blocks_fabrication: blocks,
            });
        }
    };
    finding("SCHEMATIC_RECONSTRUCTED".into(),"回路図は基板パッドのネットから再構成しました。元のシート・シンボル・配置は未取り込みです。",false);
    finding("PROJECT_RULES_NOT_IMPORTED".into(),"KiCad固有の設計ルール・スタックアップ設定は未取り込みです。AIR-edaの既定値で製造判断できません。",true);
    let mut nets = BTreeMap::<String, Net>::new();
    // KiCad changed from numeric net codes to inline names at 20251028.
    // See pcb_io_kicad_sexpr.h in the upstream 10.0 branch. Do not infer this
    // from numeric-looking names: a modern net may legitimately be named "0".
    let named_nets = val(nodes, "version", 1).parse::<u32>().unwrap_or(0) >= 20251028;
    if named_nets {
        fn collect(node: &SExpr, nets: &mut BTreeMap<String, Net>) {
            if let Some(items) = node.as_list() {
                if items.first().map(atom) == Some("net") && items.len() == 2 {
                    let name = atom(&items[1]);
                    if !name.is_empty() {
                        nets.entry(name.into()).or_insert(Net {
                            name: name.into(),
                            pins: vec![],
                        });
                    }
                } else {
                    for child in items {
                        collect(child, nets);
                    }
                }
            }
        }
        collect(&root, &mut nets);
    }
    for n in nodes.iter().filter_map(SExpr::as_list) {
        if n.first().map(atom) == Some("net") && n.len() > 2 && !atom(&n[2]).is_empty() {
            nets.insert(
                atom(&n[1]).into(),
                Net {
                    name: atom(&n[2]).into(),
                    pins: vec![],
                },
            );
        }
    }
    if let Some(ls) = find_child(nodes, "layers") {
        p.board.layer_count = ls
            .iter()
            .filter_map(SExpr::as_list)
            .filter(|v| v.get(1).is_some_and(|s| atom(s).ends_with(".Cu")))
            .count()
            .max(2);
    }
    // KiCad 9+ can encode names only on pads instead of a top-level net table.
    for fp in nodes
        .iter()
        .filter_map(SExpr::as_list)
        .filter(|v| matches!(v.first().map(atom), Some("module" | "footprint")))
    {
        for pad in fp
            .iter()
            .filter_map(SExpr::as_list)
            .filter(|v| v.first().map(atom) == Some("pad"))
        {
            let key = val(pad, "net", 1);
            let name = val(pad, "net", 2);
            if !key.is_empty() && !name.is_empty() {
                nets.entry(key.into()).or_insert(Net {
                    name: name.into(),
                    pins: vec![],
                });
            }
        }
    }
    for (idx, node) in nodes.iter().enumerate() {
        let Some(n) = node.as_list() else { continue };
        let kind = n.first().map(atom).unwrap_or("");
        validate_geometry(n, kind)?;
        let net = nets.get(val(n, "net", 1)).map(|v| v.name.clone());
        match kind {
            "module" | "footprint" => {
                let id = format!("ki-{idx}");
                let fp = format!("KiCad:{id}");
                let text = |key: &str, legacy: &str| {
                    n.iter()
                        .filter_map(SExpr::as_list)
                        .find_map(|v| {
                            if v.first().map(atom) == Some("property")
                                && v.get(1).map(atom) == Some(key)
                                || v.first().map(atom) == Some("fp_text")
                                    && v.get(1).map(atom) == Some(legacy)
                            {
                                v.get(2).map(atom)
                            } else {
                                None
                            }
                        })
                        .unwrap_or("")
                };
                let refdes = text("Reference", "reference");
                let value = text("Value", "value");
                let (geometry, custom_pad_sources) = pads::footprint_geometry(n, refdes)?;
                let mut g = crate::common::footprint::parse_kicad_mod_geometry(&geometry, &fp)
                    .ok_or("Invalid footprint")?;
                if let Some(pad) = g.pads.iter().find(|pad| !matches!(pad.shape.as_str(), "rect" | "circle" | "oval" | "roundrect" | "right_triangle")) {
                    return Err(format!("Unsupported {} pad in {refdes}.{}", pad.shape, pad.pin));
                }
                for child in n.iter().filter_map(SExpr::as_list){let kind=child.first().map(atom).unwrap_or("");if matches!(kind,"fp_text"|"property")&&!child.iter().any(|v|atom(v)=="hide")&&!find_child(child,"hide").is_some_and(|h|h.len()==1||h.get(1).is_some_and(|v|matches!(atom(v),"yes"|"true"))) {let side=val(child,"layer",1);if side.ends_with("SilkS"){finding(format!("FOOTPRINT_TEXT_NOT_IMPORTED:{side}"),"フットプリントのシルク文字は元の位置・書体で取り込んでいません。",true);}}}
                for (child_idx, child) in n.iter().filter_map(SExpr::as_list).enumerate() {
                    let kind=child.first().map(atom).unwrap_or("");let side=val(child,"layer",1);
                    if side.ends_with("SilkS") && kind=="fp_curve" {finding(format!("FOOTPRINT_GRAPHIC_NOT_IMPORTED:{kind}:{side}"),"未対応のフットプリントシルク図形です。",true);}
                    if (kind.starts_with("fp_") || kind == "property") && side.ends_with(".Cu") {
                        let code = format!("{}:{kind}:{side}", if kind == "fp_line" { "FOOTPRINT_COPPER_UNASSIGNED" } else { "FOOTPRINT_COPPER_NOT_IMPORTED" });
                        finding(code.clone(),
                            if kind == "fp_line" { "銅箔線の形状を保持しました。ネット間接続の承認は未完了です。" } else { "フットプリント内の銅箔図形・文字は取り込めません。元のKiCadでネット間の接触と銅箔を確認してください。" }, true);
                        let source_line_mm = if kind == "fp_line" {
                            let angle = (-num(n, "at", 3)).to_radians();
                            // Embedded back-side footprints already contain the physical
                            // local coordinates. Do not mirror them a second time.
                            let point = |key| -> Result<[f64; 2], String> {
                                let x = required_number(child, key, 1)?;
                                let y = required_number(child, key, 2)?;
                                Ok([num(n,"at",1) + x * angle.cos() - y * angle.sin(),
                                    num(n,"at",2) + x * angle.sin() + y * angle.cos()])
                            };
                            let width = if let Some(stroke) = find_child(child, "stroke") {
                                required_number(stroke, "width", 1)?
                            } else { required_number(child, "width", 1)? };
                            if width <= 0. { return Err("Non-positive footprint copper width".into()); }
                            Some(core_rs::SourceCopperLine { start: point("start")?, end: point("end")?, width })
                        } else { None };
                        report.omitted_footprint_copper.push(core_rs::OmittedFootprintCopper {
                            retained_on_board: kind == "fp_line",
                            id: format!("ki-{idx}-omitted-copper-{child_idx}"), finding_code: code,
                            component_id: id.clone(), refdes: refdes.into(), value: value.into(),
                            source_layer: side.into(), source_kind: kind.into(),
                            source_footprint_sexpr: encode(node),
                            source_item_sexpr: encode(&SExpr::List(child.to_vec())), source_line_mm,
                        });
                    }
                }
                let a = (-num(n, "at", 3)).to_radians();
                for pad in &mut g.pads {
                    let x = pad.x + pad.width / 2. - g.origin[0];
                    let y = pad.y + pad.height / 2. - g.origin[1];
                    if pad.shape != "right_triangle" && (pad.angle.rem_euclid(180.) - 90.).abs() < 0.001 {
                        std::mem::swap(&mut pad.width, &mut pad.height);
                        std::mem::swap(&mut pad.hole_width, &mut pad.hole_height);
                    }
                    pad.x = x * a.cos() - y * a.sin() - pad.width / 2.;
                    pad.y = x * a.sin() + y * a.cos() - pad.height / 2.;
                    pad.angle = if pad.shape != "right_triangle" && (pad.angle/90.-(pad.angle/90.).round()).abs()<1e-6 {0.} else {-pad.angle};
                }
                for s in &mut g.silk {
                    // Embedded back footprints already name the physical board side;
                    // the renderer expects a front-template side before its own flip.
                    if val(n,"layer",1)=="B.Cu" {s.side=if s.side=="front"{"back".into()}else{"front".into()};}
                    for xy in &mut s.points {
                        let x = xy[0] - g.origin[0];
                        let y = xy[1] - g.origin[1];
                        *xy = [x * a.cos() - y * a.sin(), x * a.sin() + y * a.cos()];
                    }
                }
                let (mut minx, mut miny, mut maxx, mut maxy) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
                for pad in &g.pads {
                    if pad.shape == "right_triangle" {
                        let land = crate::common::pad_geometry::Land::new(
                            pad.x + pad.width / 2., pad.y + pad.height / 2.,
                            pad.width, pad.height, &pad.shape, 0., pad.angle,
                        );
                        for (x, y) in land.core_corners() {
                            minx = minx.min(x);
                            miny = miny.min(y);
                            maxx = maxx.max(x);
                            maxy = maxy.max(y);
                        }
                    } else {
                        minx = minx.min(pad.x);
                        miny = miny.min(pad.y);
                        maxx = maxx.max(pad.x + pad.width);
                        maxy = maxy.max(pad.y + pad.height);
                    }
                }
                let (minx, miny) = (minx - 5., miny - 5.);
                g.width = maxx - minx + 5.;
                g.height = maxy - miny + 5.;
                for pad in &mut g.pads {
                    pad.x -= minx;
                    pad.y -= miny;
                }
                for s in &mut g.silk {
                    for xy in &mut s.points {
                        xy[0] -= minx;
                        xy[1] -= miny;
                    }
                }
                g.body.x = 0.;
                g.body.y = 0.;
                g.body.width = g.width;
                g.body.height = g.height;
                let mut definition = serde_json::to_value(&g).unwrap();
                if !custom_pad_sources.is_empty() {
                    definition["source_custom_pads"] = json!(custom_pad_sources);
                    finding("CUSTOM_PAD_PROCESS_REVIEW".into(), "カスタムパッドのマスク・ペースト開口およびゾーン接続は保存した元のパッド定義と照合してください。", true);
                }
                definition["ref"] = json!(fp);
                definition["units"] = json!("canvas");
                definition["graphic_only"] = json!(g.pads.is_empty());
                // This import bakes the source footprint rotation into its pad
                // geometry. Retain the same origin and transform for 3D, while
                // preserving the model reference without opening any host file.
                definition["origin"] = json!([-minx, -miny]);
                // The library footprint this instance was placed from: shared
                // 3D models are keyed by it (with the land pattern).
                if let Some(name) = n.get(1).map(atom).map(str::trim).filter(|s| !s.is_empty() && !s.starts_with('(')) {
                    definition["source_footprint"] = json!(name);
                }
                if let Some(model) = find_child(n, "model") {
                    let xyz = |name: &str, default: f64| {
                        let xyz = find_child(model, name).and_then(|c| find_child(c, "xyz"));
                        [1, 2, 3].map(|i| xyz.and_then(|c| c.get(i)).and_then(|v| atom(v).parse::<f64>().ok()).unwrap_or(default))
                    };
                    if let Some(path) = model.get(1) {
                        definition["model_3d"] = json!({"source_path": atom(path), "offset": xyz("offset",0.),
                            "scale": xyz("scale",1.), "rotate": xyz("rotate",0.),
                            "source_rotation": num(n,"at",3), "source_back": val(n,"layer",1)=="B.Cu"});
                    }
                }
                p.library.footprints.insert(fp.clone(), definition);
                for (child_idx,child) in n.iter().filter_map(SExpr::as_list).enumerate(){let kind=child.first().map(atom).unwrap_or("");if kind.starts_with("fp_")&&kind!="fp_text"&&matches!(val(child,"layer",1),"F.Mask"|"B.Mask") {
                    if let Some(mask)=mask_graphic(child,kind,format!("ki-{idx}-mask-{child_idx}"),Some(id.clone()),|p|[10.*(p[0]*a.cos()-p[1]*a.sin())-minx,10.*(p[0]*a.sin()+p[1]*a.cos())-miny],val(n,"layer",1)=="B.Cu")? {p.board.mask_graphics.push(mask);}
                    else{finding(format!("FOOTPRINT_MASK_NOT_IMPORTED:{kind}"),"未対応のフットプリントマスク図形です。",true);}
                }}

                for source in report.omitted_footprint_copper.iter().filter(|s|s.component_id==id) {
                    if let Some(line) = &source.source_line_mm {
                        let local = |xy: [f64;2]| [xy[0]*10.-num(n,"at",1)*10.-minx, xy[1]*10.-num(n,"at",2)*10.-miny];
                        let physical = layer(&source.source_layer).ok_or("Invalid copper graphic layer")?;
                        let template = if val(n,"layer",1)=="B.Cu" { match physical.as_str(){"back_copper"=>"front_copper","front_copper"=>"back_copper",l=>l} } else { &physical };
                        p.board.copper_graphics.push(core_rs::BoardCopperGraphic{id:source.id.clone(),owner_part_id:id.clone(),
                            layer:template.into(),start:local(line.start),end:local(line.end),width:line.width*10.});
                    }
                }

                p.schematic.components.push(Component {
                    id: id.clone(),
                    refdes: refdes.into(),
                    value: value.into(),
                    footprint_ref: Some(fp.clone()),
                    symbol_ref: None,
                });
                // Each footprint creates one distinct top-level schematic component.
                // Give its placement the same occurrence identity as schematic sync.
                let component_path = core_rs::ComponentInstancePath::new([], id.clone())
                    .map_err(|e| e.to_string())?;
                let locked = n.iter().skip(2).any(|token| atom(token) == "locked")
                    || find_child(n, "locked").is_some_and(|value| {
                        value.len() == 1 || value.get(1).is_some_and(|flag| atom(flag) == "yes")
                    });
                p.board.parts.push(core_rs::BoardPart {
                    component_path: Some(component_path),
                    source_key: Some(format!("{id}@0")),
                    id: id.clone(),
                    component_id: id.clone(),
                    refdes: refdes.into(),
                    footprint_ref: fp.clone(),
                    x: num(n, "at", 1) * 10. + minx,
                    y: num(n, "at", 2) * 10. + miny,
                    layer: if val(n, "layer", 1) == "B.Cu" { "back" } else { "front" }.into(),
                    rotation: 0.,
                    flipped: false,
                    lock: locked.then(core_rs::BoardPartLock::default),
                });
                for pad in n
                    .iter()
                    .filter_map(SExpr::as_list)
                    .filter(|v| v.first().map(atom) == Some("pad"))
                {
                    if let Some(net) = nets.get_mut(val(pad, "net", 1)) {
                        let pin = format!("{id}:{}", pad.get(1).map(atom).unwrap_or(""));
                        if !net.pins.contains(&pin) {
                            net.pins.push(pin);
                        }
                    }
                }
            }
            "arc" => return Err("Curved copper tracks are not supported; convert arcs to segments in KiCad before importing".into()),
            "segment" => {
                let l=layer(val(n,"layer",1)).ok_or("Unsupported track layer")?;
                if net.is_none() && val(n,"net",1)!=if named_nets { "" } else { "0" } {return Err(format!("Unknown track net {}",val(n,"net",1)));}
                if net.is_none(){finding("UNASSIGNED_COPPER".into(),"ネット未割り当ての銅箔配線です。",true);}
                p.board.traces.push(serde_json::from_value(json!({"id":format!("ki-{idx}"),"layer":l,"net_name":net,"width":num(n,"width",1)*10.,"x1":num(n,"start",1)*10.,"y1":num(n,"start",2)*10.,"x2":num(n,"end",1)*10.,"y2":num(n,"end",2)*10.})).unwrap());
            }
            "gr_poly" if net.is_some() && layer(val(n,"layer",1)).is_some_and(|l| l.ends_with("_copper")) && matches!(val(n,"fill",1),"yes"|"solid") && graphics::width(n)==0. => {
                // Net-assigned filled copper polygon: fixed copper. It is kept as
                // a zone whose saved fill is the polygon itself (see zones::enrich).
                let outline: Vec<[f64;2]> = graphics::copper_polygon(n)?.into_iter().map(|p|[p[0]*10.,p[1]*10.]).collect();
                p.board.zones.push(serde_json::from_value(json!({"id":format!("ki-{idx}-poly"),"layer":layer(val(n,"layer",1)),"net_name":net,"outline":outline,"clearance":0.,"edge_clearance":0.,"thermal_relief":false,"spoke_width":0.})).unwrap());
                finding("COPPER_POLYGON_AS_FIXED_FILL".into(),"ネット付きの銅箔ポリゴンを、形状どおりの保存済み塗りつぶしを持つゾーンとして取り込みました。銅箔に関わる編集後の再充填では固定銅箔として扱われません。",false);
            }
            kind if kind.starts_with("gr_") => {
                let source_layer=val(n,"layer",1);
                if matches!(source_layer,"F.Mask"|"B.Mask") {
                    if let Some(mask)=mask_graphic(n,kind,format!("ki-{idx}-mask"),None,|p|[p[0]*10.,p[1]*10.],false)? {p.board.mask_graphics.push(mask);continue;}
                }

                let target=layer(source_layer).filter(|l|!l.ends_with("copper"));
                let pts=if target.is_some(){graphics::points(n,kind)?}else{None};
                if let (Some(l),Some(pts))=(target,pts) {
                    let width=graphics::width(n)*10.;
                    if width<=0.||!width.is_finite(){return Err(format!("Invalid graphic width at {idx}"));}
                    if val(n,"fill",1)=="solid" || (kind=="gr_poly"&&val(n,"fill",1)!="none") {finding(format!("GRAPHIC_FILL_NOT_IMPORTED:{source_layer}"),"塗りつぶし図形は輪郭のみ取り込みました。",true);}
                    for (i,ends) in pts.windows(2).enumerate(){p.board.traces.push(serde_json::from_value(json!({"id":if kind=="gr_line"{format!("ki-{idx}")}else{format!("ki-{idx}-{i}")},"layer":l,"width":width,"x1":ends[0][0]*10.,"y1":ends[0][1]*10.,"x2":ends[1][0]*10.,"y2":ends[1][1]*10.})).unwrap());}
                }else{
                    finding(format!("GRAPHIC_NOT_IMPORTED:{kind}:{source_layer}"),"未対応の基板図形・文字です。元のKiCadデータで確認してください。",source_layer.ends_with(".Cu")||source_layer.ends_with(".Mask")||source_layer.ends_with(".Paste")||source_layer.ends_with("SilkS")||source_layer=="Edge.Cuts");
                }
            }
            "zone" => {
                if find_child(n,"keepout").is_none(){finding("ZONE_FILL_REGENERATED".into(),"ゾーンの輪郭を取り込み、銅箔塗りつぶしを再計算します。元の穴・優先度・サーマル設定は未対応です。",true);}
                let outline: Vec<[f64; 2]> = find_child(n, "polygon")
                    .and_then(|v| find_child(v, "pts"))
                    .map(|v| {
                        v.iter()
                            .filter_map(SExpr::as_list)
                            .filter(|v| v.first().map(atom) == Some("xy"))
                            .map(|v| {
                                [
                                    v.get(1)
                                        .map(atom)
                                        .unwrap_or("0")
                                        .parse::<f64>()
                                        .unwrap_or(0.)
                                        * 10.,
                                    v.get(2)
                                        .map(atom)
                                        .unwrap_or("0")
                                        .parse::<f64>()
                                        .unwrap_or(0.)
                                        * 10.,
                                ]
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let layers: Vec<String> = if let Some(ls) = find_child(n, "layers") {
                    ls.iter().skip(1).filter_map(|v| layer(atom(v))).collect()
                } else {
                    layer(val(n, "layer", 1)).into_iter().collect()
                };
                if let Some(k) = find_child(n, "keepout") {
                    p.board.keepouts.push(serde_json::from_value(json!({"id":format!("ki-{idx}"),"outline":outline,"layers":layers,"forbid_traces":val(k,"tracks",1)=="not_allowed","forbid_vias":val(k,"vias",1)=="not_allowed","forbid_pours":val(k,"copperpour",1)=="not_allowed","forbid_parts":val(k,"footprints",1)=="not_allowed"})).unwrap());
                } else if let Some(name) = net {
                    for (i, l) in layers.iter().enumerate() {
                        p.board.zones.push(serde_json::from_value(json!({"id":format!("ki-{idx}-{i}"),"layer":l,"net_name":name,"outline":outline,"clearance":find_child(n,"connect_pads").map(|v|num(v,"clearance",1)*10.).unwrap_or(0.),"thermal_relief":true,"spoke_width":find_child(n,"fill").map(|v|num(v,"thermal_bridge_width",1)*10.).unwrap_or(0.)})).unwrap());
                    }
                }
            }
            "via" => {
                if net.is_none()&&val(n,"net",1)!=if named_nets { "" } else { "0"} {return Err(format!("Unknown via net {}",val(n,"net",1)));}
                if net.is_none(){finding("UNASSIGNED_COPPER".into(),"ネット未割り当てのビアです。",true);}
                let stack = via_stack(n, p.board.layer_count)?;
                for key in n.iter().filter_map(SExpr::as_list).filter_map(|c| c.first().map(atom)) {
                    if !matches!(key, "at"|"size"|"drill"|"layers"|"net"|"uuid"|"tstamp"|"free"|"locked"|"capping"|"filling"|"padstack"|"teardrops") {
                        finding(format!("VIA_ATTRIBUTE_{}", key.to_ascii_uppercase()),&format!("ビアの属性 `{key}` は未対応です。元ファイルの指定を確認してください。"),true);
                    }
                }
                let mut via: core_rs::BoardVia = serde_json::from_value(json!({"id":format!("ki-{idx}"),"x":num(n,"at",1)*10.,"y":num(n,"at",2)*10.,"diameter":num(n,"size",1)*10.,"drill":num(n,"drill",1)*10.,"net_name":net})).unwrap();
                via.stack = stack;
                p.board.vias.push(via);
            }
            _ => {}
        }
    }
    report.findings.sort_by(|a, b| a.code.cmp(&b.code));
    for item in &mut report.findings {
        let refs: std::collections::BTreeSet<_> = report
            .omitted_footprint_copper
            .iter()
            .filter(|source| source.finding_code == item.code)
            .map(|source| source.refdes.as_str())
            .collect();
        if !refs.is_empty() {
            item.message.push_str(&format!(
                " 対象: {}。元定義は取り込み報告の証跡に保持されています。",
                refs.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    settings::enrich(&mut p, &mut report, nodes)?;
    p.import_report = Some(report);
    p.schematic.nets = nets.into_values().collect();
    p.constraints.rules.push(IMPORT_RULE.into());
    p.schematic.synchronize_top_module_from_legacy_view();
    p.schematic.synchronize_legacy_view_from_top();
    Ok(p)
}

pub(crate) fn read_with_text(content: &str) -> Result<Project, String> {
    let mut p = read(content)?;
    text::enrich(&mut p, content);
    zones::enrich(&mut p, content);
    Ok(p)
}

/// A board plus its KiCad project (`.kicad_pro`) and custom rules
/// (`.kicad_dru`). KiCad 6+ keeps net classes and board constraints there,
/// not in the board file.
pub(crate) fn read_with_project(
    content: &str,
    project_settings: Option<&str>,
    custom_rules: Option<&str>,
) -> Result<Project, String> {
    // Rules first: the saved zone fills are fingerprinted with the design
    // rules KiCad filled them under, so applying rules afterwards would mark
    // every native fill stale.
    let mut p = read(content)?;
    rules::apply(&mut p, project_settings, custom_rules)?;
    text::enrich(&mut p, content);
    zones::enrich(&mut p, content);
    Ok(p)
}

#[cfg(test)]
mod tests {
    #[test]
    fn kicad10_named_nets_keep_pads_zones_tracks_and_vias_connected() {
        let mut source = include_str!("../fixtures/docker-smoke.kicad_pcb")
            .replace("20221018", "20260206")
            .replace("(net 0 \"\") (net 1 \"GND\")", "")
            .replace("(net 1 \"GND\")", "(net \"GND\")")
            .replace("(net 1) (net_name \"GND\")", "(net \"GND\")");
        let end = source.rfind(')').unwrap();
        source.insert_str(
            end,
            r#"
          (segment (start 9.175 10) (end 10.825 10) (width 0.2) (layer "F.Cu") (net "GND"))
          (via (at 15 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "0"))
          (segment (start 15 10) (end 16 10) (width 0.2) (layer "B.Cu") (net "0"))
          (segment (start 15 15) (end 16 15) (width 0.2) (layer "B.Cu") (net ""))
        "#,
        );
        let p = super::read(&source).unwrap();
        assert_eq!(
            p.schematic
                .nets
                .iter()
                .find(|n| n.name == "GND")
                .unwrap()
                .pins
                .len(),
            2
        );
        assert_eq!(p.board.zones.len(), 1);
        assert_eq!(p.board.zones[0].net_name, "GND");
        assert_eq!(p.board.vias[0].net_name.as_deref(), Some("0"));
        assert!(p
            .board
            .traces
            .iter()
            .any(|t| t.net_name.as_deref() == Some("GND")));
        assert!(p
            .board
            .traces
            .iter()
            .any(|t| t.net_name.as_deref() == Some("0")));
        // Legacy unknown numeric codes must still fail instead of becoming names.
        let legacy = "(kicad_pcb (version 20221018) (segment (start 0 0) (end 1 0) (width 0.2) (layer F.Cu) (net 123)))";
        assert!(super::read(legacy).is_err());
    }
    #[test]
    fn imported_model_reference_and_origin_survive_project_archive() {
        let content = include_str!("../fixtures/docker-smoke.kicad_pcb");
        let project = super::read(content).unwrap();
        let part = &project.board.parts[0];
        let geometry = &project.library.footprints[&part.footprint_ref];
        assert_eq!(
            geometry["model_3d"]["source_path"],
            "${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.step"
        );
        assert_eq!(
            geometry["model_3d"]["scale"],
            serde_json::json!([1., 1., 1.])
        );
        assert!((part.x + geometry["origin"][0].as_f64().unwrap() - 100.).abs() < 1e-9);
        assert!((part.y + geometry["origin"][1].as_f64().unwrap() - 100.).abs() < 1e-9);
        let files = crate::project_archive::project_files(&project).unwrap();
        let restored = crate::project_archive::files_project(&files).unwrap();
        assert_eq!(restored.library.footprints, project.library.footprints);
    }
    use super::*;
    const BOARD: &str = r#"(kicad_pcb (version 20171130) (layers (0 F.Cu signal) (31 B.Cu signal)) (net 0 "") (net 1 GND)
 (module Test:R (layer F.Cu) (at 10 20 90) (fp_text reference R1) (fp_text value 1k)
 (pad 1 smd rect (at 2 0 90) (size 1 2) (layers F.Cu) (net 1 GND)))
 (segment (start 10 18) (end 12 18) (width 0.25) (layer F.Cu) (net 1))
 (via (at 12 18) (size 0.6) (drill 0.3) (layers F.Cu B.Cu) (net 1))
 (zone (net 1) (layer B.Cu) (connect_pads (clearance 0.2)) (polygon (pts (xy 0 0) (xy 20 0) (xy 20 20)))))"#;
    #[test]
    fn imports_geometry_and_net_identity() {
        let p = read(BOARD).unwrap();
        assert_eq!(p.board.parts.len(), 1);
        assert_eq!(p.board.zones.len(), 1);
        assert_eq!(p.board.traces.len(), 1);
        assert_eq!(p.board.vias[0].drill, 3.);
        let part = &p.board.parts[0];
        let g = &p.library.footprints[&part.footprint_ref];
        let pad = &g["pads"][0];
        assert!(
            (part.x + pad["x"].as_f64().unwrap() + pad["width"].as_f64().unwrap() / 2. - 100.)
                .abs()
                < 1e-8
        );
        assert!(
            (part.y + pad["y"].as_f64().unwrap() + pad["height"].as_f64().unwrap() / 2. - 180.)
                .abs()
                < 1e-8
        );
        assert_eq!(pad["width"], 20.);
        assert_eq!(p.schematic.nets[0].pins.len(), 1);
        let loaded: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(loaded.board.parts[0].x, part.x);
        let candidates = crate::board::schematic_part_candidates(&loaded, &Default::default());
        let sync = crate::board::reconcile_board_parts(
            &loaded.board.parts,
            &candidates,
            crate::board::PartSyncStrategy::Replace,
        );
        assert_eq!(sync.kept, 1);
        assert_eq!(
            serde_json::to_value(&sync.parts).unwrap(),
            serde_json::to_value(&p.board.parts).unwrap()
        );
    }
    #[test]
    fn footprint_locks_survive_import_archive_and_schematic_sync() {
        let mut board = String::from("(kicad_pcb");
        for (i, flag) in ["locked", "(locked yes)", "(locked no)", "", "(locked)"].iter().enumerate() {
            board.push_str(&format!(
                "(footprint Test:R {flag} (layer F.Cu) (at {i} 1) (fp_text reference R{i})
                 (pad 1 smd rect (at 0 0) (size 1 1) (layers F.Cu)))"
            ));
        }
        board.push(')');
        let imported = read(&board).unwrap();
        let files = crate::project_archive::project_files(&imported).unwrap();
        let loaded = crate::project_archive::files_project(&files).unwrap();
        let candidates = crate::board::schematic_part_candidates(&loaded, &Default::default());
        let sync = crate::board::reconcile_board_parts(
            &loaded.board.parts,
            &candidates,
            crate::board::PartSyncStrategy::Replace,
        );
        assert_eq!(sync.kept, 5);
        for part in &sync.parts {
            assert_eq!(part.lock.is_some(), matches!(part.refdes.as_str(), "R0" | "R1" | "R4"));
            assert_eq!(part.component_path.as_ref().unwrap().component_id(), part.component_id);
        }
    }
    #[test]
    fn footprint_copper_omissions_are_explicit_persisted_fabrication_blockers() {
        let content = r#"(kicad_pcb (version 20171130)
          (module Test:R (layer F.Cu) (at 10 20) (fp_text reference R1) (fp_text value 0)
            (pad 1 smd rect (at 0 0) (size 1 1) (layers F.Cu))
            (fp_line (start 0 0) (end 2 0) (width 0.2) (layer F.Cu))
            (fp_line (start 0 1) (end 2 1) (width 0.2) (layer F.Cu))
            (fp_circle (center 0 0) (end 1 0) (width 0.2) (layer B.Cu))
            (fp_text user copper (at 0 0) (layer In1.Cu))
            (fp_line (start 0 3) (end 2 3) (width 0.2) (layer F.SilkS))))"#;
        let p = read(content).unwrap();
        let files = crate::project_archive::project_files(&p).unwrap();
        let loaded = crate::project_archive::files_project(&files).unwrap();
        let evidence = &loaded
            .import_report
            .as_ref()
            .unwrap()
            .omitted_footprint_copper;
        assert_eq!(evidence.len(), 4);
        assert_eq!(
            evidence
                .iter()
                .filter(|s| s.source_line_mm.is_some())
                .count(),
            2
        );
        assert!(evidence
            .iter()
            .all(|s| s.refdes == "R1" && s.source_footprint_sexpr.contains("pad")));
        let mut legacy = serde_json::to_value(&loaded).unwrap();
        legacy["import_report"]
            .as_object_mut()
            .unwrap()
            .remove("omitted_footprint_copper");
        let legacy: Project = serde_json::from_value(legacy).unwrap();
        assert!(legacy
            .import_report
            .unwrap()
            .omitted_footprint_copper
            .is_empty());
        let findings: Vec<_> = loaded
            .import_report
            .as_ref()
            .unwrap()
            .findings
            .iter()
            .filter(|f| f.code.starts_with("FOOTPRINT_COPPER_"))
            .collect();
        assert_eq!(findings.len(), 3);
        assert!(findings.iter().all(|f| f.blocks_fabrication));
        assert_eq!(
            findings
                .iter()
                .find(|f| f.code.ends_with("fp_line:F.Cu"))
                .unwrap()
                .count,
            2
        );
        // Isolate this blocker from the unrelated project-rule limitation.
        let mut only_copper = loaded;
        only_copper
            .import_report
            .as_mut()
            .unwrap()
            .findings
            .retain(|f| f.code.starts_with("FOOTPRINT_COPPER_"));
        let issues: Vec<_> = crate::common::fabrication_gate::configuration_issues(&only_copper)
            .into_iter()
            .filter(|i| i.code == "MFG_IMPORT_INCOMPLETE")
            .collect();
        assert_eq!(issues.len(), 3);
        assert!(issues
            .iter()
            .all(crate::common::fabrication_gate::blocks_fabrication));
    }
    #[test]
    fn omitted_copper_evidence_preserves_rotation_side_and_separate_pad_nets() {
        for (side, angle) in [("F.Cu", 90.), ("B.Cu", 90.), ("B.Cu", 33.)] {
            let content = format!(
                r#"(kicad_pcb (version 20171130)
              (net 1 A) (net 2 B)
              (module Jumper (layer {side}) (at 10 20 {angle})
                (fp_text reference J1) (fp_text value "Closed(1-2)")
                (pad 1 smd rect (at 1 2) (size 1 1) (layers {side}) (net 1 A))
                (pad 2 smd rect (at 3 4) (size 1 1) (layers {side}) (net 2 B))
                (fp_line (start 1 2) (end 3 4) (stroke (width 0.254) (type default)) (layer {side}))))"#
            );
            let p = read(&content).unwrap();
            let source = &p.import_report.as_ref().unwrap().omitted_footprint_copper[0];
            assert_eq!(source.source_layer, side);
            assert_eq!(source.value, "Closed(1-2)");
            let line = source.source_line_mm.as_ref().unwrap();
            let a: f64 = -angle * std::f64::consts::PI / 180.;
            for (actual, [x, y]) in [(line.start, [1., 2.]), (line.end, [3., 4.])] {
                assert!((actual[0] - (10. + x * a.cos() - y * a.sin())).abs() < 1e-12);
                assert!((actual[1] - (20. + x * a.sin() + y * a.cos())).abs() < 1e-12);
            }
            assert_eq!(line.width, 0.254);
            assert!(p.board.traces.is_empty());
            assert_eq!(p.schematic.nets.len(), 2);
            assert!(p.schematic.nets.iter().all(|n| n.pins.len() == 1));
            let restored = read(&format!(
                "(kicad_pcb (version 20171130) (net 1 A) (net 2 B) {})",
                source.source_footprint_sexpr
            ))
            .unwrap();
            assert_eq!(
                serde_json::to_value(restored.board).unwrap(),
                serde_json::to_value(p.board).unwrap()
            );
        }
    }

    #[test]
    fn omitted_copper_line_never_fabricates_missing_or_nonfinite_coordinates() {
        for line in [
            "(fp_line (start nan 0) (end 1 0) (width 0.2) (layer F.Cu))",
            "(fp_line (start 0 0) (width 0.2) (layer F.Cu))",
            "(fp_line (start 0 0) (end 1 0) (width 0) (layer F.Cu))",
        ] {
            assert!(read(&format!(
                "(kicad_pcb (module J (at 0 0) (fp_text reference J1) {line}))"
            ))
            .is_err());
        }
    }
    #[test]
    fn physical_silk_side_width_and_report_survive_archiving() {
        let content = r#"(kicad_pcb (version 20171130)
        (module T:R (at 10 20) (layer B.Cu) (fp_text reference R1) (fp_text value 1k)
        (pad 1 smd rect (at 0 0) (size 1 2) (layers B.Cu))
        (fp_line (start 0 4) (end 2 4) (width 0.254) (layer B.SilkS)))
        (gr_line (start 1 2) (end 3 4) (stroke (width 0.3) (type default)) (layer F.SilkS))
        (gr_circle (center 0 0) (end 1 0) (width 0.2) (layer B.SilkS))
        (gr_text omitted (at 0 0) (layer F.SilkS)))"#;
        let p = read(content).unwrap();
        assert_eq!(p.board.traces[0].layer, "front_silkscreen");
        assert_eq!(p.board.traces[0].width, 3.);
        assert!(p
            .board
            .traces
            .iter()
            .skip(1)
            .all(|t| t.layer == "back_silkscreen"));
        let library = p
            .library
            .footprints
            .iter()
            .map(|(id, f)| {
                (
                    id.clone(),
                    crate::ComponentFootprint {
                        footprint_model: crate::footprint_model_from_json(f),
                        ..Default::default()
                    },
                )
            })
            .collect();
        let pads = crate::common::footprint::resolve_board_pads(&p, &library);
        let silk = crate::board::build_board_silk(&p, &library, &pads);
        let owner = core_rs::board_part_component_path(&p.board.parts[0]).unwrap().to_string();
        let footprint = silk
            .iter()
            .find(|s| s.part_id == owner)
            .unwrap();
        assert_eq!(footprint.side, "back");
        assert!((footprint.width - 2.54).abs() < 1e-9);
        let files = crate::project_archive::project_files(&p).unwrap();
        assert!(files.contains_key("import-report.json"));
        let loaded = crate::project_archive::files_project(&files).unwrap();
        assert_eq!(
            loaded.import_report.as_ref().unwrap().source_sha256,
            crate::project_archive::hash(content.as_bytes())
        );
        assert!(loaded
            .import_report
            .as_ref()
            .unwrap()
            .findings
            .iter()
            .any(|f| f.code == "GRAPHIC_NOT_IMPORTED:gr_text:F.SilkS"
                && f.count == 1
                && f.blocks_fabrication));
        let issues = crate::common::fabrication_gate::configuration_issues(&loaded);
        assert!(issues.iter().any(|i| i.code == "MFG_IMPORT_INCOMPLETE"
            && crate::common::fabrication_gate::blocks_fabrication(i)));
    }
    #[test]
    fn malformed_geometry_fails_without_panicking() {
        for text in [
            "(kicad_pcb (via (at nan 1) (size 1) (drill 0.3) (net 0)))",
            "(kicad_pcb (segment (start 1 2) (end 3 4) (width -1)))",
            "(kicad_pcb (module R (at 1 2) (pad 1 smd rect (at 0 0) (size 1) (layers F.Cu))))",
            "(kicad_pcb) trailing",
        ] {
            assert!(read(text).is_err(), "{text}");
        }
    }
    #[test]
    fn rejects_other_formats() {
        assert!(read("(foo)").is_err());
        assert!(read("not a board").is_err());
    }
}
