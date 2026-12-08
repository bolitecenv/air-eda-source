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

fn board_field(b: &core_rs::Board, field: &str) -> serde_json::Result<Value> {
    match field {
        "parts" => serde_json::to_value(&b.parts),
        "traces" => serde_json::to_value(&b.traces),
        "vias" => serde_json::to_value(&b.vias),
        "zones" => serde_json::to_value(&b.zones),
        "net_settings" => serde_json::to_value(&b.net_settings),
        "texts" => serde_json::to_value(&b.texts),
        _ => unreachable!(),
    }
}

#[derive(Clone, PartialEq, Eq)]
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
            let rows = board_field(b, field);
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

// Preserve the same sorted JSON as the version/history writer while avoiding
// conversion of thousands of unchanged records into serde_json::Values. Each
// digest is computed from server-owned data, including fields of older boards.
type RawFields = std::collections::BTreeMap<String, Box<serde_json::value::RawValue>>;

pub(crate) struct Encoding {
    snapshot: Snapshot,
    canonical_hash: String,
    root: RawFields,
    board: RawFields,
}

pub(crate) struct EncodedBoard {
    pub(crate) raw: String,
    pub(crate) storage: String,
    pub(crate) unchanged_summary_from: Option<String>,
}

impl Snapshot {
    pub(super) fn cached(&self, cache: &Option<Encoding>) -> bool {
        cache.as_ref().is_some_and(|e| e.snapshot == *self)
    }

    pub(super) fn encode(&self, project: &Project, cache: &mut Option<Encoding>) -> EncodedBoard {
        use serde_json::value::to_raw_value;
        if cache.as_ref().is_none_or(|e| e.snapshot.base != self.base) {
            let mut value = serde_json::to_value(project).expect("serializable project");
            crate::project_versions::strip_legacy_projection(&mut value);
            let root = value.as_object_mut().expect("project object");
            let mut board = root.remove("board").expect("project board");
            let encode_fields = |object: &serde_json::Map<String, Value>| {
                object
                    .iter()
                    .map(|(key, value)| {
                        (
                            key.clone(),
                            to_raw_value(value).expect("serializable field"),
                        )
                    })
                    .collect()
            };
            *cache = Some(Encoding {
                snapshot: self.clone(),
                canonical_hash: String::new(),
                root: encode_fields(root),
                board: encode_fields(board.as_object_mut().expect("board object")),
            });
        }
        let encoding = cache.as_mut().unwrap();
        for (index, field) in FIELDS.iter().enumerate() {
            if self.fields[index] == encoding.snapshot.fields[index] {
                continue;
            }
            let b = &project.board;
            if *field == "texts" && b.texts.is_empty() {
                // Board::texts omits an empty list in durable JSON.
                encoding.board.remove("texts");
                continue;
            }
            let value = board_field(b, field).expect("serializable board field");
            encoding
                .board
                .insert((*field).to_string(), to_raw_value(&value).unwrap());
        }
        // History indexes parts, traces, vias, zones, outlines and schematic modules.
        // The base digest also covers outlines and modules.
        let same_targets = !encoding.canonical_hash.is_empty()
            && self.fields[..4] == encoding.snapshot.fields[..4];
        let unchanged_summary_from = same_targets.then(|| encoding.canonical_hash.clone());
        encoding.snapshot = self.clone();
        // Build both byte streams together. The recovery hash covers canonical
        // JSON. On disk reserve room around each independently editable collection
        // so small changes dirty only its own SQLite overflow pages.
        let mut raw = String::from("{");
        let mut storage = String::from("{");
        let large = encoding
            .board
            .values()
            .map(|v| v.get().len())
            .sum::<usize>()
            >= 64 * 1024;
        let mut root_keys: std::collections::BTreeSet<_> =
            encoding.root.keys().map(String::as_str).collect();
        root_keys.insert("board");
        for (index, key) in root_keys.into_iter().enumerate() {
            let key_json = serde_json::to_string(key).unwrap();
            for out in [&mut raw, &mut storage] {
                if index != 0 {
                    out.push(',');
                }
                out.push_str(&key_json);
                out.push(':');
            }
            if key != "board" {
                let fragment = encoding.root[key].get();
                raw.push_str(fragment);
                storage.push_str(fragment);
                continue;
            }
            let mut keys: std::collections::BTreeSet<_> =
                encoding.board.keys().map(String::as_str).collect();
            keys.extend(FIELDS);
            raw.push('{');
            storage.push('{');
            let mut first = true;
            for field in keys {
                if let Some(value) = encoding.board.get(field) {
                    let label = serde_json::to_string(field).unwrap();
                    for out in [&mut raw, &mut storage] {
                        if !first {
                            out.push(',');
                        }
                        out.push_str(&label);
                        out.push(':');
                        out.push_str(value.get());
                    }
                    first = false;
                }
                if large && FIELDS.contains(&field) {
                    storage.push('\n');
                    let gap = (32768 - (storage.len() + 1) % 32768) % 32768;
                    storage.extend(std::iter::repeat_n(' ', gap));
                    storage.push('\n');
                }
            }
            raw.push('}');
            storage.push('}');
        }
        raw.push('}');
        storage.push('}');
        encoding.canonical_hash = crate::project_archive::hash(raw.as_bytes());
        EncodedBoard {
            raw,
            storage,
            unchanged_summary_from,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_encoding_matches_history_through_collection_and_context_changes() {
        let mut project = Project::new("encoding");
        project.board.footprints.push("基板".repeat(30000));
        let mut cache = None;
        let mut check = |project: &mut Project| {
            let mut value = serde_json::to_value(&*project).unwrap();
            crate::project_versions::strip_legacy_projection(&mut value);
            let EncodedBoard {
                raw,
                storage: padded,
                ..
            } = Snapshot::new(project).encode(project, &mut cache);
            assert_eq!(raw, serde_json::to_string(&value).unwrap());
            assert_eq!(serde_json::from_str::<Value>(&padded).unwrap(), value);
            padded.len()
        };
        let base_size = check(&mut project);
        project.board.vias.push(
            serde_json::from_value(serde_json::json!({
                "id": "追加", "x": 1, "y": 1, "drill": 3, "diameter": 6
            }))
            .unwrap(),
        );
        assert_eq!(check(&mut project), base_size);
        project.board.vias.clear();
        project.name.push_str("別の名前");
        check(&mut project);
    }
    #[test]
    fn reads_require_matching_project_and_preserve_omitted_collections() {
        let mut project = Project::new("snapshot");
        let mut headers = HeaderMap::new();
        let before = Snapshot::new(&mut project);
        assert!(before.fields_since(&project, &headers).is_none());
        headers.insert(HEADER, before.tag().parse().unwrap());
        let via = serde_json::json!({"id":"v","x":0,"y":0,"drill":3,"diameter":6});
        project
            .board
            .vias
            .push(serde_json::from_value(via).unwrap());
        let board = serde_json::to_value(&project.board).unwrap();
        let after = Snapshot::new(&mut project);
        let changed = after.fields_since(&project, &headers).unwrap();
        assert_eq!(changed.len(), 1);
        assert_eq!(changed["vias"], board["vias"]);
        assert_eq!(serde_json::to_value(&project.board).unwrap(), board);
        headers.insert(HEADER, after.tag().parse().unwrap());
        assert!(after.fields_since(&project, &headers).unwrap().is_empty());
        project.board.vias.clear();
        let deleted = Snapshot::new(&mut project);
        assert_eq!(
            deleted.fields_since(&project, &headers).unwrap()["vias"],
            serde_json::json!([])
        );
        project.name.push('x');
        assert!(Snapshot::new(&mut project)
            .fields_since(&project, &headers)
            .is_none());
    }
}
