//! World-space free text commands. Footprint-owned and imported fields are read-only.
use super::{strokes_world_bbox, TextGeometryRequest};
use crate::{
    auth::State,
    design_routes::silk_art::{free_center, overlaps, reserved_ink},
    projects::apply_changeset_to_project,
    AppState, ComponentFootprint,
};
use axum::{extract::Path, http::StatusCode, Json};
use board_engine_rs::{
    board::build_project_mask,
    common::{
        board_graphics::{legend_drc, silk_side},
        footprint::resolve_board_pads,
        silk_art::rules,
    },
};
use core_rs::{BoardText, ChangeSet, ChangeSetOperation, Project};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Deserialize, PartialEq, Eq, Copy, Clone)]
#[serde(rename_all = "snake_case")]
enum Action {
    List,
    Preview,
    Find,
    Add,
    Update,
    Remove,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    action: Action,
    expected_revision: Option<String>,
    id: Option<String>,
    text: Option<String>,
    layer: Option<String>,
    x: Option<f64>,
    y: Option<f64>,
    height: Option<f64>,
    thickness: Option<f64>,
    rotation: Option<f64>,
    mirrored: Option<bool>,
    #[serde(default)]
    include_strokes: bool,
    #[serde(default)]
    include_readonly: bool,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
    #[serde(default)]
    allow_overlap: bool,
}

fn editable(t: &BoardText) -> bool {
    t.owner_part_id.is_none() && t.id.starts_with("pcb-text-") && t.role == "user"
}
fn describe(t: &BoardText, strokes: bool) -> Value {
    let mut item = json!({
        "id": t.id, "text": t.text, "shown_text": t.shown_text, "layer": t.layer,
        "role": t.role, "editable": editable(t), "hidden": t.hidden, "owner_part_id": t.owner_part_id,
        "coordinates": if t.owner_part_id.is_some() { "part_local" } else { "board" },
        "x": t.position[0], "y": t.position[1], "height": t.size[1], "thickness": t.thickness,
        "rotation": t.rotation, "mirrored": t.mirrored, "bounds": strokes_world_bbox(&t.strokes)
    });
    if strokes {
        item["strokes"] = json!(t.strokes);
    }
    item
}

fn prepare(
    mut p: Project,
    lib: &HashMap<String, ComponentFootprint>,
    req: Request,
    stamp: &str,
) -> Result<(Value, Option<Vec<BoardText>>), String> {
    use Action::*;
    if req.action == List {
        let items: Vec<_> = p
            .board
            .texts
            .iter()
            .filter(|t| {
                (req.include_readonly || editable(t))
                    && req.id.as_ref().is_none_or(|id| id == &t.id)
                    && req.layer.as_ref().is_none_or(|l| l == &t.layer)
            })
            .collect();
        let total = items.len();
        let page: Vec<_> = items
            .into_iter()
            .skip(req.offset)
            .take(req.limit.unwrap_or(50).clamp(1, 200))
            .map(|t| describe(t, req.include_strokes))
            .collect();
        return Ok((
            json!({"total":total,"offset":req.offset,"items":page}),
            None,
        ));
    }
    if (req.action == Add && req.id.is_some())
        || (matches!(req.action, Update | Remove) && req.id.is_none())
    {
        return Err("Specify an ID for update/remove only".into());
    }
    let index = req
        .id
        .as_ref()
        .map(|id| {
            p.board
                .texts
                .iter()
                .position(|t| t.id == *id && editable(t))
                .ok_or("Unknown or read-only PCB text")
        })
        .transpose()?;
    let old = index.map(|i| p.board.texts.remove(i));
    if req.action == Remove {
        return Ok((json!({"removed":req.id}), Some(p.board.texts)));
    }
    let layer = req
        .layer
        .or_else(|| old.as_ref().map(|t| t.layer.clone()))
        .unwrap_or_else(|| "front_silkscreen".into());
    if !matches!(
        layer.as_str(),
        "front_silkscreen"
            | "back_silkscreen"
            | "front_fab"
            | "back_fab"
            | "user_comments"
            | "user_drawings"
    ) {
        return Err("Unsupported PCB text layer".into());
    }
    let same = old.as_ref().filter(|t| t.layer == layer);
    let default_width = if silk_side(&layer).is_some() {
        board_engine_rs::common::board_graphics::legend_min_width(&p.board)
    } else {
        1.5
    };
    let style = TextGeometryRequest {
        text: req
            .text
            .or_else(|| old.as_ref().map(|t| t.text.clone()))
            .ok_or("Missing text")?,
        size: req
            .height
            .or_else(|| old.as_ref().map(|t| t.size[1]))
            .unwrap_or(10.),
        thickness: req
            .thickness
            .or_else(|| old.as_ref().map(|t| t.thickness))
            .unwrap_or(default_width),
        rotation: req
            .rotation
            .or_else(|| old.as_ref().map(|t| t.rotation))
            .unwrap_or(0.),
        mirrored: req
            .mirrored
            .or_else(|| same.map(|t| t.mirrored))
            .unwrap_or(layer.starts_with("back_")),
    };
    let mut t = style.render(&p.info.expand(&p.name, &style.text))?;
    t.layer = layer;
    t.id = req.id.unwrap_or_else(|| format!("pcb-text-{stamp}"));
    let mut pos = [
        req.x.or_else(|| old.as_ref().map(|t| t.position[0])),
        req.y.or_else(|| old.as_ref().map(|t| t.position[1])),
    ];
    let side = silk_side(&t.layer);
    let mut reserved = Vec::new();
    let mut mask = Vec::new();
    if let Some(face) = side {
        let pads = resolve_board_pads(&p, lib);
        mask = build_project_mask(&p, lib, &pads);
        reserved = reserved_ink(&p, lib, &p.board.artworks, face, &pads);
        if req.action == Find {
            let [l, u, r, b] = strokes_world_bbox(&t.strokes).ok_or("No text bounds")?;
            let rules = rules(&p.board, &mask, face)?;
            // Text DRC reserves all drill holes, even where filled vias allow image ink.
            let ink_count = reserved.len();
            reserved.extend(p.board.vias.iter().map(|v| {
                let radius = v.drill / 2. + 1.5;
                [v.x - radius, v.y - radius, v.x + radius, v.y + radius]
            }));
            let [cx, cy] = free_center(&rules, &reserved, (r - l) / 2. + 2., (b - u) / 2. + 2.)?;
            reserved.truncate(ink_count);
            pos = [Some(cx - (l + r) / 2.), Some(cy - (u + b) / 2.)];
        }
    } else if req.action == Find {
        return Err("Space search requires a silkscreen layer".into());
    }
    let [Some(x), Some(y)] = pos else {
        return Err("Specify the text anchor x and y".into());
    };
    if ![x, y].iter().all(|v| v.is_finite() && v.abs() <= 1e7) {
        return Err("Invalid text anchor".into());
    }
    t.position = [x, y];
    for pt in t.strokes.iter_mut().flat_map(|s| s.points.iter_mut()) {
        pt[0] += x;
        pt[1] += y;
    }
    let bounds = strokes_world_bbox(&t.strokes).ok_or("No text bounds")?;
    let count = overlaps(&reserved, bounds);
    let issues = if side.is_some() {
        legend_drc(&p, lib, &mask, Some(&t))
    } else {
        vec![]
    };
    let valid = issues.is_empty() && (count == 0 || req.allow_overlap);
    let mut item = describe(&t, req.include_strokes);
    if index.is_none() && req.action != Add {
        item["id"] = Value::Null;
    }
    let report = json!({
        "item": item, "silk_checked": side.is_some(), "possible_overlaps": count,
        "issue_count": issues.len(), "issues": issues.iter().take(10).collect::<Vec<_>>(),
        "can_apply": valid
    });
    if matches!(req.action, Preview | Find) {
        return Ok((report, None));
    }
    if let Some(issue) = issues.first() {
        return Err(format!(
            "{}: {}. Preview for details.",
            issue.code, issue.message
        ));
    }
    if !valid {
        return Err(
            "Possible silkscreen overlap. Preview and inspect before allowing overlap.".into(),
        );
    }
    p.board
        .texts
        .insert(index.unwrap_or(p.board.texts.len()), t);
    Ok((report, Some(p.board.texts)))
}
pub(crate) async fn handle(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<Request>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let err = |e: String| (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"error":e})));
    let stale = || {
        (
            StatusCode::CONFLICT,
            Json(json!({"error":"Board changed. Preview again."})),
        )
    };
    let p = state
        .projects
        .read()
        .await
        .get(&id)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({"error":"Project not found"})),
            )
        })?;
    let rev = crate::project_revision(&p).to_string();
    if matches!(req.action, Action::Add | Action::Update | Action::Remove)
        && req.expected_revision.as_ref() != Some(&rev)
    {
        return Err(stale());
    }
    let lib = if matches!(req.action, Action::List | Action::Remove) {
        HashMap::new()
    } else {
        state.project_footprints(&p).await
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .to_string();
    let token = stamp.clone();

    let (mut report, edit) = tokio::task::spawn_blocking(move || prepare(p, &lib, req, &token))
        .await
        .map_err(|e| err(e.to_string()))?
        .map_err(err)?;
    report["revision"] = json!(rev);
    if let Some(texts) = edit {
        let mut projects = state.projects.write().await;
        let project = projects.get_mut(&id).ok_or_else(stale)?;
        if crate::project_revision(project).to_string() != rev {
            return Err(stale());
        }
        let cs = ChangeSet {
            id: format!("cs-text-{stamp}"),
            author: "pcb-text".into(),
            rationale: Some("PCB text".into()),
            created_at: String::new(),
            operations: vec![ChangeSetOperation::SetBoardTexts { texts }],
        };
        let new_rev = apply_changeset_to_project(&state, &id, project, &cs)
            .await
            .map_err(err)?;
        report["revision"] = json!(new_rev.to_string());
    }
    Ok(Json(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn board() -> Project {
        let mut p = Project::new("test");
        p.info.revision = "B".into();
        p.board.outline = Some(core_rs::BoardOutline::Circle {
            center: [300., 300.],
            radius: 250.,
        });
        p
    }
    fn run(p: &Project, q: Value) -> Result<(Value, Option<Vec<BoardText>>), String> {
        prepare(
            p.clone(),
            &HashMap::new(),
            serde_json::from_value(q).unwrap(),
            "123",
        )
    }
    #[test]
    fn find_preview_write_and_move_preserve_template_and_protect_foreign_text() {
        let mut p = board();
        let mut foreign = super::super::author_text("R1", 10., 1.5, 0., false).unwrap();
        foreign.id = "import".into();
        p.board.texts.push(foreign.clone());
        let mut q = json!({"action":"find","text":"Rev.${REVISION}","layer":"back_silkscreen","rotation":90});
        let (f, edit) = run(&p, q.clone()).unwrap();
        assert!(edit.is_none());
        assert_eq!(f["can_apply"], true);
        assert_eq!(f["item"]["mirrored"], true);
        assert_eq!(f["item"]["shown_text"], "Rev.B");
        for k in ["x", "y"] {
            q[k] = f["item"][k].clone();
        }
        q["action"] = json!("preview");
        let (pv, edit) = run(&p, q.clone()).unwrap();
        assert!(edit.is_none());
        q["action"] = json!("add");
        let (add, edit) = run(&p, q.clone()).unwrap();
        assert_eq!(add["item"]["bounds"], pv["item"]["bounds"]);
        p.board.texts = edit.unwrap();
        assert_eq!(p.board.texts[1].text, "Rev.${REVISION}");
        assert!(run(&p, q).is_err());
        let id = &add["item"]["id"];
        let (updated, edit) = run(&p, json!({"action":"update","id":id,"x":320})).unwrap();
        assert_eq!(updated["item"]["x"], 320.);
        assert_eq!(updated["item"]["mirrored"], true);
        assert_eq!(updated["possible_overlaps"], 0);
        p.board.texts = edit.unwrap();
        assert_eq!(run(&p, json!({"action":"list"})).unwrap().0["total"], 1);
        assert_eq!(
            run(&p, json!({"action":"list","include_readonly":true}))
                .unwrap()
                .0["total"],
            2
        );
        assert!(run(&p, json!({"action":"remove","id":"import"})).is_err());
        assert_eq!(
            run(&p, json!({"action":"remove","id":id}))
                .unwrap()
                .1
                .unwrap(),
            vec![foreign]
        );
    }
    #[test]
    fn text_defaults_respect_both_legend_faces_and_report_one_width_error() {
        let mut p = board();
        p.board.silkscreen_policy = Some(core_rs::BoardSilkscreenPolicy {
            min_line_width: 2.2, mask_clearance: 2.5, edge_clearance: 3.,
        });
        for layer in ["front_silkscreen", "back_silkscreen", "front_fab"] {
            let mut q = json!({"action":"preview","text":"Text","layer":layer,"x":300,"y":300});
            let (r, _) = run(&p, q.clone()).unwrap();
            assert_eq!(r["can_apply"], true);
            assert_eq!(r["item"]["thickness"], if layer == "front_fab" {1.5} else {2.2});
            if layer == "front_fab" { continue; }
            q["thickness"] = json!(1.5);
            let (r, _) = run(&p, q.clone()).unwrap();
            assert_eq!(r["issue_count"], 1);
            assert_eq!(r["issues"][0]["code"], "BOARD_SILK_INVALID");
            q["action"] = json!("add");
            assert!(run(&p, q).is_err());
        }
    }

    #[test]
    fn preview_reports_rule_violations_and_writes_never_waive_them() {
        let p = board();
        for (x, width) in [(0., 1.5), (300., 0.6)] {
            let mut q = json!({"action":"preview","text":"X","x":x,"y":300,"thickness":width,"allow_overlap":true});
            let (pv, edit) = run(&p, q.clone()).unwrap();
            assert_eq!(pv["can_apply"], false);
            assert!(edit.is_none());
            q["action"] = json!("add");
            assert!(run(&p, q).is_err());
        }
        for layer in ["front_fab", "back_fab", "user_drawings", "user_comments"] {
            assert!(run(
                &p,
                json!({"action":"add","text":"OK","x":20,"y":10,"layer":layer})
            )
            .is_ok());
        }
        assert!(run(
            &p,
            json!({"action":"add","text":"OFF","x":20,"y":10,"layer":"front_copper"})
        )
        .is_err());
    }

    #[test]
    fn search_avoids_filled_vias_even_when_image_ink_could_cover_them() {
        let mut p = board();
        p.board.vias.push(
            serde_json::from_value(json!({
                "id":"micro","x":300,"y":300,"diameter":4,"drill":2,
                "stack":{"kind":"through","start_layer":"front_copper","end_layer":"back_copper",
                         "filling":true,"capping":true}
            }))
            .unwrap(),
        );
        let (result, _) = run(
            &p,
            json!({"action":"find","text":"X","layer":"back_silkscreen"}),
        )
        .unwrap();
        assert_eq!(result["can_apply"], true);
        let [l, t, r, b]: [f64; 4] =
            serde_json::from_value(result["item"]["bounds"].clone()).unwrap();
        assert!(r < 297.5 || l > 302.5 || b < 297.5 || t > 302.5);
    }
}
