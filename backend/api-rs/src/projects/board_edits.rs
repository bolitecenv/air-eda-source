//! Preconditions are per board object. Check every edit against the same locked
//! project before the normal board validation, history and persistence path.
use axum::http::StatusCode;
use core_rs::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit<T> {
    before: Option<T>,
    after: Option<T>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct BoardEdits {
    parts: Vec<Edit<BoardPart>>,
    traces: Vec<Edit<BoardTrace>>,
    vias: Vec<Edit<BoardVia>>,
    texts: Vec<Edit<BoardText>>,
    zones: Vec<Edit<BoardZone>>,
    net_settings: Vec<Edit<BoardNetSetting>>,
    layer_count: Option<Edit<usize>>,
}

type Failure = (StatusCode, String);

fn conflict(field: &str, key: &str) -> Failure {
    (
        StatusCode::CONFLICT,
        format!("Concurrent PCB edit: {field} {key}"),
    )
}

fn merge<T: Serialize>(
    field: &str,
    rows: &mut Vec<T>,
    edits: Vec<Edit<T>>,
    key: impl Fn(&T) -> &str,
) -> Result<(), Failure> {
    if edits.is_empty() {
        return Ok(());
    }
    let mut changes = HashMap::new();
    let mut additions = Vec::new();
    {
        let live: HashMap<_, _> = rows.iter().map(|r| (key(r), r)).collect();
        if live.len() != rows.len() {
            return Err(conflict(field, "(duplicate IDs)"));
        }
        let mut seen = HashSet::new();
        for edit in edits {
            let id = edit.before.as_ref().or(edit.after.as_ref()).map(&key);
            let Some(id) = id else {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    format!("Empty edit in {field}"),
                ));
            };
            if edit.after.as_ref().is_some_and(|r| key(r) != id) || !seen.insert(id.to_owned()) {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    format!("Invalid edit ID in {field}: {id}"),
                ));
            }
            // Compare typed, normalized records (including defaults on older boards).
            let encode = |row: Option<&T>| {
                serde_json::to_value(row)
                    .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))
            };
            let current = live.get(id).copied();
            let value = encode(current)?;
            if value == encode(edit.after.as_ref())? {
                continue;
            } // replay after a lost response
            if value != encode(edit.before.as_ref())? {
                return Err(conflict(field, id));
            }
            if current.is_none() {
                if let Some(row) = edit.after {
                    additions.push(row);
                }
            } else {
                changes.insert(id.to_owned(), edit.after);
            }
        }
    }
    rows.retain_mut(|row| match changes.remove(key(row)) {
        Some(Some(replacement)) => {
            *row = replacement;
            true
        }
        Some(None) => false,
        None => true,
    });
    rows.extend(additions);
    Ok(())
}

impl BoardEdits {
    // Lettering cannot affect an empty placement territory list. Reuse the
    // ordinary record preconditions and SetBoardTexts validation without
    // reconstructing and comparing every copper object.
    pub(super) fn lettering_operations(
        &mut self,
        live: &Board,
    ) -> Option<Result<Vec<ChangeSetOperation>, Failure>> {
        if !live.territories.is_empty()
            || !self.parts.is_empty()
            || !self.traces.is_empty()
            || !self.vias.is_empty()
            || !self.zones.is_empty()
            || !self.net_settings.is_empty()
            || self.layer_count.is_some()
        {
            return None;
        }
        let mut texts = live.texts.clone();
        Some(
            merge(
                "texts",
                &mut texts,
                std::mem::take(&mut self.texts),
                |row| &row.id,
            )
            .map(|()| {
                if texts == live.texts {
                    vec![]
                } else {
                    vec![ChangeSetOperation::SetBoardTexts { texts }]
                }
            }),
        )
    }

    pub(super) fn apply(self, live: &Board) -> Result<Board, Failure> {
        let mut board = live.clone();
        merge("parts", &mut board.parts, self.parts, |r| &r.id)?;
        merge("traces", &mut board.traces, self.traces, |r| &r.id)?;
        merge("vias", &mut board.vias, self.vias, |r| &r.id)?;
        merge("texts", &mut board.texts, self.texts, |r| &r.id)?;
        merge("zones", &mut board.zones, self.zones, |r| &r.id)?;
        merge(
            "net_settings",
            &mut board.net_settings,
            self.net_settings,
            |r| &r.net_name,
        )?;
        if let Some(edit) = self.layer_count {
            let (Some(before), Some(after)) = (edit.before, edit.after) else {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Missing layer count".into(),
                ));
            };
            if board.layer_count != before && board.layer_count != after {
                return Err(conflict("layer_count", ""));
            }
            board.layer_count = after;
        }
        Ok(board)
    }
}
