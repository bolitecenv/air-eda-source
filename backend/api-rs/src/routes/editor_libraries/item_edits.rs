//! Coordinate-based batch edits for clients without a DOM viewport.
use super::*;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum ItemEdit {
    Add { item: Value },
    Set { id: String, patch: Value },
    Move { id: String, dx: f64, dy: f64 },
    Rotate { id: String },
    Delete { id: String },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemEdits {
    base_revision: u64,
    changes: Vec<ItemEdit>,
    #[serde(default)]
    commit: bool,
}
fn invalid(msg: &str) -> ApiError {
    error(StatusCode::UNPROCESSABLE_ENTITY, msg.to_string())
}

fn apply_items(doc: &mut EditorDocument, edits: Vec<ItemEdit>) -> Result<(), ApiError> {
    if edits.is_empty() || edits.len() > 256 {
        return Err(invalid("Expected 1–256 operations"));
    }
    for edit in edits {
        let id = match &edit {
            ItemEdit::Add { .. } => None,
            ItemEdit::Move { id, .. }
            | ItemEdit::Rotate { id }
            | ItemEdit::Delete { id }
            | ItemEdit::Set { id, .. } => Some(id.as_str()),
        };
        if let Some(id) = id {
            if id.is_empty() || doc.items.iter().filter(|v| item_id(v) == Some(id)).count() != 1 {
                return Err(invalid("Unknown or ambiguous library item ID"));
            }
        }
        match edit {
            ItemEdit::Add { item } => {
                if doc.items.len() >= MAX_ITEMS {
                    return Err(invalid("Too many library items"));
                }
                let shape = item_kind(&item).ok_or_else(|| invalid("Missing item kind"))?;
                let footprint = doc.kind == "footprints";
                if (footprint && !matches!(shape, "pad" | "rect" | "line" | "circle" | "polyline"))
                    || (!footprint && shape == "pad")
                {
                    return Err(invalid("Unsupported primitive in this library"));
                }
                let (kx, ky) = if shape == "line" {
                    ("x1", "y1")
                } else {
                    ("x", "y")
                };
                let (x, y) = if matches!(shape, "arc" | "polyline") {
                    (0., 0.)
                } else {
                    (
                        number(&item, kx).ok_or_else(|| invalid("Missing x coordinate"))?,
                        number(&item, ky).ok_or_else(|| invalid("Missing y coordinate"))?,
                    )
                };
                let mut obj = make_item(doc, item, x, y)?;
                if footprint {
                    if item_kind(&obj) == Some("line") {
                        obj = json!({"kind":"polyline","id":obj["id"],"points":[[obj["x1"],obj["y1"]],[obj["x2"],obj["y2"]]],
 "width":obj.get("stroke_width").or_else(||obj.get("width")).cloned().unwrap_or(json!(SILK_WIDTH)),
 "side":obj.get("side").cloned().unwrap_or(json!("front"))});
                    }
                    obj = as_silk(obj, doc);
                }
                doc.items.push(obj);
            }
            ItemEdit::Move { id, dx, dy } => {
                if !finite(dx) || !finite(dy) {
                    return Err(invalid("Invalid delta"));
                }
                let item = doc
                    .items
                    .iter_mut()
                    .find(|v| item_id(v) == Some(id.as_str()))
                    .ok_or_else(|| invalid("Unknown item"))?;
                move_item(item, dx, dy);
            }
            other => {
                let args = match other {
                    ItemEdit::Set { id, patch } => {
                        if patch.get("interaction").is_some() {
                            return Err(invalid("Use item properties only"));
                        }
                        json!({"action":"set","ids":[id],"patch":patch})
                    }
                    ItemEdit::Rotate { id } => json!({"action":"rotate","ids":[id]}),
                    ItemEdit::Delete { id } => json!({"action":"delete","ids":[id]}),
                    _ => unreachable!(),
                };
                let cmd =
                    serde_json::from_value(args).map_err(|_| invalid("Invalid library edit"))?;
                apply_command(doc, cmd)?;
            }
        }
    }
    Ok(())
}

pub async fn edit_library_items(
    Path((project_id, kind, id)): Path<(String, String, String)>,
    State(state): State<AppState>,
    Json(req): Json<ItemEdits>,
) -> impl IntoResponse {
    if !valid_segment(&project_id) {
        return invalid("Invalid project ID").into_response();
    }
    let mut doc = match load(&state, &kind, &id) {
        Ok(d) => d,
        Err(e) => return e.into_response(),
    };
    if doc.revision != req.base_revision {
        return error(StatusCode::CONFLICT, "Library revision changed").into_response();
    }
    if let Err(e) = apply_items(&mut doc, req.changes) {
        return e.into_response();
    }
    doc = finalize(doc);
    if !req.commit {
        return Json(doc).into_response();
    }
    save_editor_document(
        Path((project_id, kind, id)),
        State(state),
        Json(SaveEditorDocument {
            name: None,
            items: doc.items,
            base_revision: req.base_revision,
        }),
    )
    .await
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn edits(value: Value) -> Vec<ItemEdit> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn pin_properties_and_geometry_are_applied_in_order() {
        let mut d = super::super::tests::doc("symbols", vec![]);
        let changes = edits(json!([
             {"action":"add","item":{"kind":"pin","x":0,"y":0,"number":"1","name":"A"}},
             {"action":"move","id":"pin-1","dx":2.54,"dy":-1.27},
             {"action":"rotate","id":"pin-1"},
             {"action":"set","id":"pin-1","patch":{"name":"B"}}
        ]));
        assert!(apply_items(&mut d, changes).is_ok());
        assert_eq!(d.items[0]["x"], 2.54);
        assert_eq!(d.items[0]["name"], "B");
        assert_ne!(d.items[0]["angle"], 0.0);
        assert!(apply_items(&mut d, edits(json!([{"action":"delete","id":"missing"}]))).is_err());
        assert!(apply_items(&mut d, edits(json!([{"action":"delete","id":"pin-1"}]))).is_ok());
        assert!(d.items.is_empty());
    }

    #[test]
    fn silk_primitives_survive_footprint_storage_as_polylines() {
        let mut d = super::super::tests::doc("footprints", vec![]);
        assert!(apply_items(
            &mut d,
            edits(json!([
                {"action":"add","item":{"kind":"line","x1":0,"y1":1,"x2":3,"y2":4,"side":"back"}},
                {"action":"add","item":{"kind":"rect","x":2,"y":3,"width":5,"height":6}},
                {"action":"add","item":{"kind":"circle","x":2,"y":3,"radius":3}}
            ]))
        )
        .is_ok());
        assert_eq!(d.items[0]["side"], "back");
        assert!(d.items.iter().all(|i| i["kind"] == "polyline"));
        assert_eq!(d.items[1]["points"].as_array().unwrap().len(), 5);
        assert!(apply_items(
            &mut d,
            edits(json!([{"action":"add","item":{"kind":"pin","x":3,"y":2}}]))
        )
        .is_err());
    }
}
