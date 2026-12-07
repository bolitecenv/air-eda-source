// A small, script-free drawing of saved geometry for project browsers. Keep the
// work bounded on large routed boards; opening a card must not run a pour/DRC.
use crate::{auth::State, project_versions::failure, AppState};
use axum::{
    extract::Path,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use std::fmt::Write;

pub async fn thumbnail(Path(id): Path<String>, State(state): State<AppState>) -> Response {
    let projects = state.projects.read().await;
    let Some(p) = projects.get(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    // Render the same pads, outline and copper as the editor for typical boards.
    // For very large boards, the bounded overview below avoids building a full render model.
    if (!p.board.parts.is_empty() || p.board.outline.is_some() || !p.board.traces.is_empty())
        && p.board.parts.len() <= 400
        && p.board.traces.len() <= 2000
    {
        let project = p.clone();
        drop(projects);
        let footprints = state.project_footprints(&project).await;
        return match tokio::task::spawn_blocking(move || {
            crate::board::render_board_svg(&project, &footprints).svg
        })
        .await
        {
            Ok(svg) => image(svg),
            Err(_) => failure(StatusCode::INTERNAL_SERVER_ERROR, "could not render preview"),
        };
    }
    let mut min = (f64::INFINITY, f64::INFINITY);
    let mut max = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut line = String::new();
    let mut bodies = String::new();
    let mut point = |x: f64, y: f64| {
        min = (min.0.min(x), min.1.min(y));
        max = (max.0.max(x), max.1.max(y));
    };
    let board = !p.board.parts.is_empty() || !p.board.traces.is_empty();
    if board {
        for t in p.board.traces.iter().take(12000) {
            point(t.x1, t.y1);
            point(t.x2, t.y2);
            let _ = write!(line, "M{:.1} {:.1}L{:.1} {:.1}", t.x1, t.y1, t.x2, t.y2);
        }
        for part in p.board.parts.iter().take(1500) {
            point(part.x, part.y);
            let _ = write!(
                bodies,
                r#"<rect x="{}" y="{}" width="12" height="8" rx="1"/>"#,
                part.x, part.y
            );
        }
    } else {
        let layout = p
            .schematic
            .modules
            .get(&p.schematic.top_module_id)
            .map(|m| &m.layout)
            .unwrap_or(&p.schematic.layout);
        for wire in layout.wires.iter().take(5000) {
            for (i, pos) in wire.points.iter().take(256).enumerate() {
                point(pos.x, pos.y);
                let _ = write!(
                    line,
                    "{}{:.1} {:.1}",
                    if i == 0 { "M" } else { "L" },
                    pos.x,
                    pos.y
                );
            }
        }
        for pos in layout.components.values().take(1500) {
            point(pos.x, pos.y);
            let _ = write!(
                bodies,
                r#"<rect x="{}" y="{}" width="24" height="12" rx="1"/>"#,
                pos.x - 12.,
                pos.y - 6.
            );
        }
    }
    let viewport = if min.0.is_finite() {
        let pad = ((max.0 - min.0).max(max.1 - min.1) * 0.08).max(22.);
        format!(
            "{} {} {} {}",
            min.0 - pad,
            min.1 - pad,
            max.0 - min.0 + 2. * pad,
            max.1 - min.1 + 2. * pad
        )
    } else {
        "0 0 240 120".into()
    };
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{viewport}"><path d="{line}" fill="none" stroke="#43878d" stroke-width="1.8"/><g fill="#c4ddda" stroke="#276c75" stroke-width="1.5">{bodies}</g></svg>"##
    );
    image(svg)
}

fn image(svg: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "private, no-cache"),
            (
                header::CONTENT_SECURITY_POLICY,
                "sandbox; default-src 'none'; style-src 'unsafe-inline'",
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        svg,
    )
        .into_response()
}
