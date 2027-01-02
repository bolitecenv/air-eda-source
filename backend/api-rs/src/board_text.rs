//! User-authored PCB legends and RefDes placement tools.
pub(crate) mod commands;
use crate::auth::State;
use crate::projects::apply_changeset_to_project;
use crate::{AppState, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use board_engine_rs::board::build_project_mask;
use board_engine_rs::common::{
    board_graphics::{legend_min_width, mask_gap, via_hole_gap},
    footprint::{courtyard_bounds, resolve_board_pads, resolve_part_geometry, resolved_courtyard_corners},
    geometry::{board_outline_polygon, point_in_polygon, segment_polygon_boundary_distance},
};
use core_rs::{BoardPart, BoardText, ChangeSet, ChangeSetOperation, Project};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub(crate) struct TextGeometryRequest {
    text: String,
    size: f64,
    thickness: f64,
    rotation: f64,
    #[serde(default)]
    mirrored: bool,
}
impl TextGeometryRequest {
    fn render(&self, expanded: &str) -> Result<BoardText, String> {
        self.validate()?;
        if expanded.trim().is_empty() || expanded.chars().count() > 512 {
            return Err("Expanded PCB text must have 1–512 characters".into());
        }
        let mut result = author_text(expanded, self.size, self.thickness, self.rotation, self.mirrored)?;
        result.text.clone_from(&self.text);
        Ok(result)
    }
    fn validate(&self) -> Result<(), &'static str> {
        if self.text.trim().is_empty()
            || self.text.chars().count() > 512
            || self.text.chars().any(|c| c.is_control() && c != '\n')
        {
            return Err("Enter 1–512 characters; only newline control characters are supported");
        }
        if !self.size.is_finite()
            || !(2.0..=200.0).contains(&self.size)
            || !self.thickness.is_finite()
            || !(0.5..=20.0).contains(&self.thickness)
            || self.thickness > self.size / 2.
            || !self.rotation.is_finite()
            || self.rotation.abs() > 36000.
        {
            return Err("Text height must be 0.2–20 mm, line width 0.05–2 mm and at most half the height, with a finite rotation");
        }
        Ok(())
    }
}
pub(crate) async fn text_geometry(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<TextGeometryRequest>,
) -> axum::response::Response {
    let failure = |status, error: String| (status, Json(ErrorResponse { error })).into_response();
    let expanded = {
        let projects = state.projects.read().await;
        let Some(p) = projects.get(&id) else {return failure(StatusCode::NOT_FOUND, "Project not found".into())};
        p.info.expand(&p.name,&request.text)
    };
    match tokio::task::spawn_blocking(move || request.render(&expanded))
    .await
    {
        Ok(Ok(text)) => Json(text).into_response(),
        Ok(Err(error)) => failure(StatusCode::UNPROCESSABLE_ENTITY, error),
        Err(error) => failure(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    }
}

/// A newly authored legend drawn with the board stroke fonts, anchored at its
/// top-left corner. `rotation` is AIR-eda's (clockwise on screen); the fonts
/// take KiCad's counter-clockwise angle.
pub(crate) fn author_text(
    text: &str,
    size: f64,
    thickness: f64,
    rotation: f64,
    mirrored: bool,
) -> Result<core_rs::BoardText, String> {
    let style = stroke_text_rs::Style {
        size: [size, size],
        thickness,
        italic: false,
        mirrored,
        angle: -rotation,
        horizontal_justify: -1,
        vertical_justify: -1,
    };
    let strokes = stroke_text_rs::strokes(text, [0., 0.], &style).map_err(|missing| {
        format!(
            "The board fonts cannot draw {}",
            missing
                .iter()
                .map(|c| format!("{c:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    if strokes.is_empty() {
        return Err("No strokes were generated for this text".into());
    }
    Ok(core_rs::BoardText {
        id: String::new(),
        text: text.into(),
        shown_text: text.into(),
        layer: "front_silkscreen".into(),
        owner_part_id: None,
        position: [0., 0.],
        rotation,
        size: [size, size],
        thickness,
        mirrored,
        bold: false,
        italic: false,
        hidden: false,
        horizontal_justify: -1,
        vertical_justify: -1,
        role: "user".into(),
        geometry_engine: stroke_text_rs::ENGINE.into(),
        strokes: strokes
            .into_iter()
            .map(|s| core_rs::ArtworkStroke {
                points: s.points,
                width: s.width,
            })
            .collect(),
    })
}

#[derive(Debug, Deserialize)]
pub(crate) struct MoveRefdesRequest {
    part_id: String,
    x: Option<f64>,
    y: Option<f64>,
    dx: Option<f64>,
    dy: Option<f64>,
    rotation: Option<f64>,
    size_mm: Option<f64>,
    line_width_mm: Option<f64>,
    visible: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AutoPlaceSilkscreenRequest {
    part_ids: Option<Vec<String>>,
    text_height_mm: Option<f64>,
    line_width_mm: Option<f64>,
    clearance_mm: Option<f64>,
    #[serde(default)]
    preview: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct SilkscreenPlacementItem {
    part_id: String,
    refdes: String,
    position: [f64; 2],
    rotation: f64,
    visible: bool,
    clearance_ok: bool,
}

fn world_to_local_point(
    part: &BoardPart,
    geom: &board_engine_rs::common::footprint::ResolvedGeom,
    wx: f64,
    wy: f64,
) -> [f64; 2] {
    let rx = wx - part.x;
    let ry = wy - part.y;
    let rad = part.rotation.to_radians();
    let cos = rad.cos();
    let sin = rad.sin();
    let dx = rx * cos + ry * sin;
    let dy = -rx * sin + ry * cos;
    let mx = dx + geom.width / 2.0;
    let lx = if part.flipped { geom.width - mx } else { mx };
    let ly = dy + geom.height / 2.0;
    [lx, ly]
}

fn strokes_world_bbox(strokes: &[core_rs::ArtworkStroke]) -> Option<[f64; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    let mut seen = false;
    for s in strokes {
        let hw = s.width / 2.0;
        for pt in &s.points {
            seen = true;
            x0 = x0.min(pt[0] - hw);
            y0 = y0.min(pt[1] - hw);
            x1 = x1.max(pt[0] + hw);
            y1 = y1.max(pt[1] + hw);
        }
    }
    seen.then_some([x0, y0, x1, y1])
}

struct RefdesStyle {
    size: f64,
    thickness: f64,
    visible: bool,
}

struct PlacementCandidate {
    penalty: f64,
    clear_ok: bool,
    pos: [f64; 2],
    rot: f64,
    txt: BoardText,
    wb: [f64; 4],
}

fn build_refdes_board_text(
    part: &BoardPart,
    geom: Option<&board_engine_rs::common::footprint::ResolvedGeom>,
    existing: Option<&BoardText>,
    world_center: [f64; 2],
    world_rot: f64,
    RefdesStyle { size, thickness, visible }: RefdesStyle,
) -> Result<(BoardText, [f64; 4]), String> {
    let back = part.layer == "back" || part.flipped;
    let mut text = author_text(&part.refdes, size, thickness, world_rot, back)?;
    let bbox = strokes_world_bbox(&text.strokes)
        .ok_or_else(|| format!("Failed to generate strokes for {}", part.refdes))?;
    let cur_cx = (bbox[0] + bbox[2]) / 2.0;
    let cur_cy = (bbox[1] + bbox[3]) / 2.0;
    let shift_x = world_center[0] - cur_cx;
    let shift_y = world_center[1] - cur_cy;
    for s in &mut text.strokes {
        for p in &mut s.points {
            p[0] += shift_x;
            p[1] += shift_y;
        }
    }
    let world_bbox = [
        bbox[0] + shift_x,
        bbox[1] + shift_y,
        bbox[2] + shift_x,
        bbox[3] + shift_y,
    ];
    let (pos_local, stored_rot, layer, owner_part_id) = if let Some(g) = geom {
        for s in &mut text.strokes {
            for p in &mut s.points {
                *p = world_to_local_point(part, g, p[0], p[1]);
            }
        }
        (
            world_to_local_point(part, g, world_center[0], world_center[1]),
            world_rot - part.rotation,
            // physical_layer() in board_artwork swaps front/back when part is on back.
            "front_silkscreen".to_string(),
            Some(part.id.clone()),
        )
    } else {
        (
            world_center,
            world_rot,
            if back { "back_silkscreen" } else { "front_silkscreen" }.to_string(),
            None,
        )
    };
    text.id = existing
        .map(|t| t.id.clone())
        .unwrap_or_else(|| format!("refdes-{}", part.id));
    text.role = "reference".into();
    text.owner_part_id = owner_part_id;
    text.layer = layer;
    text.position = pos_local;
    text.rotation = stored_rot;
    text.hidden = !visible;
    Ok((text, world_bbox))
}

fn refdes_world_center_or_default(
    project: &Project,
    library: &std::collections::HashMap<String, board_engine_rs::ComponentFootprint>,
    part: &BoardPart,
    existing: Option<&BoardText>,
) -> [f64; 2] {
    if let Some(txt) = existing {
        let strokes = board_engine_rs::common::board_artwork::text_strokes(project, library, txt);
        let aw: Vec<_> = strokes
            .into_iter()
            .map(|s| core_rs::ArtworkStroke {
                points: s.points,
                width: s.width,
            })
            .collect();
        if let Some(b) = strokes_world_bbox(&aw) {
            return [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
        }
    }
    if let Some(geom) = resolve_part_geometry(&part.footprint_ref, library) {
        let b = courtyard_bounds(&resolved_courtyard_corners(part, &geom));
        [(b.0 + b.2) / 2.0, b.1 - 6.0]
    } else {
        [part.x, part.y - 6.0]
    }
}

pub(crate) async fn move_refdes(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<MoveRefdesRequest>,
) -> impl IntoResponse {
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    let Some(part) = project
        .board
        .parts
        .iter()
        .find(|p| p.id == req.part_id || p.refdes == req.part_id)
        .cloned()
    else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: format!("Part not found: {}", req.part_id),
            }),
        )
            .into_response();
    };
    let geom = resolve_part_geometry(&part.footprint_ref, &library);
    let existing = project
        .board
        .texts
        .iter()
        .find(|t| t.owner_part_id.as_deref() == Some(part.id.as_str()) && t.role == "reference")
        .cloned();
    let cur_center = refdes_world_center_or_default(project, &library, &part, existing.as_ref());
    let target_x = if let Some(x) = req.x {
        x
    } else {
        cur_center[0] + req.dx.unwrap_or(0.0)
    };
    let target_y = if let Some(y) = req.y {
        y
    } else {
        cur_center[1] + req.dy.unwrap_or(0.0)
    };
    if !target_x.is_finite() || !target_y.is_finite() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "RefDes coordinates must be finite".into(),
            }),
        )
            .into_response();
    }
    let size = req
        .size_mm
        .map(|v| v * 10.0)
        .or_else(|| existing.as_ref().map(|t| t.size[1]))
        .unwrap_or(8.0)
        .clamp(4.0, 40.0);
    let thickness = req
        .line_width_mm
        .map(|v| v * 10.0)
        .or_else(|| existing.as_ref().map(|t| t.thickness))
        .unwrap_or_else(|| legend_min_width(&project.board))
        .clamp(1.0, size / 2.0);
    let world_rot = req
        .rotation
        .unwrap_or_else(|| existing.as_ref().map_or(0.0, |t| t.rotation + part.rotation));
    let visible = req
        .visible
        .unwrap_or_else(|| existing.as_ref().is_none_or(|t| !t.hidden));

    let (next_text, _) = match build_refdes_board_text(
        &part,
        geom.as_ref(),
        existing.as_ref(),
        [target_x, target_y],
        world_rot,
        RefdesStyle { size, thickness, visible },
    ) {
        Ok(v) => v,
        Err(error) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response();
        }
    };

    let mut texts = project.board.texts.clone();
    if let Some(slot) = texts.iter_mut().find(|t| t.id == next_text.id) {
        *slot = next_text.clone();
    } else {
        texts.push(next_text.clone());
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let cs = ChangeSet {
        id: format!("cs-refdes-{stamp}"),
        author: "ai-silkscreen".into(),
        rationale: Some(format!("Move RefDes {}", part.refdes)),
        created_at: String::new(),
        operations: vec![ChangeSetOperation::SetBoardTexts { texts }],
    };
    match apply_changeset_to_project(&state, &id, project, &cs).await {
        Ok(rev) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "part_id": part.id,
                "refdes": part.refdes,
                "text_id": next_text.id,
                "position": [target_x, target_y],
                "rotation": world_rot,
                "visible": visible,
                "revision": rev.to_string(),
                "changeset_id": cs.id,
            })),
        )
            .into_response(),
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse { error }),
        )
            .into_response(),
    }
}

pub(crate) async fn auto_place_silkscreen(
    Path(id): Path<String>,
    State(state): State<AppState>,
    req: Option<Json<AutoPlaceSilkscreenRequest>>,
) -> impl IntoResponse {
    let req = req.map(|Json(r)| r).unwrap_or(AutoPlaceSilkscreenRequest {
        part_ids: None,
        text_height_mm: None,
        line_width_mm: None,
        clearance_mm: None,
        preview: false,
    });
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    let size = (req.text_height_mm.unwrap_or(0.8) * 10.0).clamp(4.0, 40.0);
    let thickness = req.line_width_mm.map(|mm| mm * 10.).unwrap_or_else(|| legend_min_width(&project.board)).clamp(1.0, size / 2.0);
    let clearance = (req.clearance_mm.unwrap_or(0.18) * 10.0).max(0.5);

    let pads = resolve_board_pads(project, &library);
    let mask = build_project_mask(project, &library, &pads);
    let outline = board_outline_polygon(&project.board);

    let targets: Vec<BoardPart> = match &req.part_ids {
        Some(ids) => project
            .board
            .parts
            .iter()
            .filter(|p| ids.iter().any(|k| k == &p.id || k == &p.refdes))
            .cloned()
            .collect(),
        None => project.board.parts.clone(),
    };
    if targets.is_empty() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "No matching parts found for auto_place_silkscreen".into(),
            }),
        )
            .into_response();
    }

    let all_courtyards: Vec<(String, [f64; 4])> = project
        .board
        .parts
        .iter()
        .filter_map(|p| {
            let g = resolve_part_geometry(&p.footprint_ref, &library)?;
            let b = courtyard_bounds(&resolved_courtyard_corners(p, &g));
            Some((p.id.clone(), [b.0, b.1, b.2, b.3]))
        })
        .collect();

    let mut placed_text_boxes: Vec<[f64; 4]> = Vec::new();
    let mut texts = project.board.texts.clone();
    let mut items = Vec::with_capacity(targets.len());
    let mut clearance_warnings = 0usize;

    for part in &targets {
        let geom = resolve_part_geometry(&part.footprint_ref, &library);
        let side = if part.layer == "back" || part.flipped {
            "back"
        } else {
            "front"
        };
        let cb = geom
            .as_ref()
            .map(|g| {
                let b = courtyard_bounds(&resolved_courtyard_corners(part, g));
                [b.0, b.1, b.2, b.3]
            })
            .unwrap_or([part.x - 10.0, part.y - 10.0, part.x + 10.0, part.y + 10.0]);
        let cx = (cb[0] + cb[2]) / 2.0;
        let cy = (cb[1] + cb[3]) / 2.0;

        let existing = texts
            .iter()
            .find(|t| t.owner_part_id.as_deref() == Some(part.id.as_str()) && t.role == "reference")
            .cloned();

        let mut best: Option<PlacementCandidate> = None;
        for rot in [0.0, 90.0] {
            let probe = match author_text(&part.refdes, size, thickness, rot, side == "back") {
                Ok(p) => p,
                Err(_) => continue,
            };
            let Some(sb) = strokes_world_bbox(&probe.strokes) else {
                continue;
            };
            let tw = sb[2] - sb[0];
            let th = sb[3] - sb[1];
            let pad_gap = clearance + 2.0;
            let candidates = [
                [cx, cb[1] - th / 2.0 - pad_gap],
                [cx, cb[3] + th / 2.0 + pad_gap],
                [cb[2] + tw / 2.0 + pad_gap, cy],
                [cb[0] - tw / 2.0 - pad_gap, cy],
                [cx, cy],
            ];
            for cand in candidates {
                let b = [
                    cand[0] - tw / 2.0,
                    cand[1] - th / 2.0,
                    cand[0] + tw / 2.0,
                    cand[1] + th / 2.0,
                ];
                let box_segs = [
                    ([b[0], b[1]], [b[2], b[1]]),
                    ([b[2], b[1]], [b[2], b[3]]),
                    ([b[2], b[3]], [b[0], b[3]]),
                    ([b[0], b[3]], [b[0], b[1]]),
                ];
                let mut clear_ok = true;
                let mut penalty = ((cand[0] - cx).hypot(cand[1] - cy)) * 0.01;
                for (a, c) in box_segs {
                    if mask_gap(&mask, side, a, c, thickness) < clearance {
                        clear_ok = false;
                        penalty += 100.0;
                    }
                    if via_hole_gap(&project.board, a, c, thickness) < clearance {
                        clear_ok = false;
                        penalty += 100.0;
                    }
                }
                if let Some(poly) = &outline {
                    let inside = [
                        (b[0], b[1]),
                        (b[2], b[1]),
                        (b[2], b[3]),
                        (b[0], b[3]),
                    ]
                    .into_iter()
                    .all(|(x, y)| point_in_polygon(x, y, poly))
                        && box_segs.iter().all(|&(a, c)| {
                            segment_polygon_boundary_distance((a[0], a[1]), (c[0], c[1]), poly)
                                >= clearance
                        });
                    if !inside {
                        clear_ok = false;
                        penalty += 80.0;
                    }
                }
                for (oid, ob) in &all_courtyards {
                    if oid == &part.id {
                        continue;
                    }
                    let ow = b[2].min(ob[2]) - b[0].max(ob[0]);
                    let oh = b[3].min(ob[3]) - b[1].max(ob[1]);
                    if ow > 0.0 && oh > 0.0 {
                        penalty += 25.0 + (ow * oh) * 0.1;
                    }
                }
                for tb in &placed_text_boxes {
                    let ow = b[2].min(tb[2]) - b[0].max(tb[0]);
                    let oh = b[3].min(tb[3]) - b[1].max(tb[1]);
                    if ow > -2.0 && oh > -2.0 {
                        penalty += 60.0;
                    }
                }
                if best.as_ref().is_none_or(|cur| penalty < cur.penalty) {
                    if let Ok((txt, wb)) = build_refdes_board_text(
                        part,
                        geom.as_ref(),
                        existing.as_ref(),
                        cand,
                        rot,
                        RefdesStyle { size, thickness, visible: true },
                    ) {
                        best = Some(PlacementCandidate {
                            penalty,
                            clear_ok,
                            pos: cand,
                            rot,
                            txt,
                            wb,
                        });
                    }
                }
            }
        }
        let Some(PlacementCandidate { clear_ok, pos, rot, txt, wb, .. }) = best else {
            continue;
        };
        if !clear_ok {
            clearance_warnings += 1;
        }
        placed_text_boxes.push(wb);
        if let Some(slot) = texts.iter_mut().find(|t| t.id == txt.id) {
            *slot = txt;
        } else {
            texts.push(txt);
        }
        items.push(SilkscreenPlacementItem {
            part_id: part.id.clone(),
            refdes: part.refdes.clone(),
            position: [pos[0], pos[1]],
            rotation: rot,
            visible: true,
            clearance_ok: clear_ok,
        });
    }

    let (applied, changeset_id, revision) = if req.preview {
        (0usize, None, None)
    } else {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let cs = ChangeSet {
            id: format!("cs-autosilk-{stamp}"),
            author: "ai-silkscreen".into(),
            rationale: Some(format!("Auto-place {} RefDes label(s)", items.len())),
            created_at: String::new(),
            operations: vec![ChangeSetOperation::SetBoardTexts { texts }],
        };
        match apply_changeset_to_project(&state, &id, project, &cs).await {
            Ok(rev) => (items.len(), Some(cs.id.clone()), Some(rev.to_string())),
            Err(error) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(ErrorResponse { error }),
                )
                    .into_response();
            }
        }
    };

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "preview": req.preview,
            "applied": applied,
            "placed": items.len(),
            "clearance_warnings": clearance_warnings,
            "revision": revision,
            "changeset_id": changeset_id,
            "items": items,
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds_and_unsafe_controls_are_rejected() {
        let mut request = TextGeometryRequest {
            text: "USB-C\n電源".into(),
            size: 10.,
            thickness: 1.5,
            rotation: 90.,
            mirrored: false,
        };
        assert!(request.validate().is_ok());
        request.text.push('\0');
        assert!(request.validate().is_err());
        request.text = "TEST".into();
        request.thickness = 6.;
        assert!(request.validate().is_err());
        request.thickness = 1.5;
        request.size = f64::NAN;
        assert!(request.validate().is_err());
    }
    #[test]
    fn authored_text_is_portable_and_supports_unicode() {
        let text = author_text("USB-C\n電源", 12., 1.5, 90., true).unwrap();
        assert_eq!(text.geometry_engine, stroke_text_rs::ENGINE);
        assert!(!text.strokes.is_empty());
        assert!(text.strokes.iter().all(|s| s.width > 0.
            && s.points.len() >= 2
            && s.points.iter().flatten().all(|p| p.is_finite())));
        assert_eq!(text.shown_text, "USB-C\n電源");
        let mut project = core_rs::Project::default();
        let mut text = text;
        text.id = "pcb-text-native".into();
        let change = core_rs::ChangeSet {
            id: "text-native".into(),
            author: "test".into(),
            created_at: String::new(),
            rationale: None,
            operations: vec![core_rs::ChangeSetOperation::SetBoardTexts {
                texts: vec![text.clone()],
            }],
        };
        let inverse = core_rs::invert_change_set(&project, &change).unwrap();
        core_rs::apply_changeset(&mut project, &change).unwrap();
        let model =
            crate::board::build_board_render_model(&project, &std::collections::HashMap::new());
        let resolved: Vec<_> = model
            .silk
            .iter()
            .filter(|stroke| stroke.part_id == text.id)
            .collect();
        assert_eq!(resolved.len(), text.strokes.len());
        for (actual, expected) in resolved.iter().zip(&text.strokes) {
            assert_eq!(actual.points, expected.points);
            assert_eq!(actual.width, expected.width);
        }
        let files = crate::project_archive::project_files(&project).unwrap();
        let loaded = crate::project_archive::files_project(&files).unwrap();
        assert_eq!(loaded.board.texts, vec![text.clone()]);
        let mut duplicate = change.clone();
        duplicate.operations = vec![core_rs::ChangeSetOperation::SetBoardTexts {
            texts: vec![text.clone(), text],
        }];
        let baseline = project.board.texts.clone();
        assert!(core_rs::apply_changeset(&mut project, &duplicate).is_err());
        assert_eq!(project.board.texts, baseline);
        core_rs::apply_changeset(&mut project, &inverse).unwrap();
        assert!(project.board.texts.is_empty());
    }

    #[tokio::test]
    async fn move_refdes_and_auto_place_silkscreen_endpoints_work() {
        use axum::body::{to_bytes, Body};
        use axum::http::Request;
        use tower::ServiceExt;

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("air-eda-refdes-{stamp}"));
        let paths = crate::LibraryPaths::new(root.join("library"));
        paths.ensure_dirs().unwrap();
        let state = AppState::new(
            paths,
            String::new(),
            std::sync::Arc::new(crate::db::ProjectDb::open(&root.join("project.sqlite")).unwrap()),
        );
        let mut p = Project::new("refdes-test");
        p.board.outline = Some(core_rs::BoardOutline::Polygon {
            vertices: vec![
                core_rs::OutlineVertex { point: [0.0, 0.0], corner: Default::default() },
                core_rs::OutlineVertex { point: [400.0, 0.0], corner: Default::default() },
                core_rs::OutlineVertex { point: [400.0, 400.0], corner: Default::default() },
                core_rs::OutlineVertex { point: [0.0, 400.0], corner: Default::default() },
            ],
        });
        p.library.footprints.insert(
            "R_TEST".into(),
            serde_json::json!({
                "ref": "R_TEST",
                "name": "R_TEST",
                "units": "canvas",
                "width": 30.0,
                "height": 20.0,
                "body": {"x": 2.0, "y": 2.0, "width": 26.0, "height": 16.0},
                "pads": [
                    {"pin": "1", "x": 5.0, "y": 5.0, "width": 8.0, "height": 10.0, "shape": "rect"},
                    {"pin": "2", "x": 17.0, "y": 5.0, "width": 8.0, "height": 10.0, "shape": "rect"}
                ]
            }),
        );
        p.board.parts.push(BoardPart {
            id: "part-r1".into(),
            component_id: "r1".into(),
            component_path: None,
            source_key: Some("r1@0".into()),
            refdes: "R1".into(),
            footprint_ref: "R_TEST".into(),
            x: 150.0,
            y: 150.0,
            layer: "front".into(),
            rotation: 90.0,
            flipped: false,
            lock: None,
        });
        state.project_db.upsert(&p).unwrap();
        state.projects.write().await.insert(p.id.clone(), p.clone());
        let app = crate::build_router().with_state(state.clone());

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/projects/refdes-test/board/move-refdes")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&serde_json::json!({
                            "part_id": "part-r1",
                            "x": 180.0,
                            "y": 120.0,
                            "rotation": 0.0,
                            "visible": true
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(body["refdes"], "R1");
        assert_eq!(body["visible"], true);

        let resp2 = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/projects/refdes-test/board/auto-place-silkscreen")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&serde_json::json!({
                            "preview": false
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp2.status(), StatusCode::OK);
        let body2: serde_json::Value =
            serde_json::from_slice(&to_bytes(resp2.into_body(), usize::MAX).await.unwrap())
                .unwrap();
        assert_eq!(body2["placed"], 1);
        assert_eq!(body2["applied"], 1);
    }
}
