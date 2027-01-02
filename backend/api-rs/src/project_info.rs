//! Editable local project identity. Never rename a folder or reuse a storage id.
use crate::{auth::State, board_text, projects::apply_changeset_to_project, AppState};
use axum::{extract::Path, http::StatusCode, Json};
use core_rs::{project_info::ProjectInfo, ChangeSet, ChangeSetOperation, Project};
use serde::Deserialize;
use serde_json::{json, Value};
type Failure = (StatusCode, Json<Value>);
fn error(status: StatusCode, s: impl ToString) -> Failure {
    (status, Json(json!({"error":s.to_string()})))
}
fn bad(s: impl ToString) -> Failure {
    error(StatusCode::UNPROCESSABLE_ENTITY, s)
}
fn missing() -> Failure {
    error(StatusCode::NOT_FOUND, "Project not found")
}
fn describe(p: &Project) -> Value {
    json!({"id":p.id,"name":p.name,"info":p.info,"version":crate::project_revision(p).to_string()})
}
pub(super) async fn get(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>, Failure> {
    let projects = state.projects.read().await;
    Ok(Json(describe(projects.get(&id).ok_or_else(missing)?)))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Edit {
    expected_version: String,
    name: Option<String>,
    #[serde(default)]
    info: serde_json::Map<String, Value>,
    #[serde(default)]
    preview: bool,
    #[serde(default)]
    accept_legend_changes: bool,
    #[serde(default)]
    duplicate: bool,
}
fn legend_changes(
    p: &Project,
    name: &str,
    info: &ProjectInfo,
) -> Result<(Vec<core_rs::BoardText>, Vec<Value>), Failure> {
    let mut texts = p.board.texts.clone();
    let mut changes = Vec::new();
    for t in &mut texts {
        if t.owner_part_id.is_some()
            || t.role != "user"
            || t.geometry_engine != stroke_text_rs::ENGINE
            || !matches!(
                t.layer.as_str(),
                "front_silkscreen"
                    | "back_silkscreen"
                    | "front_fab"
                    | "back_fab"
                    | "user_comments"
                    | "user_drawings"
            )
            || !t.text.contains("${")
        {
            continue;
        }
        let expanded = info.expand(name, &t.text);
        if expanded == t.shown_text || expanded == p.info.expand(&p.name, &t.text) {
            continue;
        }
        if expanded.trim().is_empty() || expanded.chars().count() > 512 {
            return Err(bad("Expanded PCB text must have 1–512 characters"));
        }
        let mut rendered =
            board_text::author_text(&expanded, t.size[1], t.thickness, t.rotation, t.mirrored)
                .map_err(bad)?;
        for point in rendered
            .strokes
            .iter_mut()
            .flat_map(|s| s.points.iter_mut())
        {
            point[0] += t.position[0];
            point[1] += t.position[1];
        }
        changes.push(json!({"id":t.id,"layer":t.layer,"before":t.shown_text,"after":expanded}));
        t.shown_text = expanded;
        t.strokes = rendered.strokes;
    }
    Ok((texts, changes))
}
pub(super) async fn edit(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<Edit>,
) -> Result<Json<Value>, Failure> {
    let mut projects = state.projects.write().await;
    let p = projects.get_mut(&id).ok_or_else(missing)?;
    if req.expected_version != crate::project_revision(p).to_string() {
        return Err(error(
            StatusCode::CONFLICT,
            "プロジェクトが変更されました。設定を開き直してください。",
        ));
    }
    let name = req.name.as_deref().unwrap_or(&p.name).trim().to_string();
    if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
        return Err(bad("プロジェクト名は1〜120文字で入力してください。"));
    }
    let mut merged = json!(p.info);
    for (k, v) in req.info {
        merged[k] = v;
    }
    let mut info: ProjectInfo = serde_json::from_value(merged).map_err(bad)?;
    if req.duplicate {
        info.archived = false;
    }
    info.validate().map_err(bad)?;
    let (texts, changes) = legend_changes(p, &name, &info)?;
    if req.preview {
        return Ok(Json(
            json!({"legend_changes":changes,"version":req.expected_version}),
        ));
    }
    if !changes.is_empty() && !req.accept_legend_changes {
        return Err(error(
            StatusCode::CONFLICT,
            "Preview PCB legend changes before saving",
        ));
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    if req.duplicate {
        let access = crate::workspace::creation_access(&state, &Default::default())
            .map_err(|_| error(StatusCode::FORBIDDEN, "Cannot create project"))?;
        let mut copy = p.clone();
        copy.id = format!("copy-{stamp}");
        copy.name = name;
        copy.info = info;
        copy.board.texts = texts;
        if projects.contains_key(&copy.id) || state.project_db.contains(&copy.id) {
            return Err(error(StatusCode::CONFLICT, "Project already exists"));
        }
        crate::workspace::with_creation(access, || state.project_db.upsert(&copy))
            .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
        state.announce_revision(&copy);
        let result = describe(&copy);
        projects.insert(copy.id.clone(), copy);
        return Ok(Json(result));
    }
    if name != p.name || info != p.info {
        let mut operations = vec![ChangeSetOperation::SetProjectInfo {
            name,
            info: Box::new(info),
        }];
        if !changes.is_empty() {
            operations.push(ChangeSetOperation::SetBoardTexts { texts });
        }
        let cs = ChangeSet {
            id: format!("cs-info-{stamp}"),
            author: "project-settings".into(),
            rationale: Some("Project information".into()),
            created_at: String::new(),
            operations,
        };
        apply_changeset_to_project(&state, &id, p, &cs)
            .await
            .map_err(bad)?;
    }
    Ok(Json(describe(p)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_templated_user_text_moves_with_project_revision() {
        let mut p = Project::new("immutable-id");
        p.info.revision = "B".into();
        let mut line = board_text::author_text("Rev.B", 12., 1.5, 0., false).unwrap();
        line.id = "legend".into();
        line.text = "Rev.${REVISION}".into();
        line.layer = "back_silkscreen".into();
        line.position = [120., 340.];
        line.mirrored = true;
        let mut literal = line.clone();
        literal.id = "plain".into();
        literal.text = "Rev.B".into();
        p.board.texts = vec![line, literal.clone()];
        let mut updated = p.info.clone();
        updated.revision = "C".into();
        let (texts, changes) = legend_changes(&p, "new", &updated).unwrap();
        assert_eq!(texts[0].shown_text, "Rev.C");
        assert_eq!(texts[0].text, "Rev.${REVISION}");
        assert_eq!(changes.len(), 1);
        assert_eq!(texts[1], literal);
        let origin = board_text::author_text("Rev.C", 12., 1.5, 0., true)
            .unwrap()
            .strokes[0]
            .points[0];
        assert_eq!(
            texts[0].strokes[0].points[0],
            [origin[0] + 120., origin[1] + 340.]
        );
    }
    #[test]
    fn old_projects_roundtrip_without_an_extra_file() {
        let mut p = Project::new("unchanged");
        let before = crate::project_archive::project_files(&p).unwrap();
        assert!(!before.contains_key("project-info.json"));
        p.info.tags = vec!["HDI".into()];
        let files = crate::project_archive::project_files(&p).unwrap();
        assert_eq!(before["board.json"], files["board.json"]);
        assert_eq!(
            crate::project_archive::files_project(&files).unwrap().info,
            p.info
        );
    }
    #[test]
    fn expansion_is_literal_and_nonrecursive() {
        let mut info = ProjectInfo {
            revision: "A".into(),
            ..Default::default()
        };
        assert_eq!(
            info.expand("test ${REVISION}", "${PROJECT_NAME} ${OTHER}"),
            "test ${REVISION} ${OTHER}"
        );
        info.stage = "invalid".into();
        assert!(info.validate().is_err());
    }
}
