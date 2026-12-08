//! Read-only geometry for user-authored PCB legends. Saved vectors are portable.
use crate::auth::State;
use crate::{AppState, ErrorResponse};
use axum::{extract::Path, http::StatusCode, response::IntoResponse, Json};
use serde::Deserialize;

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
    if !state.projects.read().await.contains_key(&id) {
        return failure(StatusCode::NOT_FOUND, "Project not found".into());
    }
    if let Err(error) = request.validate() {
        return failure(StatusCode::UNPROCESSABLE_ENTITY, error.into());
    }
    match tokio::task::spawn_blocking(move || {
        author_text(
            &request.text,
            request.size,
            request.thickness,
            request.rotation,
            request.mirrored,
        )
    })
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
}
