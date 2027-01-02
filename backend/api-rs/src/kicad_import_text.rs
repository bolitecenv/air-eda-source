//! Board and footprint text read straight from the KiCad file.
//!
//! The attributes (shown text, layer, position, upright rotation, size, pen,
//! justification, visibility, owner) follow KiCad's rules and match its SDK on
//! the comparison corpus. The strokes are drawn with AIR-eda's stroke fonts
//! (`stroke-text-rs`), not KiCad's font, so the glyph shapes differ; the
//! import report says so.
use super::{atom, num};
use crate::kicad_symbol::{parse_sexpr, SExpr};
use core_rs::{ArtworkStroke, BoardText, Project};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

#[derive(Clone, Deserialize)]
struct NativeOwner {
    refdes: String,
    position: [f64; 2],
}
#[derive(Deserialize)]
struct NativeText {
    text: String,
    shown_text: String,
    layer: String,
    position: [f64; 2],
    rotation: f64,
    size: [f64; 2],
    thickness: f64,
    mirrored: bool,
    bold: bool,
    italic: bool,
    hidden: bool,
    horizontal_justify: i32,
    vertical_justify: i32,
    owner: Option<NativeOwner>,
    role: String,
    strokes: Vec<ArtworkStroke>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct NativeResult {
    engine: String,
    texts: Vec<NativeText>,
}
#[cfg(test)]
struct Temp(PathBuf);
#[cfg(test)]
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
/// A KiCad length in millimetres as canvas units, exact to the nanometre.
fn canvas(text: &str) -> f64 {
    super::zones::nanometres(text).map_or(0., |nm| nm as f64 / 100_000.)
}

fn nanometres(text: &str) -> i64 {
    super::zones::nanometres(text).unwrap_or(0)
}

fn child<'a>(n: &'a [SExpr], key: &str) -> Option<&'a [SExpr]> {
    n.iter()
        .filter_map(SExpr::as_list)
        .find(|c| c.first().map(atom) == Some(key))
}

/// `(key)`, `(key yes)` or a bare `key` atom.
fn flag(n: &[SExpr], key: &str) -> bool {
    n.iter().any(|c| match c {
        SExpr::Atom(a) => a == key,
        SExpr::List(l) => {
            l.first().map(atom) == Some(key) && l.get(1).is_none_or(|v| atom(v) == "yes")
        }
    })
}

/// KiCad's rotation of an integer offset (y down, counter-clockwise on screen).
fn rotate(x: i64, y: i64, degrees: f64) -> (i64, i64) {
    match degrees.rem_euclid(360.) {
        0. => (x, y),
        90. => (y, -x),
        180. => (-x, -y),
        270. => (-y, x),
        a => {
            let (s, c) = a.to_radians().sin_cos();
            let (x, y) = (x as f64, y as f64);
            (
                (x * c + y * s).round() as i64,
                (-x * s + y * c).round() as i64,
            )
        }
    }
}

/// Values for `${...}` in shown text: footprint fields first, then the
/// board's title block.
struct Variables<'a> {
    board: &'a BTreeMap<String, String>,
    footprint: BTreeMap<String, String>,
}

impl Variables<'_> {
    /// Resolve the variables KiCad resolves without its project file; unknown
    /// ones are left as written and counted.
    fn shown(&self, text: &str, layer: &str, unresolved: &mut usize) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(start) = rest.find("${") {
            out.push_str(&rest[..start]);
            let Some(len) = rest[start + 2..].find('}') else {
                break;
            };
            let name = &rest[start + 2..start + 2 + len];
            let key = name.to_uppercase();
            let value = if key == "LAYER" {
                Some(layer.to_owned())
            } else {
                self.footprint
                    .get(&key)
                    .or_else(|| self.board.get(&key))
                    .cloned()
            };
            match value {
                Some(v) => out.push_str(&v),
                None => {
                    *unresolved += 1;
                    out.push_str(&rest[start..start + 3 + len]);
                }
            }
            rest = &rest[start + 3 + len..];
        }
        out.push_str(rest);
        out
    }
}

/// The board-level variables of the title block.
fn title_block(nodes: &[SExpr]) -> BTreeMap<String, String> {
    let mut vars = BTreeMap::new();
    if let Some(block) = child(nodes, "title_block") {
        for item in block.iter().filter_map(SExpr::as_list) {
            match (
                item.first().map(atom),
                item.get(1).map(atom),
                item.get(2).map(atom),
            ) {
                (Some("title"), Some(v), _) => drop(vars.insert("TITLE".into(), v.into())),
                (Some("date"), Some(v), _) => drop(vars.insert("ISSUE_DATE".into(), v.into())),
                (Some("rev"), Some(v), _) => drop(vars.insert("REVISION".into(), v.into())),
                (Some("company"), Some(v), _) => drop(vars.insert("COMPANY".into(), v.into())),
                (Some("comment"), Some(n), Some(v)) => {
                    drop(vars.insert(format!("COMMENT{n}"), v.into()))
                }
                _ => {}
            }
        }
    }
    vars
}

/// Counts of what the reader could not reproduce exactly.
#[derive(Default)]
struct Shortfalls {
    unresolved_variables: usize,
    replaced_characters: BTreeSet<char>,
    replaced_texts: usize,
}

/// The attributes of one text node; `origin` is the owning footprint's
/// position and angle (nanometres, degrees).
fn text_record(
    n: &[SExpr],
    text: &str,
    role: &str,
    origin: Option<(i64, i64, f64)>,
    owner: Option<NativeOwner>,
    vars: &Variables,
    shortfalls: &mut Shortfalls,
) -> NativeText {
    let at = child(n, "at");
    let coordinate = |i: usize| at.and_then(|a| a.get(i)).map(atom).map_or(0, nanometres);
    let angle = at
        .and_then(|a| a.get(3))
        .map(atom)
        .and_then(|a| a.parse::<f64>().ok())
        .unwrap_or(0.)
        .rem_euclid(360.);
    let unlocked = flag(n, "unlocked") || at.is_some_and(|a| flag(a, "unlocked"));
    let (x, y) = match origin {
        Some((fx, fy, fa)) => {
            let (dx, dy) = rotate(coordinate(1), coordinate(2), fa);
            (fx + dx, fy + dy)
        }
        None => (coordinate(1), coordinate(2)),
    };
    // Footprint text is kept upright unless unlocked.
    let rotation = if origin.is_some() && !unlocked && angle > 90. && angle <= 270. {
        angle - 180.
    } else {
        angle
    };
    let layer = child(n, "layer")
        .and_then(|l| l.get(1))
        .map(atom)
        .unwrap_or("")
        .to_owned();
    let effects = child(n, "effects").unwrap_or(&[]);
    let font = child(effects, "font").unwrap_or(&[]);
    let size = child(font, "size");
    let dimension = |i: usize| size.and_then(|s| s.get(i)).map(atom).map_or(10., canvas);
    let (height, width) = (dimension(1), dimension(2));
    let thickness = child(font, "thickness")
        .and_then(|t| t.get(1))
        .map(atom)
        .map_or(0., canvas);
    let justify = child(effects, "justify").unwrap_or(&[]);
    let has = |word: &str| justify.iter().any(|j| atom(j) == word);
    let bold = flag(font, "bold");
    let italic = flag(font, "italic");
    let hidden = flag(n, "hide") || flag(effects, "hide");
    let shown_text = vars.shown(text, &layer, &mut shortfalls.unresolved_variables);
    let mirrored = has("mirror");
    let horizontal_justify = if has("left") {
        -1
    } else if has("right") {
        1
    } else {
        0
    };
    let vertical_justify = if has("top") {
        -1
    } else if has("bottom") {
        1
    } else {
        0
    };
    let position = [x as f64 / 100_000., y as f64 / 100_000.];
    let mut strokes = Vec::new();
    if !hidden && !shown_text.trim().is_empty() {
        // KiCad's default pen when none is saved, at most a quarter of the size.
        let pen = if thickness > 0. {
            thickness
        } else {
            width / if bold { 5. } else { 8. }
        }
        .min(width.min(height) / 4.);
        let style = stroke_text_rs::Style {
            size: [width, height],
            thickness: pen,
            italic,
            mirrored,
            angle: rotation,
            horizontal_justify,
            vertical_justify,
        };
        let missing = stroke_text_rs::unsupported(&shown_text);
        if !missing.is_empty() {
            shortfalls.replaced_texts += 1;
            shortfalls.replaced_characters.extend(missing);
        }
        strokes = stroke_text_rs::strokes_replacing(&shown_text, position, &style, '?')
            .into_iter()
            .map(|s| ArtworkStroke {
                points: s.points,
                width: s.width,
            })
            .collect();
    }
    NativeText {
        text: text.into(),
        shown_text,
        layer,
        position,
        rotation,
        size: [width, height],
        thickness,
        mirrored,
        bold,
        italic,
        hidden,
        horizontal_justify,
        vertical_justify,
        owner,
        role: role.into(),
        strokes,
        error: None,
    }
}

/// Every board text and footprint text field of the file, in KiCad's order:
/// board texts, then per footprint its reference, value, other texts and
/// other fields.
fn read_texts(content: &str, shortfalls: &mut Shortfalls) -> Result<NativeResult, String> {
    let root = parse_sexpr(content).ok_or("Invalid KiCad source")?;
    let nodes = root.as_list().ok_or("Invalid KiCad source")?;
    let board_vars = title_block(nodes);
    let board_scope = Variables {
        board: &board_vars,
        footprint: BTreeMap::new(),
    };
    let mut texts = Vec::new();
    for n in nodes.iter().filter_map(SExpr::as_list) {
        if n.first().map(atom) == Some("gr_text") {
            let text = n.get(1).map(atom).unwrap_or("");
            texts.push(text_record(
                n,
                text,
                "user",
                None,
                None,
                &board_scope,
                shortfalls,
            ));
        }
    }
    for fp in nodes
        .iter()
        .filter_map(SExpr::as_list)
        .filter(|n| matches!(n.first().map(atom), Some("module" | "footprint")))
    {
        let at = child(fp, "at").unwrap_or(&[]);
        let get = |i: usize| at.get(i).map(atom).unwrap_or("0");
        let origin = (
            nanometres(get(1)),
            nanometres(get(2)),
            get(3).parse::<f64>().unwrap_or(0.),
        );
        // Text-bearing children only: a property without a position (for
        // example `ki_fp_filters`) is plain data.
        let items: Vec<&[SExpr]> = fp
            .iter()
            .filter_map(SExpr::as_list)
            .filter(|c| {
                matches!(c.first().map(atom), Some("fp_text" | "property"))
                    && child(c, "at").is_some()
            })
            .collect();
        let kind = |c: &[SExpr]| match (c.first().map(atom), c.get(1).map(atom)) {
            (Some("fp_text"), Some("reference")) | (Some("property"), Some("Reference")) => {
                "reference"
            }
            (Some("fp_text"), Some("value")) | (Some("property"), Some("Value")) => "value",
            (Some("fp_text"), _) => "text",
            _ => "field",
        };
        let value_of = |role: &str| {
            items
                .iter()
                .find(|c| kind(c) == role)
                .and_then(|c| c.get(2))
                .map(atom)
                .unwrap_or("")
                .to_owned()
        };
        let refdes = value_of("reference");
        let mut footprint_vars = BTreeMap::new();
        for c in fp
            .iter()
            .filter_map(SExpr::as_list)
            .filter(|c| c.first().map(atom) == Some("property"))
        {
            if let (Some(name), Some(value)) = (c.get(1).map(atom), c.get(2).map(atom)) {
                footprint_vars.insert(name.to_uppercase(), value.to_owned());
            }
        }
        footprint_vars.insert("REFERENCE".into(), refdes.clone());
        footprint_vars.insert("VALUE".into(), value_of("value"));
        let name = fp.get(1).map(atom).unwrap_or("");
        let (library, footprint) = name.split_once(':').unwrap_or(("", name));
        footprint_vars.insert("FOOTPRINT_LIBRARY".into(), library.into());
        footprint_vars.insert("FOOTPRINT_NAME".into(), footprint.into());
        let vars = Variables {
            board: &board_vars,
            footprint: footprint_vars,
        };
        let owner = || {
            Some(NativeOwner {
                refdes: refdes.clone(),
                position: [origin.0 as f64 / 100_000., origin.1 as f64 / 100_000.],
            })
        };
        for (wanted, role) in [
            ("reference", "reference"),
            ("value", "value"),
            ("text", "user"),
            ("field", "user"),
        ] {
            for c in items.iter().filter(|c| kind(c) == wanted) {
                let text = c.get(2).map(atom).unwrap_or("");
                texts.push(text_record(
                    c,
                    text,
                    role,
                    Some(origin),
                    owner(),
                    &vars,
                    shortfalls,
                ));
            }
        }
    }
    Ok(NativeResult {
        engine: stroke_text_rs::ENGINE.into(),
        texts,
    })
}

#[cfg(test)]
pub(super) fn run_native(content: &str, script: &str) -> Result<Vec<u8>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "air-eda-kicad-text-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    let _cleanup = Temp(root.clone());
    let input = root.join("source.kicad_pcb");
    std::fs::write(&input, content).map_err(|e| e.to_string())?;
    // SDK upgrades add default fields to legacy boards. Export only fields
    // that exist in the source, including intentionally empty/hidden fields.
    let source = parse_sexpr(content).ok_or("Invalid KiCad source")?;
    let fields: Vec<_> = source.as_list().unwrap().iter().filter_map(SExpr::as_list)
        .filter(|n| matches!(n.first().map(atom),Some("module"|"footprint")))
        .map(|n| serde_json::json!({"position":[num(n,"at",1)*10.,num(n,"at",2)*10.],
            "names":n.iter().filter_map(SExpr::as_list).filter(|c|c.first().map(atom)==Some("property")).filter_map(|c|c.get(1).map(atom)).collect::<Vec<_>>()})).collect();
    let fields_file = root.join("fields.json");
    std::fs::write(&fields_file, serde_json::to_vec(&fields).unwrap())
        .map_err(|e| e.to_string())?;
    let output = root.join("result.json");
    let file = std::fs::File::create(&output).map_err(|e| e.to_string())?;
    let python=std::env::var_os("AIR_EDA_KICAD_PYTHON").map(PathBuf::from).unwrap_or_else(||{
        if cfg!(target_os="macos"){PathBuf::from("/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3")}else{PathBuf::from("python3")}
    });
    let mut child = Command::new(python)
        .arg("-c")
        .arg(script)
        .arg(&input)
        .arg(&fields_file)
        .stdout(Stdio::from(file))
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("KiCad Python unavailable: {e}"))?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < Duration::from_secs(30) => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("KiCad text conversion exceeded its bounded runtime".into());
            }
        }
    };
    if !status.success() {
        return Err("KiCad text conversion failed; configure AIR_EDA_KICAD_PYTHON with a pcbnew/wx-enabled Python runtime".into());
    }
    if std::fs::metadata(&output).map_err(|e| e.to_string())?.len() > 64 * 1024 * 1024 {
        return Err("KiCad text geometry exceeds 64 MiB".into());
    }
    std::fs::read(output).map_err(|e| e.to_string())
}
fn mapped_layer(s: &str) -> Option<String> {
    Some(
        match s {
            "F.SilkS" | "F.Silkscreen" => "front_silkscreen",
            "B.SilkS" | "B.Silkscreen" => "back_silkscreen",
            "F.Mask" => "front_mask",
            "B.Mask" => "back_mask",
            "F.Fab" => "front_fab",
            "B.Fab" => "back_fab",
            "Cmts.User" | "User.Comments" => "user_comments",
            "Dwgs.User" | "User.Drawings" => "user_drawings",
            _ => return None,
        }
        .into(),
    )
}
fn opposite(layer: String) -> String {
    match layer.as_str() {
        "front_silkscreen" => "back_silkscreen".into(),
        "back_silkscreen" => "front_silkscreen".into(),
        "front_mask" => "back_mask".into(),
        "back_mask" => "front_mask".into(),
        "front_fab" => "back_fab".into(),
        "back_fab" => "front_fab".into(),
        _ => layer,
    }
}
pub(super) fn enrich(project: &mut Project, content: &str) {
    let expected = project
        .import_report
        .as_ref()
        .map(|r| {
            r.source_counts.get("gr_text").copied().unwrap_or(0)
                + r.source_counts
                    .get("footprint:fp_text")
                    .copied()
                    .unwrap_or(0)
                + r.source_counts
                    .get("footprint:property")
                    .copied()
                    .unwrap_or(0)
        })
        .unwrap_or(0);
    if expected == 0 {
        return;
    }
    let mut shortfalls = Shortfalls::default();
    let result = match read_texts(content, &mut shortfalls) {
        Ok(r) => r,
        Err(error) => {
            project
                .import_report
                .as_mut()
                .unwrap()
                .findings
                .push(core_rs::CadImportFinding {
                    code: "TEXT_ENGINE_UNAVAILABLE".into(),
                    count: expected,
                    message: format!("文字を読み込めませんでした。{error}"),
                    blocks_fabrication: true,
                });
            return;
        }
    };
    let root = parse_sexpr(content).unwrap();
    let nodes = root.as_list().unwrap();
    let mut duplicates = BTreeMap::<String, usize>::new();
    let mut texts = Vec::new();
    let mut failures = 0;
    for mut native in result.texts {
        let Some(mut layer) = mapped_layer(&native.layer) else {
            failures += 1;
            continue;
        };
        let owner = if let Some(owner) = native.owner {
            let found = nodes.iter().enumerate().find_map(|(idx, node)| {
                let n = node.as_list()?;
                if !matches!(n.first().map(atom), Some("module" | "footprint")) {
                    return None;
                }
                let refdes = n
                    .iter()
                    .filter_map(SExpr::as_list)
                    .find_map(|v| {
                        if v.first().map(atom) == Some("fp_text")
                            && v.get(1).map(atom) == Some("reference")
                            || v.first().map(atom) == Some("property")
                                && v.get(1).map(atom) == Some("Reference")
                        {
                            v.get(2).map(atom)
                        } else {
                            None
                        }
                    })
                    .unwrap_or("");
                (refdes == owner.refdes
                    && (num(n, "at", 1) * 10. - owner.position[0]).abs() < 0.0001
                    && (num(n, "at", 2) * 10. - owner.position[1]).abs() < 0.0001)
                    .then(|| format!("ki-{idx}"))
            });
            let Some(id) = found else {
                failures += 1;
                continue;
            };
            let Some(part) = project.board.parts.iter().find(|p| p.id == id) else {
                failures += 1;
                continue;
            };
            for stroke in &mut native.strokes {
                for p in &mut stroke.points {
                    p[0] -= part.x;
                    p[1] -= part.y;
                }
            }
            native.position[0] -= part.x;
            native.position[1] -= part.y;
            if part.layer == "back" || part.flipped {
                layer = opposite(layer);
            }
            Some(id)
        } else {
            None
        };
        if native.error.is_some()
            || native.strokes.iter().any(|s| {
                !s.width.is_finite()
                    || s.width <= 0.
                    || s.points.iter().flatten().any(|v| !v.is_finite())
            })
        {
            failures += 1;
            continue;
        }
        let identity = serde_json::json!([
            owner,
            native.role,
            native.text,
            layer,
            native.position,
            native.rotation,
            native.size,
            native.mirrored
        ]);
        let hash = crate::project_archive::hash(identity.to_string().as_bytes());
        let occurrence = duplicates.entry(hash.clone()).or_default();
        let id = format!("ki-text-{}-{}", &hash[..20], occurrence);
        *occurrence += 1;
        texts.push(BoardText {
            id,
            text: native.text,
            shown_text: native.shown_text,
            layer,
            owner_part_id: owner,
            position: native.position,
            rotation: native.rotation,
            size: native.size,
            thickness: native.thickness,
            mirrored: native.mirrored,
            bold: native.bold,
            italic: native.italic,
            hidden: native.hidden,
            horizontal_justify: native.horizontal_justify,
            vertical_justify: native.vertical_justify,
            role: native.role,
            geometry_engine: result.engine.clone(),
            strokes: native.strokes,
        });
    }
    texts.sort_by(|a, b| a.id.cmp(&b.id));
    let drawn = texts.iter().filter(|t| !t.strokes.is_empty()).count();
    project.board.texts = texts;
    let report = project.import_report.as_mut().unwrap();
    if drawn > 0 {
        report.findings.push(core_rs::CadImportFinding {
            code: "TEXT_FONT_SUBSTITUTED".into(),
            count: drawn,
            message: "文字はKiCadのフォントではなく、AIR-edaの線フォント（Hershey・KST32B）で描き直しました。位置・大きさ・向き・寄せ方は元データどおりですが、字形は元の基板と異なります。シルク印刷の前に確認してください。".into(),
            blocks_fabrication: false,
        });
    }
    if shortfalls.replaced_texts > 0 {
        report.findings.push(core_rs::CadImportFinding {
            code: "TEXT_CHARACTERS_REPLACED".into(),
            count: shortfalls.replaced_texts,
            message: format!(
                "線フォントにない文字を「?」で描きました: {}",
                shortfalls.replaced_characters.iter().collect::<String>()
            ),
            blocks_fabrication: true,
        });
    }
    if shortfalls.unresolved_variables > 0 {
        report.findings.push(core_rs::CadImportFinding {
            code: "TEXT_VARIABLES_UNRESOLVED".into(),
            count: shortfalls.unresolved_variables,
            message: "基板ファイルだけでは値が決まらない文字変数（${...}）を、そのまま表示しています。元のプロジェクトの設定を確認してください。".into(),
            blocks_fabrication: true,
        });
    }
    if failures == 0 {
        project
            .import_report
            .as_mut()
            .unwrap()
            .findings
            .retain(|f| {
                !f.code.starts_with("FOOTPRINT_TEXT_NOT_IMPORTED:")
                    && !f.code.starts_with("GRAPHIC_NOT_IMPORTED:gr_text:")
            });
    } else {
        project
            .import_report
            .as_mut()
            .unwrap()
            .findings
            .push(core_rs::CadImportFinding {
                code: "TEXT_GEOMETRY_INCOMPLETE".into(),
                count: failures,
                message: "一部の文字を取り込めませんでした（未対応の層など）。".into(),
                blocks_fabrication: true,
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The KiCad SDK's reading of the same file: the reference the file
    /// reader is compared with. Test-only.
    fn sdk_convert(content: &str) -> Result<NativeResult, String> {
        serde_json::from_slice(&run_native(
            content,
            include_str!("../scripts/kicad_text_geometry.py"),
        )?)
        .map_err(|e| format!("Invalid KiCad text result: {e}"))
    }

    #[test]
    fn board_text_is_read_without_kicad_and_reported_as_redrawn() {
        let project =
            crate::kicad_import::read_with_text(include_str!("../fixtures/docker-smoke.kicad_pcb"))
                .unwrap();
        let text = project
            .board
            .texts
            .iter()
            .find(|t| t.text == "AIR-eda")
            .unwrap();
        assert!(!text.strokes.is_empty());
        assert_eq!(text.geometry_engine, stroke_text_rs::ENGINE);
        let findings = &project.import_report.as_ref().unwrap().findings;
        let redrawn = findings
            .iter()
            .find(|f| f.code == "TEXT_FONT_SUBSTITUTED")
            .unwrap();
        assert!(!redrawn.blocks_fabrication);
        assert!(
            !findings
                .iter()
                .any(|f| f.code.starts_with("TEXT_") && f.blocks_fabrication),
            "{findings:?}"
        );
    }

    #[test]
    fn footprint_fields_resolve_variables_turn_upright_and_skip_plain_properties() {
        let board = r#"(kicad_pcb (version 20260206) (generator "test")
          (title_block (title "Demo") (rev "B"))
          (gr_text "${TITLE} rev ${REVISION} ${PROJECTNAME}" (at 10 20 360) (layer "F.SilkS")
            (effects (font (size 1 1) (thickness 0.15))))
          (footprint "Lib:Part" (layer "F.Cu") (at 50 40 180)
            (property "Reference" "U7" (at 1 2 180) (layer "F.SilkS")
              (effects (font (size 1 1) (thickness 0.15))))
            (property "Value" "LM317" (at 0 -2 180) (unlocked yes) (layer "F.Fab")
              (effects (font (size 1 1) (thickness 0.15))))
            (property ki_fp_filters "R_*")
            (fp_text user "${REFERENCE}:${VALUE} ~{EN}" (at 0 0 270) (layer "F.Fab")
              (effects (font (size 1 1) (thickness 0.15)) (justify left mirror)))))"#;
        let mut shortfalls = Shortfalls::default();
        let texts = read_texts(board, &mut shortfalls).unwrap().texts;
        assert_eq!(texts.len(), 4);
        assert_eq!(texts[0].shown_text, "Demo rev B ${PROJECTNAME}");
        assert_eq!(texts[0].rotation, 0.);
        assert_eq!(shortfalls.unresolved_variables, 1);
        // Reference: offset (1, 2) turned 180° about the footprint, upright.
        assert_eq!(texts[1].role, "reference");
        assert_eq!(texts[1].position, [490., 380.]);
        assert_eq!(texts[1].rotation, 0.);
        // Unlocked text keeps its angle.
        assert_eq!(texts[2].role, "value");
        assert_eq!(texts[2].rotation, 180.);
        assert_eq!(texts[3].shown_text, "U7:LM317 ~{EN}");
        assert_eq!(texts[3].rotation, 90.);
        assert!(texts[3].mirrored);
        assert_eq!(texts[3].horizontal_justify, -1);
        assert!(texts.iter().all(|t| !t.strokes.is_empty()));
    }

    /// Save the KiCad SDK's text records of every board in KICAD_TEXT_CORPUS
    /// as `<board>.texts.json` in KICAD_TEXT_ORACLE.
    #[test]
    #[ignore = "needs the KiCad SDK; set KICAD_TEXT_CORPUS and KICAD_TEXT_ORACLE"]
    fn dump_sdk_texts() {
        let dir = std::path::PathBuf::from(std::env::var("KICAD_TEXT_CORPUS").unwrap());
        let out = std::path::PathBuf::from(std::env::var("KICAD_TEXT_ORACLE").unwrap());
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "kicad_pcb") {
                continue;
            }
            let content = std::fs::read_to_string(&path).unwrap();
            let bytes =
                run_native(&content, include_str!("../scripts/kicad_text_geometry.py")).unwrap();
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            std::fs::write(out.join(format!("{name}.texts.json")), bytes).unwrap();
        }
    }

    /// Compare every text attribute the reader produces with the KiCad SDK on
    /// each board of a corpus. Only the strokes may differ (other font).
    #[test]
    #[ignore = "needs the KiCad SDK; set KICAD_TEXT_CORPUS to a directory of .kicad_pcb files"]
    fn the_file_reader_matches_the_kicad_sdk_text_attributes_on_a_corpus() {
        let dir = std::path::PathBuf::from(std::env::var("KICAD_TEXT_CORPUS").unwrap());
        let mut boards: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "kicad_pcb"))
            .collect();
        boards.sort();
        let canonical = |layer: &str| mapped_layer(layer).unwrap_or_else(|| layer.to_owned());
        let mut failures = Vec::new();
        let (mut total, mut outline_fonts) = (0, 0);
        for path in boards {
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            let content = std::fs::read_to_string(&path).unwrap();
            let sdk = sdk_convert(&content).unwrap();
            let file = read_texts(&content, &mut Shortfalls::default()).unwrap();
            if sdk.texts.len() != file.texts.len() {
                failures.push(format!(
                    "{name}: {} SDK texts, {} read",
                    sdk.texts.len(),
                    file.texts.len()
                ));
                continue;
            }
            for (i, (a, b)) in sdk.texts.iter().zip(&file.texts).enumerate() {
                let close = |x: f64, y: f64| (x - y).abs() < 1e-9;
                let same = a.text == b.text
                    && a.shown_text == b.shown_text
                    && canonical(&a.layer) == canonical(&b.layer)
                    && close(a.position[0], b.position[0])
                    && close(a.position[1], b.position[1])
                    && close(a.rotation, b.rotation)
                    && close(a.size[0], b.size[0])
                    && close(a.size[1], b.size[1])
                    && close(a.thickness, b.thickness)
                    && (a.mirrored, a.bold, a.italic, a.hidden) == (b.mirrored, b.bold, b.italic, b.hidden)
                    && (a.horizontal_justify, a.vertical_justify) == (b.horizontal_justify, b.vertical_justify)
                    && a.role == b.role
                    && a.owner.as_ref().map(|o| (&o.refdes, o.position)) == b.owner.as_ref().map(|o| (&o.refdes, o.position))
                    // KiCad's SDK cannot stroke outline (TrueType) fonts and
                    // reports an error; the reader draws them with the stroke font.
                    && (a.error.is_some() || a.strokes.is_empty() == b.strokes.is_empty());
                if a.error.is_some() {
                    outline_fonts += 1;
                }
                if !same {
                    let show = |t: &NativeText| {
                        format!(
                            "{:?} {:?} {} {:?} {} {:?} {} m{} b{} i{} h{} j{},{} {} {:?}",
                            t.text,
                            t.shown_text,
                            canonical(&t.layer),
                            t.position,
                            t.rotation,
                            t.size,
                            t.thickness,
                            t.mirrored,
                            t.bold,
                            t.italic,
                            t.hidden,
                            t.horizontal_justify,
                            t.vertical_justify,
                            t.role,
                            t.owner.as_ref().map(|o| (&o.refdes, o.position))
                        )
                    };
                    failures.push(format!(
                        "{name} #{i}:\n  sdk  {}\n  file {}",
                        show(a),
                        show(b)
                    ));
                }
            }
            total += file.texts.len();
            eprintln!("{name}: {} texts match the SDK", file.texts.len());
        }
        assert!(
            failures.is_empty(),
            "{}",
            failures[..failures.len().min(20)].join("\n")
        );
        eprintln!("{total} texts compared; {outline_fonts} outline-font texts the SDK could not stroke are drawn");
    }
}
