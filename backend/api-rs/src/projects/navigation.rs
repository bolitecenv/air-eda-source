//! The electrical hierarchy is authoritative. Folders are an ordered view over
//! module IDs. A saved navigation change must never run schematic migration.
use super::*;
use core_rs::model::{SheetFolder, SheetNavigation};
use serde_json::{json, Value};
use std::cmp::Ordering;

fn modules(s: &Schematic) -> BTreeSet<String> {
    s.modules
        .keys()
        .filter(|k| **k != s.top_module_id)
        .cloned()
        .collect()
}

fn validate(nav: &SheetNavigation, s: &Schematic) -> Result<(), &'static str> {
    let mut names = BTreeSet::new();
    let mut remaining = modules(s);
    for f in &nav.folders {
        if f.name.is_empty()
            || f.name.trim() != f.name
            || f.name.chars().count() > 80
            || f.name.chars().any(char::is_control)
            || !names.insert(f.name.to_lowercase())
        {
            return Err("Use unique, non-empty folder names of up to 80 characters");
        }
    }
    for id in nav
        .folders
        .iter()
        .flat_map(|f| &f.module_ids)
        .chain(&nav.unfiled)
    {
        if !remaining.remove(id) {
            return Err("Unknown, repeated or top-level sheet ID");
        }
    }
    if !remaining.is_empty() {
        return Err("Include each non-root sheet exactly once");
    }
    Ok(())
}

fn order(a: &str, b: &str) -> Ordering {
    fn number(v: &str) -> u64 {
        v[..v.bytes().take_while(u8::is_ascii_digit).count()]
            .parse()
            .unwrap_or(u64::MAX)
    }
    number(a)
        .cmp(&number(b))
        .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
}

// Conservative suggestions. Unknown sheets remain visible for manual review.
fn category(name: &str) -> Option<usize> {
    let n = name.to_lowercase();
    for (i, words) in [
        (
            4,
            &[
                "reset",
                "clock",
                "boot",
                "crystal",
                "リセット",
                "クロック",
                "制御",
                "recovery",
            ][..],
        ),
        (
            3,
            &[
                "usb",
                "smarc",
                "wi-fi",
                "wifi",
                "wireless",
                "ethernet",
                "mipi",
                "hdmi",
                "connector",
                "bluetooth",
                "無線",
                "コネクタ",
            ],
        ),
        (
            2,
            &["ddr", "emmc", "flash", "memory", "sdram", "nand", "メモリ"],
        ),
        (
            0,
            &[
                "pmic",
                "pm41",
                "ldo",
                "power",
                "dc-dc",
                "buck",
                "boost",
                "charger",
                "regulator",
                "電源",
                "充電",
            ],
        ),
        (
            1,
            &[
                "soc",
                "qrb",
                "cpu",
                "processor",
                "mcu",
                "bypass",
                "decoupling",
                "マイコン",
                "プロセッサ",
                "バイパス",
            ],
        ),
    ] {
        if words.iter().any(|w| n.contains(w)) {
            return Some(i);
        }
    }
    None
}

fn views(s: &Schematic) -> (SheetNavigation, SheetNavigation) {
    let mut saved = s.layout.sheet_navigation.clone();
    let mut remaining = modules(s);
    let mut ids: Vec<_> = remaining.iter().cloned().collect();
    ids.sort_by(|a, b| order(&s.modules[a].name, &s.modules[b].name));
    for f in &mut saved.folders {
        f.module_ids.retain(|id| remaining.remove(id));
    }
    saved.unfiled.retain(|id| remaining.remove(id));
    saved
        .unfiled
        .extend(ids.iter().filter(|id| remaining.contains(*id)).cloned());
    let mut suggested = SheetNavigation {
        folders: ["Power", "Processor", "Memory", "Interfaces", "Control"]
            .iter()
            .map(|name| SheetFolder {
                name: name.to_string(),
                module_ids: vec![],
            })
            .collect(),
        unfiled: vec![],
    };
    for id in ids {
        let m = &s.modules[&id];
        if let Some(i) = category(&m.name).or_else(|| category(&id)) {
            suggested.folders[i].module_ids.push(id)
        } else {
            suggested.unfiled.push(id)
        }
    }
    suggested.folders.retain(|f| !f.module_ids.is_empty());
    (saved, suggested)
}

fn summary(p: &Project) -> Value {
    let s = &p.schematic;
    let (navigation, suggestion) = views(s);
    let mut checks = BTreeMap::new();
    for (id, m) in &s.modules {
        if let Some(report) = run_module_hierarchy_validation(s, id) {
            let errors = report
                .issues
                .iter()
                .filter(|v| matches!(v.severity, ValidationSeverity::Error))
                .count();
            let warnings = report
                .issues
                .iter()
                .filter(|v| matches!(v.severity, ValidationSeverity::Warning))
                .count();
            let issues = report
                .issues
                .iter()
                .filter(|v| !matches!(v.severity, ValidationSeverity::Info))
                .take(10)
                .collect::<Vec<_>>();
            checks.insert(
                id,
                json!({
                    "name": m.name,
                    "errors": errors,
                    "warnings": warnings,
                    "issues": issues,
                }),
            );
        }
    }
    json!({
        "revision": crate::project_revision(p).to_string(),
        "top_module_id": s.top_module_id,
        "navigation": navigation,
        "suggestion": suggestion,
        "checks": checks,
    })
}

pub(crate) async fn get_navigation(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let Some(p) = state.projects.read().await.get(&id).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::task::spawn_blocking(move || summary(&p)).await {
        Ok(data) => Json(data).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Update {
    expected_revision: String,
    navigation: SheetNavigation,
}

pub(crate) async fn set_navigation(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<Update>,
) -> impl IntoResponse {
    let mut projects = state.projects.write().await;
    let Some(p) = projects.get_mut(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if request.expected_revision != crate::project_revision(p).to_string() {
        return (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: "Sheet list changed. Reload before reorganizing.".into(),
            }),
        )
            .into_response();
    }
    if let Err(error) = validate(&request.navigation, &p.schematic) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: error.into(),
            }),
        )
            .into_response();
    }
    if p.schematic.layout.sheet_navigation != request.navigation {
        let mut next = p.clone();
        let s = &mut next.schematic;
        let Some(top) = s.modules.get_mut(&s.top_module_id) else {
            return StatusCode::CONFLICT.into_response();
        };
        top.layout.sheet_navigation = request.navigation.clone();
        s.layout.sheet_navigation = request.navigation;
        if !state.store_project(&mut next) {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        let before = std::mem::replace(p, next);
        state
            .project_history
            .write()
            .await
            .entry(id)
            .or_default()
            .record(
                before,
                p.clone(),
                ChangeSet {
                    id: "sheet-navigation".into(),
                    author: "sheet-navigation".into(),
                    operations: vec![],
                    rationale: Some("Organize sheet navigator".into()),
                    created_at: String::new(),
                },
            );
        state.announce_revision(p);
    }
    let saved = p.clone();
    drop(projects);
    Json(summary(&saved)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Schematic {
        let mut s = Schematic::default();
        let top = s.modules[&s.top_module_id].clone();
        for (id, name) in [
            ("a", "10 Flash"),
            ("b", "2 DDR"),
            ("c", "制御"),
            ("d", "Untitled"),
        ] {
            let mut m = top.clone();
            m.id = id.into();
            m.name = name.into();
            s.modules.insert(id.into(), m);
        }
        s
    }
    #[test]
    fn suggestions_keep_unknowns_and_follow_numbers() {
        let s = fixture();
        let (base, nav) = views(&s);
        assert!(validate(&base, &s).is_ok());
        assert!(validate(&nav, &s).is_ok());
        assert_eq!(nav.folders[0].module_ids, ["b", "a"]);
        assert_eq!(nav.unfiled, ["d"]);
    }
    #[test]
    fn rejects_reserved_missing_and_duplicate_members() {
        let s = fixture();
        let (mut n, _) = views(&s);
        let last = n.unfiled.pop().unwrap();
        assert!(validate(&n, &s).is_err());
        n.unfiled.push(s.top_module_id.clone());
        assert!(validate(&n, &s).is_err());
        n.unfiled.pop();
        n.unfiled.push(last.clone());
        n.unfiled.push(last);
        assert!(validate(&n, &s).is_err());
    }
}

// Hover is read-only, including on legacy sheets whose editor endpoint would
// otherwise migrate wires. Resolve only the requested sheet.
pub(crate) async fn navigation_thumbnail(
    Path((id, module_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let result = tokio::task::spawn_blocking(move || {
        let p = synchronized_hierarchy_view(&project);
        let graphics = project_symbol_graphics(&state, &p);
        let sheet = build_module_sheet(&p, &module_id, &graphics)?;
        let hierarchy = build_module_hierarchy_sheet(&p, &module_id, &graphics, SCHEMATIC_WIDTH);
        let module = p.schematic.modules.get(&module_id)?;
        let geometry = crate::sheet::sheet_response_dto(&sheet, hierarchy);
        Some(json!({
            "components": module.layout.components,
            "symbols": geometry.symbols,
            "wires": geometry.wires,
            "hierarchy": geometry.hierarchy,
        }))
    })
    .await;
    match result {
        Ok(Some(data)) => Json(data).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
