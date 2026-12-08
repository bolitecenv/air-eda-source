//! KiCad project rules: `.kicad_pro` board constraints and net classes, and
//! the `.kicad_dru` custom rules AIR-eda can enforce exactly.
//!
//! A rule is applied only when its meaning maps one-to-one onto an AIR-eda
//! check. Everything else is kept verbatim in the import report and blocks
//! fabrication, so an unenforced constraint is never silently dropped.
use super::SExpr;
use crate::kicad_symbol::parse_sexpr;
use core_rs::{
    CadImportFinding, NetClass, NetClassAssignment, Project, ViaKind, ViaSizeRule,
    DEFAULT_NET_CLASS,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const MM: f64 = 10.0;

#[derive(Default)]
struct Ledger {
    applied: BTreeMap<String, Value>,
    /// Retained for review; not enforced, not blocking.
    informational: Vec<String>,
    /// Not enforced and blocking fabrication.
    unsupported: Vec<String>,
}

pub(super) fn apply(
    project: &mut Project,
    pro: Option<&str>,
    dru: Option<&str>,
) -> Result<(), String> {
    if pro.is_none() && dru.is_none() {
        return Ok(());
    }
    let mut ledger = Ledger::default();
    let mut rules = project.design_rules.clone();
    let mut source = json!({});
    if let Some(text) = pro {
        let settings: Value =
            serde_json::from_str(text).map_err(|e| format!("Invalid .kicad_pro: {e}"))?;
        project_settings(&settings, &mut rules, &mut ledger)?;
        source["kicad_pro_net_settings"] = settings["net_settings"].clone();
        source["kicad_pro_rules"] = settings["board"]["design_settings"]["rules"].clone();
        source["kicad_pro_rule_severities"] =
            settings["board"]["design_settings"]["rule_severities"].clone();
    }
    if let Some(text) = dru {
        let setup_min_width = project
            .import_report
            .as_ref()
            .and_then(|r| r.source_settings.as_ref())
            .and_then(|s| s["applied_rules"]["min_track_width"].as_f64());
        let source_min_width = mm(&source["kicad_pro_rules"]["min_track_width"])
            .filter(|v| *v > 0.0)
            .or(setup_min_width)
            .unwrap_or(0.0);
        custom_rules(text, &mut rules, &mut ledger, source_min_width)?;
        source["kicad_dru"] = json!(text);
    }
    // KiCad lets a custom clearance rule relax a net class; AIR-eda only ever
    // raises a pair to the larger value, so such a rule cannot be reproduced.
    let largest_class = rules
        .net_classes
        .iter()
        .filter_map(|c| c.clearance)
        .fold(0.0, f64::max);
    if let Some(Value::Number(n)) = ledger.applied.get("dru:min_via_track_clearance") {
        if n.as_f64().unwrap_or(0.0) < largest_class {
            ledger.unsupported.push(format!(
                "custom via-to-track clearance {:.4} mm is below a net-class clearance ({:.4} mm); KiCad lets it relax the class, AIR-eda cannot",
                n.as_f64().unwrap_or(0.0) / MM,
                largest_class / MM
            ));
        }
    }
    rules.preset = format!(
        "KiCad project ({} copper layers)",
        project.board.layer_count
    );
    rules.validate().map_err(|e| {
        format!(
            "Imported KiCad rules are inconsistent: {}",
            e.violations
                .iter()
                .map(|v| v.message.clone())
                .collect::<Vec<_>>()
                .join("; ")
        )
    })?;
    project.design_rules = rules;

    // The board import always writes a report; rules never arrive without one.
    let Some(report) = project.import_report.as_mut() else {
        return Ok(());
    };
    let settings = report.source_settings.get_or_insert_with(|| json!({}));
    settings["project_rules"] = json!({
        "applied": ledger.applied,
        "informational": ledger.informational,
        "unsupported": ledger.unsupported,
        "source": source,
    });
    settings["status"] = json!(if ledger.unsupported.is_empty() {
        "rules_applied"
    } else {
        "partial"
    });
    settings["unapplied_settings"] = json!([
        "The physical stackup comes from the board file; see the PHYSICAL_STACKUP_* finding.",
        "KiCad rule severities are recorded, not remapped onto AIR-eda findings.",
        "Board-setup values listed under project_rules.informational are not checked.",
    ]);
    report
        .findings
        .retain(|f| f.code != "PROJECT_RULES_PARTIAL" && f.code != "PROJECT_RULES_NOT_IMPORTED");
    report.findings.push(CadImportFinding {
        code: "PROJECT_RULES_IMPORTED".into(),
        count: ledger.applied.len(),
        message: format!(
            "KiCadプロジェクトの設計ルールを反映しました（{}項目、ネットクラス{}件）。DRCは基板制約・ネットクラスのクリアランス・対応するカスタムルールで判定します。",
            ledger.applied.len(),
            project.design_rules.net_classes.len()
        ),
        blocks_fabrication: false,
    });
    if !ledger.unsupported.is_empty() {
        report.findings.push(CadImportFinding {
            code: "PROJECT_RULE_UNSUPPORTED".into(),
            count: ledger.unsupported.len(),
            message: format!(
                "適用できないKiCadルールがあります（判定されません）: {}",
                ledger.unsupported.join(" / ")
            ),
            blocks_fabrication: true,
        });
    }
    Ok(())
}

fn mm(value: &Value) -> Option<f64> {
    value.as_f64().filter(|v| v.is_finite()).map(|v| v * MM)
}

fn project_settings(
    settings: &Value,
    rules: &mut core_rs::DesignRulesConfig,
    ledger: &mut Ledger,
) -> Result<(), String> {
    let board = &settings["board"]["design_settings"]["rules"];
    let set = |key: &str, value: f64, ledger: &mut Ledger| {
        ledger
            .applied
            .insert(format!("kicad_pro:{key}"), json!(value / MM));
    };
    if let Some(v) = mm(&board["min_clearance"]).filter(|v| *v > 0.0) {
        // KiCad's general clearance is every different-net copper pair.
        rules.min_clearance = v;
        rules.min_via_clearance = v;
        rules.min_via_track_clearance = v;
        rules.min_via_pad_clearance = v;
        rules.min_pad_track_clearance = None;
        rules.min_pth_track_clearance = None;
        set("min_clearance", v, ledger);
    }
    for (key, field) in [
        ("min_track_width", &mut rules.min_track_width),
        ("min_copper_edge_clearance", &mut rules.min_edge_clearance),
        ("min_hole_to_hole", &mut rules.min_via_hole_clearance),
        ("min_via_diameter", &mut rules.min_via_diameter),
        ("min_through_hole_diameter", &mut rules.min_via_drill),
    ] {
        if let Some(v) = mm(&board[key]).filter(|v| *v > 0.0) {
            *field = v;
            set(key, v, ledger);
        }
    }
    if let Some(v) = mm(&board["min_hole_clearance"]).filter(|v| *v > 0.0) {
        rules.min_hole_clearance = Some(v);
        set("min_hole_clearance", v, ledger);
    }
    // Board-setup via limits come first; custom rules after them take
    // precedence per limit, as in KiCad.
    let positive = |key: &str| mm(&board[key]).filter(|v| *v > 0.0);
    let mut setup_rules = Vec::new();
    if positive("min_via_diameter").is_some() || positive("min_through_hole_diameter").is_some() {
        setup_rules.push(ViaSizeRule {
            name: "board setup: via".into(),
            via_kinds: vec![ViaKind::Through, ViaKind::Blind, ViaKind::Buried],
            min_diameter: positive("min_via_diameter"),
            min_drill: positive("min_through_hole_diameter"),
            ..Default::default()
        });
    }
    if positive("min_microvia_diameter").is_some() || positive("min_microvia_drill").is_some() {
        setup_rules.push(ViaSizeRule {
            name: "board setup: microvia".into(),
            via_kinds: vec![ViaKind::Micro],
            min_diameter: positive("min_microvia_diameter"),
            min_drill: positive("min_microvia_drill"),
            ..Default::default()
        });
        for key in ["min_microvia_diameter", "min_microvia_drill"] {
            if let Some(v) = positive(key) {
                set(key, v, ledger);
            }
        }
    }
    if let Some(v) = positive("min_via_annular_width") {
        setup_rules.push(ViaSizeRule {
            name: "board setup: annular width".into(),
            min_annular_width: Some(v),
            ..Default::default()
        });
        // KiCad's annular minimum also covers plated component holes.
        rules.min_pth_annular_width = Some(v);
        set("min_via_annular_width", v, ledger);
    }
    rules.via_size_rules = setup_rules;
    for key in [
        "max_error",
        "min_connection",
        "min_groove_width",
        "min_resolved_spokes",
        "min_silk_clearance",
        "min_text_height",
        "min_text_thickness",
        "solder_mask_to_copper_clearance",
        "use_height_for_length_calcs",
    ] {
        if !board[key].is_null() {
            ledger.informational.push(format!("{key}={}", board[key]));
        }
    }

    let net = &settings["net_settings"];
    let mut classes = Vec::new();
    for class in net["classes"].as_array().into_iter().flatten() {
        let name = class["name"].as_str().unwrap_or_default().to_string();
        classes.push(NetClass {
            priority: class["priority"]
                .as_i64()
                .unwrap_or(if name == DEFAULT_NET_CLASS {
                    i64::MAX
                } else {
                    0
                }),
            clearance: mm(&class["clearance"]),
            track_width: mm(&class["track_width"]),
            via_diameter: mm(&class["via_diameter"]),
            via_drill: mm(&class["via_drill"]),
            microvia_diameter: mm(&class["microvia_diameter"]),
            microvia_drill: mm(&class["microvia_drill"]),
            diff_pair_width: mm(&class["diff_pair_width"]),
            diff_pair_gap: mm(&class["diff_pair_gap"]),
            diff_pair_via_gap: mm(&class["diff_pair_via_gap"]),
            name,
        });
    }
    let mut assignments = Vec::new();
    for pattern in net["netclass_patterns"].as_array().into_iter().flatten() {
        let (Some(text), Some(class)) = (pattern["pattern"].as_str(), pattern["netclass"].as_str())
        else {
            continue;
        };
        // KiCad matches a pattern as an anchored regex or wildcard. Without
        // regex metacharacters both readings are the same wildcard match.
        if text.contains(['.', '^', '$', '+', '(', ')', '[', ']', '{', '}', '|', '\\']) {
            ledger.unsupported.push(format!(
                "net class pattern '{text}' → {class} (regular expression)"
            ));
            continue;
        }
        assignments.push(NetClassAssignment {
            pattern: text.into(),
            net_class: class.into(),
        });
    }
    // Explicit per-net assignments: { net: class } or { net: [classes] }.
    if let Some(map) = net["netclass_assignments"].as_object() {
        for (net_name, value) in map {
            let names: Vec<&str> = match value {
                Value::String(s) => vec![s.as_str()],
                Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
                _ => vec![],
            };
            for class in names {
                if net_name.contains(['*', '?']) {
                    ledger.unsupported.push(format!(
                        "net class assignment for '{net_name}' (name contains a wildcard)"
                    ));
                    continue;
                }
                assignments.push(NetClassAssignment {
                    pattern: net_name.clone(),
                    net_class: class.into(),
                });
            }
        }
    }
    if let Some(default) = classes.iter().find(|c| c.name == DEFAULT_NET_CLASS) {
        if let Some(v) = default.track_width {
            rules.default_track_width = v;
        }
        if let Some(v) = default.via_diameter {
            rules.default_via_diameter = v;
        }
        if let Some(v) = default.via_drill {
            rules.default_via_drill = v;
        }
    }
    ledger.applied.insert(
        "kicad_pro:net_classes".into(),
        json!(classes.iter().map(|c| c.name.clone()).collect::<Vec<_>>()),
    );
    ledger.applied.insert(
        "kicad_pro:net_class_assignments".into(),
        json!(assignments.len()),
    );
    rules.net_classes = classes;
    rules.net_class_assignments = assignments;
    Ok(())
}

/// `0.1mm`, `4mil`, `0.004in`, `100um`; a bare number is millimetres.
fn length(text: &str) -> Option<f64> {
    let text = text.trim();
    let (number, scale) = [("mm", 1.0), ("mil", 0.0254), ("um", 0.001), ("in", 25.4)]
        .into_iter()
        .find_map(|(unit, scale)| text.strip_suffix(unit).map(|n| (n, scale)))
        .unwrap_or((text, 1.0));
    number
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v * scale * MM)
}

/// One `side.field == 'value'` comparison.
#[derive(Debug, Clone, PartialEq)]
struct Test {
    side: char,
    field: String,
    value: String,
}

/// A condition as an OR of ANDs. `None`: outside the supported grammar.
fn condition(text: &str) -> Option<Vec<Vec<Test>>> {
    let tokens = tokenize(text)?;
    let mut pos = 0;
    let dnf = or_expr(&tokens, &mut pos)?;
    (pos == tokens.len()).then_some(dnf)
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Open,
    Close,
    And,
    Or,
    Test(Test),
}

fn tokenize(text: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            c if c.is_whitespace() => i += 1,
            '(' => {
                tokens.push(Token::Open);
                i += 1;
            }
            ')' => {
                tokens.push(Token::Close);
                i += 1;
            }
            '&' if chars.get(i + 1) == Some(&'&') => {
                tokens.push(Token::And);
                i += 2;
            }
            '|' if chars.get(i + 1) == Some(&'|') => {
                tokens.push(Token::Or);
                i += 2;
            }
            'A' | 'B' if chars.get(i + 1) == Some(&'.') => {
                let side = chars[i];
                i += 2;
                let start = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let field: String = chars[start..i].iter().collect();
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
                if chars.get(i) != Some(&'=') || chars.get(i + 1) != Some(&'=') {
                    return None;
                }
                i += 2;
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
                let quote = *chars.get(i)?;
                if quote != '\'' && quote != '"' {
                    return None;
                }
                i += 1;
                let start = i;
                while i < chars.len() && chars[i] != quote {
                    i += 1;
                }
                let value: String = chars[start..i.min(chars.len())].iter().collect();
                i += 1;
                tokens.push(Token::Test(Test { side, field, value }));
            }
            _ => return None,
        }
    }
    Some(tokens)
}

fn or_expr(tokens: &[Token], pos: &mut usize) -> Option<Vec<Vec<Test>>> {
    let mut terms = and_expr(tokens, pos)?;
    while tokens.get(*pos) == Some(&Token::Or) {
        *pos += 1;
        terms.extend(and_expr(tokens, pos)?);
    }
    Some(terms)
}

fn and_expr(tokens: &[Token], pos: &mut usize) -> Option<Vec<Vec<Test>>> {
    let mut product = primary(tokens, pos)?;
    while tokens.get(*pos) == Some(&Token::And) {
        *pos += 1;
        let right = primary(tokens, pos)?;
        product = product
            .iter()
            .flat_map(|l| {
                right
                    .iter()
                    .map(move |r| l.iter().chain(r).cloned().collect())
            })
            .collect();
    }
    Some(product)
}

fn primary(tokens: &[Token], pos: &mut usize) -> Option<Vec<Vec<Test>>> {
    match tokens.get(*pos)? {
        Token::Open => {
            *pos += 1;
            let inner = or_expr(tokens, pos)?;
            (tokens.get(*pos) == Some(&Token::Close)).then(|| {
                *pos += 1;
                inner
            })
        }
        Token::Test(test) => {
            *pos += 1;
            Some(vec![vec![test.clone()]])
        }
        _ => None,
    }
}

fn via_kinds(value: &str) -> Option<Vec<ViaKind>> {
    Some(match value {
        "Through" => vec![ViaKind::Through],
        "Micro" => vec![ViaKind::Micro],
        "Blind" => vec![ViaKind::Blind],
        "Buried" => vec![ViaKind::Buried],
        "Blind/buried" | "Blind/Buried" => vec![ViaKind::Blind, ViaKind::Buried],
        _ => return None,
    })
}

/// The via kinds every term selects (empty = all vias); `None` if any term
/// tests anything but `A.Type == 'Via'` and `A.Via_Type`.
fn via_selection(dnf: &[Vec<Test>]) -> Option<Vec<ViaKind>> {
    let mut kinds = Vec::new();
    let mut any = false;
    for term in dnf {
        if !term
            .iter()
            .any(|t| t.side == 'A' && t.field == "Type" && t.value == "Via")
        {
            return None;
        }
        let mut term_kinds = None;
        for t in term {
            match (t.side, t.field.as_str()) {
                ('A', "Type") if t.value == "Via" => {}
                ('A', "Via_Type") if term_kinds.is_none() => {
                    term_kinds = Some(via_kinds(&t.value)?)
                }
                _ => return None,
            }
        }
        match term_kinds {
            None => any = true,
            Some(k) => kinds.extend(k),
        }
    }
    if any {
        return Some(Vec::new());
    }
    kinds.sort_by_key(|k| *k as u8);
    kinds.dedup();
    Some(kinds)
}

fn is_pth_pad(dnf: &[Vec<Test>]) -> bool {
    dnf.iter().all(|term| {
        term.len() == 2
            && term
                .iter()
                .any(|t| t.side == 'A' && t.field == "Type" && t.value == "Pad")
            && term
                .iter()
                .any(|t| t.side == 'A' && t.field == "Pad_Type" && t.value == "Through-hole")
    })
}

/// Every term is (any via, either side) against a track or arc on the other.
fn is_via_to_track(dnf: &[Vec<Test>]) -> bool {
    dnf.iter().all(|term| {
        let via = |s: char| {
            term.iter()
                .any(|t| t.side == s && t.field == "Type" && t.value == "Via")
        };
        let track = |s: char| {
            term.iter().any(|t| {
                t.side == s && t.field == "Type" && (t.value == "Track" || t.value == "Arc")
            })
        };
        term.len() == 2 && ((via('A') && track('B')) || (via('B') && track('A')))
    })
}

fn custom_rules(
    text: &str,
    rules: &mut core_rs::DesignRulesConfig,
    ledger: &mut Ledger,
    source_min_width: f64,
) -> Result<(), String> {
    let body: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    let root = parse_sexpr(&format!("({body})")).ok_or("Invalid .kicad_dru")?;
    let nodes = root.as_list().unwrap_or_default();
    // A conditional override can lower a global minimum for just one net or layer.
    // The scalar board rule can represent a single unqualified width constraint.
    let width_constraints = nodes
        .iter()
        .filter_map(SExpr::as_list)
        .filter(|rule| rule.first().and_then(SExpr::as_atom) == Some("rule"))
        .flat_map(|rule| rule.iter().filter_map(SExpr::as_list))
        .filter(|c| {
            c.first().and_then(SExpr::as_atom) == Some("constraint")
                && c.get(1).and_then(SExpr::as_atom) == Some("track_width")
        })
        .count();
    let setup_minimum = |kinds: &[ViaKind],
                         pick: fn(&ViaSizeRule) -> Option<f64>,
                         rules: &core_rs::DesignRulesConfig| {
        rules
            .via_size_rules
            .iter()
            .filter(|r| r.name.starts_with("board setup"))
            .filter(|r| {
                r.via_kinds.is_empty()
                    || kinds.is_empty()
                    || kinds.iter().any(|k| r.via_kinds.contains(k))
            })
            .filter_map(pick)
            .fold(0.0, f64::max)
    };
    for node in nodes {
        let Some(list) = node.as_list() else { continue };
        match list.first().and_then(SExpr::as_atom) {
            Some("version") => continue,
            Some("rule") => {}
            _ => {
                ledger
                    .unsupported
                    .push(format!("custom rules entry {}", super::encode(node)));
                continue;
            }
        }
        let name = list
            .get(1)
            .and_then(SExpr::as_atom)
            .unwrap_or("?")
            .to_string();
        let reject = |why: &str, ledger: &mut Ledger| {
            ledger.unsupported.push(format!("rule '{name}': {why}"));
        };
        let text_of = |head: &str| {
            super::find_child(list, head)
                .and_then(|n| n.get(1))
                .and_then(SExpr::as_atom)
        };
        let unconditional = super::find_child(list, "condition").is_none();
        let dnf = if unconditional {
            vec![vec![]]
        } else if let Some(terms) = text_of("condition").and_then(condition) {
            terms
        } else {
            reject(
                "condition outside the supported A/B Type, Via_Type, Pad_Type tests",
                ledger,
            );
            continue;
        };
        if list[2..].iter().filter_map(SExpr::as_list).any(|n| {
            !matches!(
                n.first().and_then(SExpr::as_atom),
                Some("condition" | "constraint")
            )
        }) {
            reject(
                "layer, severity or other qualifiers are not supported",
                ledger,
            );
            continue;
        }
        let mut via_rule = ViaSizeRule {
            name: name.clone(),
            ..Default::default()
        };
        let mut via_rule_used = false;
        for constraint in list
            .iter()
            .filter_map(SExpr::as_list)
            .filter(|n| n.first().and_then(SExpr::as_atom) == Some("constraint"))
        {
            let kind = constraint.get(1).and_then(SExpr::as_atom).unwrap_or("");
            let bound = |head: &str| {
                super::find_child(constraint, head)
                    .and_then(|n| n.get(1))
                    .and_then(SExpr::as_atom)
                    .and_then(length)
            };
            let (min, max) = (bound("min"), bound("max"));
            match kind {
                "track_width"
                    if unconditional
                        && width_constraints == 1
                        && constraint.len() == 3
                        && super::find_child(constraint, "min")
                            .is_some_and(|args| args.len() == 2) =>
                {
                    let Some(value) = min.filter(|v| *v > 0.0 && *v >= source_min_width) else {
                        reject(
                            "invalid track width or minimum below the board floor",
                            ledger,
                        );
                        continue;
                    };
                    rules.min_track_width = value;
                    rules.default_track_width = rules.default_track_width.max(value);
                    ledger.applied.insert(
                        format!("dru:{name}:track_width"),
                        json!({"min_mm": value / MM, "applies_to": "all tracks"}),
                    );
                }
                "hole_size" | "via_diameter" | "annular_width" if via_selection(&dnf).is_some() => {
                    let kinds = via_selection(&dnf).unwrap();
                    via_rule.via_kinds = kinds.clone();
                    match (kind, min, max) {
                        ("hole_size", min, max) if min.is_some() || max.is_some() => {
                            if min
                                .is_some_and(|m| m < setup_minimum(&kinds, |r| r.min_drill, rules))
                            {
                                reject("hole_size min below the board-setup minimum (precedence not reproduced)", ledger);
                                continue;
                            }
                            via_rule.min_drill = min;
                            via_rule.max_drill = max;
                        }
                        ("via_diameter", Some(min), None) => {
                            if min < setup_minimum(&kinds, |r| r.min_diameter, rules) {
                                reject("via_diameter min below the board-setup minimum (precedence not reproduced)", ledger);
                                continue;
                            }
                            via_rule.min_diameter = Some(min);
                        }
                        ("annular_width", Some(min), None) => {
                            if min < setup_minimum(&kinds, |r| r.min_annular_width, rules) {
                                reject("annular_width min below the board-setup minimum (precedence not reproduced)", ledger);
                                continue;
                            }
                            via_rule.min_annular_width = Some(min);
                        }
                        _ => {
                            reject(
                                &format!("{kind} needs a min (and only hole_size may set a max)"),
                                ledger,
                            );
                            continue;
                        }
                    }
                    via_rule_used = true;
                    ledger.applied.insert(format!("dru:{name}:{kind}"), json!({"min_mm": min.map(|v| v / MM), "max_mm": max.map(|v| v / MM), "via_kinds": kinds}));
                }
                "annular_width" if is_pth_pad(&dnf) && min.is_some() && max.is_none() => {
                    rules.min_pth_annular_width = min;
                    ledger.applied.insert(format!("dru:{name}:annular_width"), json!({"min_mm": min.map(|v| v / MM), "applies_to": "plated component holes"}));
                }
                "clearance" if is_via_to_track(&dnf) && min.is_some() && max.is_none() => {
                    let value = min.unwrap().max(rules.min_clearance);
                    rules.min_via_track_clearance = value;
                    ledger
                        .applied
                        .insert("dru:min_via_track_clearance".into(), json!(value));
                    ledger.applied.insert(format!("dru:{name}:clearance"), json!({"min_mm": value / MM, "applies_to": "via land to different-net track"}));
                }
                _ => reject(
                    &format!("constraint {kind} with this condition has no AIR-eda equivalent"),
                    ledger,
                ),
            }
        }
        if via_rule_used {
            rules.via_size_rules.push(via_rule);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions_expand_to_or_of_and_terms() {
        let dnf =
            condition("A.Type == 'Via' && (A.Via_Type == 'Through' || A.Via_Type == 'Buried')")
                .unwrap();
        assert_eq!(dnf.len(), 2);
        assert_eq!(
            via_selection(&dnf),
            Some(vec![ViaKind::Through, ViaKind::Buried])
        );
        assert_eq!(
            via_selection(&condition("A.Type == 'Via'").unwrap()),
            Some(vec![])
        );
        assert!(is_via_to_track(
            &condition("A.Type == 'Via' && (B.Type == 'Track' || B.Type == 'Arc')").unwrap()
        ));
        assert!(!is_via_to_track(
            &condition("A.Type == 'Via' && A.Via_Type == 'Micro' && B.Type == 'Track'").unwrap()
        ));
        assert!(condition("A.NetClass == 'USB' && A.isPlated()").is_none());
        assert!(condition("A.Type != 'Via'").is_none());
        assert_eq!(length("0.1524mm"), Some(1.524));
        assert!((length("6mil").unwrap() - 1.524).abs() < 1e-9);
    }
}
