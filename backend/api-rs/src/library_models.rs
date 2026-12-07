//! Catalog metadata only. STEP bytes are requested separately for a preview.
use crate::{auth::State, AppState};
use axum::Json;
use serde_json::{json, Value};

pub(super) async fn list(State(state): State<AppState>) -> Json<Vec<Value>> {
    let mut rows = Vec::new();
    for (footprint, record) in state.footprint_geometry.read().await.iter() {
        if let Some(pin) = super::official_3d::reference(footprint, record) {
            rows.push(json!({"footprint":footprint, "path":pin["path"], "pin":pin,
                "origin":"KiCad公式", "license":"CC BY-SA 4.0 + KiCad design exception",
                "attribution":"KiCad Library team and contributors"}));
        } else if let Some(path) = record["model_3d"]["source_path"].as_str() {
            rows.push(json!({"footprint":footprint, "path":path, "origin":"モデル参照"}));
        }
    }
    if let Some(pack) = &state.model_assets {
        rows.extend(pack.catalog());
    }
    for record in state.footprint_models.all() {
        if let Some(asset) = record["model"]["model_id"].as_str() {
            rows.push(json!({"footprint":record["footprint_name"], "asset":asset,
                "path":format!("{}.step", record["footprint_name"].as_str().unwrap_or(asset)),
                "origin":"共有モデル", "license":record["license"],
                "attribution":record["source"]["attribution"]}));
        }
    }
    Json(rows)
}
