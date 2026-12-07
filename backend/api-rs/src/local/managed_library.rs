//! Manage converted library records in the single-user edition.
use super::{failure, Pack};
use crate::{
    routes::{components, ApiError},
    AppState,
};
use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, message.into())
}
fn read(path: &Path) -> Result<Option<Value>, ApiError> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(failure),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(failure(e)),
    }
}
fn write(path: &Path, value: &impl Serialize) -> Result<(), ApiError> {
    components::atomic_write(path, &serde_json::to_vec(value).map_err(failure)?).map_err(failure)
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Footprint,
    Symbol,
}
impl Kind {
    fn directory(self) -> &'static str {
        match self {
            Self::Symbol => "components",
            Self::Footprint => "footprints",
        }
    }
    fn id(self, v: &Value) -> Option<&str> {
        match self {
            Self::Symbol => v["id"].as_str(),
            Self::Footprint => v["ref"].as_str().or(v["name"].as_str()),
        }
    }
    fn path(self, root: &Path, id: &str) -> Result<PathBuf, ApiError> {
        let slug = match self {
            Self::Symbol if components::valid_component_id(id) => id.to_owned(),
            Self::Footprint
                if !id.is_empty()
                    && id.len() <= 400
                    && !id.contains(['/', '\\'])
                    && !id.chars().any(char::is_control) =>
            {
                components::footprint_file_slug(id)
            }
            _ => return Err(invalid("部品の識別子が無効です")),
        };
        if slug.is_empty() || slug.len() > 245 || matches!(slug.as_str(), "index" | "manifest") {
            return Err(invalid("使用できないファイル名です"));
        }
        Ok(root.join(self.directory()).join(format!("{slug}.json")))
    }
}
fn family(id: &str) -> Option<&str> {
    id.split_once(':').map(|p| p.0).filter(|x| !x.is_empty())
}
fn ledger(root: &Path) -> Result<BTreeMap<String, String>, ApiError> {
    read(&root.join("library-origins.json"))?
        .map(serde_json::from_value)
        .transpose()
        .map_err(failure)
        .map(Option::unwrap_or_default)
}
fn key(kind: Kind, id: &str) -> String {
    format!("{}/{id}", kind.directory())
}
pub(super) async fn catalog(State(state): State<AppState>) -> Result<Json<Vec<Value>>, ApiError> {
    let _guard = state.library_write.lock().await;
    let root = &state.paths.root;
    let origins = ledger(root)?;
    let starter: Pack =
        serde_json::from_str(include_str!("kicad/starter.json")).map_err(failure)?;
    let mut rows = Vec::new();
    let mut add = |kind: Kind, record: &Value| {
        let Some(id) = kind.id(record) else { return };
        if record.get("hidden_from_search").is_some() {
            return;
        }
        let name = record["name"].as_str().unwrap_or(id);
        let base = match kind {
            Kind::Symbol => &starter.components,
            Kind::Footprint => &starter.footprints,
        };
        let starter = base
            .iter()
            .any(|r| kind.id(r) == Some(id) && r["attribution"] == record["attribution"]);
        let origin = origins
            .get(&key(kind, id))
            .map(String::as_str)
            .unwrap_or_else(|| {
                if starter {
                    "同梱"
                } else if record["distribution"]["repository"] == "bolitecenv/air-eda-libraries" {
                    "air-eda-libraries"
                } else if record["attribution"]["source"].as_str()
                    == Some("KiCad Library team and contributors")
                {
                    "KiCad公式"
                } else if record["air_eda_created_locally"] == true
                    || record["symbol"]["source"].as_str() == Some("user")
                {
                    "自作"
                } else {
                    "出典未登録"
                }
            });
        let group = if starter {
            "基本部品"
        } else {
            family(if kind == Kind::Footprint { id } else { name })
                .or(record["category"].as_str())
                .unwrap_or("未分類")
        };
        rows.push(json!({"kind":kind,"id":id,"name":name,"family":group,"origin":origin,"footprint":record["footprint"]["name"]}));
    };
    for entry in fs::read_dir(root.join("components")).map_err(failure)? {
        let path = entry.map_err(failure)?.path();
        if path.extension().and_then(|v| v.to_str()) == Some("json")
            && path
                .file_stem()
                .and_then(|v| v.to_str())
                .is_some_and(components::valid_component_id)
        {
            if let Some(record) = read(&path)? {
                add(Kind::Symbol, &record)
            }
        }
    }
    for record in state.footprint_geometry.read().await.values() {
        add(Kind::Footprint, record)
    }
    Ok(Json(rows))
}
#[derive(Deserialize, Serialize)]
pub(super) struct Item {
    kind: Kind,
    id: String,
    record: Value,
}
#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Source {
    Server,
    Project,
}
#[derive(Deserialize, Serialize)]
pub(super) struct Transfer {
    source: Source,
    items: Vec<Item>,
    expected: Option<String>,
}

// JavaScript serializes a whole-valued 1.0 as 1. Keep identical geometry out of a diff.
fn normalize_numbers(v: &mut Value) {
    match v {
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap();
            if f.fract() == 0. && f.abs() <= 9_007_199_254_740_991. {
                *v = json!(f as i64);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(normalize_numbers),
        Value::Object(o) => o.values_mut().for_each(normalize_numbers),
        _ => {}
    }
}
fn digest(record: &Option<Value>) -> Result<String, ApiError> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(record).map_err(failure)?)
    ))
}

fn inspect(root: &Path, t: &Transfer) -> Result<(Vec<Value>, String), ApiError> {
    if t.items.is_empty() {
        return Err(invalid("追加する項目がありません"));
    }
    let mut rows = Vec::new();
    let mut paths = BTreeSet::new();
    let mut fps = BTreeSet::new();
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&t.source).map_err(failure)?);
    for item in &t.items {
        let Item { kind, id, record } = item;
        let path = kind.path(root, id)?;
        if kind.id(record) != Some(id.as_str()) || !paths.insert(path.clone()) {
            return Err(invalid("識別子またはファイル名が重複しています"));
        }
        match kind {
            Kind::Footprint => {
                if record["units"] != "canvas"
                    || crate::ComponentFootprint::from_record(id, record).is_none()
                {
                    return Err(invalid(format!("フットプリント形状が無効です: {id}")));
                }
                fps.insert(id.as_str());
            }
            Kind::Symbol => {
                if !record["symbol"].is_object() || !record["name"].is_string() {
                    return Err(invalid(format!("シンボル定義が無効です: {id}")));
                }
            }
        }
        let before = read(&path)?;
        if before
            .as_ref()
            .is_some_and(|v| kind.id(v) != Some(id.as_str()))
        {
            return Err(invalid(format!("保存先が別の部品に使われています: {id}")));
        }
        let previous_hash = digest(&before)?;
        let mut before = before;
        if let Some(v) = before.as_mut() {
            normalize_numbers(v);
        }
        let mut normalized = record.clone();
        normalize_numbers(&mut normalized);
        let status = match before.as_ref() {
            None => "new",
            Some(old) if old == &normalized => "same",
            Some(_) => "changed",
        };
        let fields: BTreeSet<_> = before
            .iter()
            .chain(std::iter::once(record))
            .filter_map(|v| v.as_object())
            .flat_map(|o| o.keys())
            .filter(|k| {
                before.as_ref().and_then(|v| v.get(k.as_str())) != normalized.get(k.as_str())
            })
            .collect();
        hash.update(serde_json::to_vec(&(kind, id, &previous_hash, record)).map_err(failure)?);
        rows.push(
            json!({"kind":kind,"id":id,"status":status,"fields":fields,"previous":previous_hash}),
        );
    }
    for i in &t.items {
        if let Some(id) = i.record["footprint"]["name"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            if !fps.contains(id)
                && read(&Kind::Footprint.path(root, id)?)?
                    .as_ref()
                    .and_then(|v| Kind::Footprint.id(v))
                    != Some(id)
            {
                return Err(invalid(format!("対応フットプリントがありません: {id}")));
            }
        }
    }
    Ok((rows, format!("{:x}", hash.finalize())))
}
// The journal contains the exact confirmed changes. Replaying writes is idempotent.
#[derive(Serialize, Deserialize)]
struct Journal {
    transfer: Transfer,
    previous: BTreeMap<String, String>,
}

async fn finish(state: &AppState, journal: &Journal) -> Result<(), ApiError> {
    let root = &state.paths.root;
    let mut origins = ledger(root)?;
    let t = &journal.transfer;
    for item in &t.items {
        let path = item.kind.path(root, &item.id)?;
        let stored = read(&path)?;
        if stored.as_ref() != Some(&item.record) {
            if journal.previous.get(&key(item.kind, &item.id)) != Some(&digest(&stored)?) {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    format!("取り込み中に {} が編集されました。", item.id),
                ));
            }
            write(&path, &item.record)?;
        }
        if item.kind == Kind::Footprint {
            components::refresh_footprint_in_memory(state, &item.id, Some(&item.record)).await;
        }
        origins.insert(
            key(item.kind, &item.id),
            match t.source {
                Source::Server => "AIR-edaサーバー",
                Source::Project => "プロジェクト",
            }
            .into(),
        );
    }
    components::rewrite_footprint_index(&root.join("footprints"))?;
    components::rewrite_index(&root.join("components"))?;
    write(&root.join("library-origins.json"), &origins)?;
    fs::remove_file(root.join("library-transfer.pending")).map_err(failure)
}
pub(super) async fn recover(state: &AppState) -> Result<(), ApiError> {
    if let Some(v) = read(&state.paths.root.join("library-transfer.pending"))? {
        finish(state, &serde_json::from_value(v).map_err(failure)?).await?;
    }
    Ok(())
}
pub(super) async fn transfer(
    State(state): State<AppState>,
    Json(mut t): Json<Transfer>,
) -> Result<Json<Value>, ApiError> {
    let _guard = state.library_write.lock().await;
    recover(&state).await?;
    let (rows, revision) = inspect(&state.paths.root, &t)?;
    if let Some(expected) = &t.expected {
        if expected != &revision {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "このPCのライブラリーが変更されました。差分を再確認してください。",
            ));
        }
        let mut decisions = rows.iter();
        t.items
            .retain(|_| decisions.next().unwrap()["status"] != "same");
        if !t.items.is_empty() {
            t.items.sort_by_key(|item| item.kind); // Install referenced footprints before symbols.
            let previous = rows
                .iter()
                .filter(|r| r["status"] != "same")
                .map(|r| {
                    let kind = if r["kind"] == "symbol" {
                        Kind::Symbol
                    } else {
                        Kind::Footprint
                    };
                    (
                        key(kind, r["id"].as_str().unwrap()),
                        r["previous"].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            let journal = Journal {
                transfer: t,
                previous,
            };
            write(&state.paths.root.join("library-transfer.pending"), &journal)?;
            finish(&state, &journal).await?;
        }
    }
    Ok(Json(json!({"items":rows,"revision":revision})))
}

pub(super) async fn official(Json(record): Json<Value>) -> Json<Option<Value>> {
    Json(
        Kind::Footprint
            .id(&record)
            .and_then(|id| crate::design_routes::official_3d::reference(id, &record)),
    )
}
