//! Conditional project reads. Arrays keep their original row order. A change
//! outside the tracked board collections always requires a full project.
use axum::{
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::Project;
use serde::Serialize;
use serde_json::{Map, Value};

const HEADER: &str = "x-air-pcb-context";
const FIELDS: [&str; 6] = ["parts", "traces", "vias", "zones", "net_settings", "texts"];

fn fingerprint(value: &impl Serialize) -> String {
    crate::project_archive::hash(&serde_json::to_vec(value).expect("serializable project field"))
}

pub(super) struct Snapshot {
    base: String,
    fields: [String; 6],
}

impl Snapshot {
    pub(super) fn new(project: &mut Project) -> Self {
        // Take ownership of the vectors just while hashing the rest of the project.
        // No cloning of copper and no hand-maintained list of non-editor fields.
        let b = &mut project.board;
        let arrays = (
            std::mem::take(&mut b.parts),
            std::mem::take(&mut b.traces),
            std::mem::take(&mut b.vias),
            std::mem::take(&mut b.zones),
            std::mem::take(&mut b.net_settings),
            std::mem::take(&mut b.texts),
        );
        let base = serde_json::to_vec(&*project);
        let b = &mut project.board;
        (b.parts, b.traces, b.vias, b.zones, b.net_settings, b.texts) = arrays;
        let base = crate::project_archive::hash(&base.expect("serializable project"));
        let fields = [
            fingerprint(&b.parts),
            fingerprint(&b.traces),
            fingerprint(&b.vias),
            fingerprint(&b.zones),
            fingerprint(&b.net_settings),
            fingerprint(&b.texts),
        ];
        Self { base, fields }
    }
    pub(super) fn tag(&self) -> String {
        format!("{}.{}", self.base, self.fields.join("."))
    }
    pub(super) fn fields_since(
        &self,
        project: &Project,
        headers: &HeaderMap,
    ) -> Option<Map<String, Value>> {
        let mut known = headers.get(HEADER)?.to_str().ok()?.split('.');
        if known.next()? != self.base {
            return None;
        }
        let b = &project.board;
        let mut changed = Map::new();
        for (field, hash) in FIELDS.iter().zip(&self.fields) {
            if known.next()? == hash {
                continue;
            }
            let rows = match *field {
                "parts" => serde_json::to_value(&b.parts),
                "traces" => serde_json::to_value(&b.traces),
                "vias" => serde_json::to_value(&b.vias),
                "zones" => serde_json::to_value(&b.zones),
                "net_settings" => serde_json::to_value(&b.net_settings),
                "texts" => serde_json::to_value(&b.texts),
                _ => unreachable!(),
            };
            changed.insert((*field).to_string(), rows.ok()?);
        }
        if known.next().is_some() {
            return None;
        }
        Some(changed)
    }
    fn response_headers(&self) -> [(&'static str, String); 3] {
        [
            (HEADER, self.tag()),
            ("cache-control", "private, no-store".into()),
            ("vary", HEADER.into()),
        ]
    }
    pub(super) fn partial(&self, fields: Map<String, Value>) -> Response {
        (
            self.response_headers(),
            Json(serde_json::json!({"board_fields":fields})),
        )
            .into_response()
    }
    pub(super) fn full(&self, project: &Project) -> Response {
        (self.response_headers(), Json(project)).into_response()
    }
}
