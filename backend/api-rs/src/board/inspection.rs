//! Read-only board pads and bounded region inspection.
use crate::auth::State;
use crate::common::footprint::*;
use crate::{AppState, ErrorResponse};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use super::render::{resolved_part_transforms, RenderPartTransform};

#[derive(Debug, Serialize)]
pub(crate) struct BoardPadDto {
    pub(crate) refdes: String,
    pub(crate) component_id: String,
    pub(crate) component_path: Option<String>,
    pub(crate) pin: String,
    pub(crate) net: Option<String>,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) w: f64,
    pub(crate) h: f64,
    pub(crate) side: String,
    /// Plated through-hole: present on both copper layers.
    pub(crate) plated: bool,
    pub(crate) angle: f64,
    pub(crate) shape: String,
    pub(crate) roundrect_rratio: f64,
}

#[derive(Debug, Serialize)]
pub(crate) struct BoardPadsResponse {
    pub(crate) pads: Vec<BoardPadDto>,
    pub(crate) part_transforms: Vec<RenderPartTransform>,
}

/// Compact, geometry-aware board observation for manual routing clients.
#[derive(Debug, Deserialize)]
pub(crate) struct BoardRegionQuery {
    pub(crate) x_min: f64,
    pub(crate) y_min: f64,
    pub(crate) x_max: f64,
    pub(crate) y_max: f64,
    /// Comma-separated so the HTTP contract stays independent of query-array
    /// deserializer behavior.
    #[serde(default)]
    pub(crate) net_names: String,
    /// Opt into non-electrical drawings; route observation defaults to copper.
    #[serde(default)]
    pub(crate) include_graphics: bool,
    #[serde(default)]
    pub(crate) include_courtyards: bool,
    #[serde(default = "default_board_region_limit")]
    pub(crate) limit: usize,
    /// Skip this many of each kind: page n starts at `next_offset` of page n-1.
    #[serde(default)]
    pub(crate) offset: usize,
    /// The `revision` page 1 returned. A later page computed on a different
    /// board is refused, so pages from two boards are never stitched together.
    #[serde(default)]
    pub(crate) revision: Option<String>,
}

fn default_board_region_limit() -> usize {
    50
}

#[derive(Debug, Serialize)]
pub(crate) struct BoardRegionTraceDto {
    pub(crate) id: String,
    pub(crate) net: Option<String>,
    pub(crate) layer: String,
    pub(crate) width: f64,
    pub(crate) x1: f64,
    pub(crate) y1: f64,
    pub(crate) x2: f64,
    pub(crate) y2: f64,
}

#[derive(Debug, Serialize)]
pub(crate) struct BoardRegionViaDto {
    pub(crate) id: String,
    pub(crate) net: Option<String>,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) diameter: f64,
    pub(crate) drill: f64,
}

#[derive(Debug, Serialize)]
pub(crate) struct BoardRegionCourtyard {
    part_id: String,
    refdes: String,
    layer: String,
    has_plated_pads: bool,
    corners: [(f64, f64); 4],
    bounds: (f64, f64, f64, f64),
}

#[derive(Debug, Serialize)]
pub(crate) struct BoardRegionCounts {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) courtyards: Option<usize>,
    pub(crate) pads: usize,
    pub(crate) traces: usize,
    pub(crate) vias: usize,
}

#[derive(Debug, Serialize)]
pub(crate) struct BoardRegionResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) courtyards: Option<Vec<BoardRegionCourtyard>>,
    pub(crate) pads: Vec<BoardPadDto>,
    pub(crate) traces: Vec<BoardRegionTraceDto>,
    pub(crate) vias: Vec<BoardRegionViaDto>,
    pub(crate) truncated: bool,
    pub(crate) total: BoardRegionCounts,
    /// Project revision this page was read from (decimal string).
    pub(crate) revision: String,
    pub(crate) offset: usize,
    /// Pass as `offset` (with `revision`) for the next page; absent on the last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) next_offset: Option<usize>,
}

fn rect_intersects(
    [x_min, y_min, x_max, y_max]: [f64; 4],
    [left, top, right, bottom]: [f64; 4],
) -> bool {
    left <= x_max && right >= x_min && top <= y_max && bottom >= y_min
}

fn segment_intersects_rect(
    [[x1, y1], [x2, y2]]: [[f64; 2]; 2],
    [x_min, y_min, x_max, y_max]: [f64; 4],
) -> bool {
    // Liang-Barsky clipping: catches a segment that crosses the region even
    // when neither endpoint is inside it.
    let dx = x2 - x1;
    let dy = y2 - y1;
    let mut low = 0.0_f64;
    let mut high = 1.0_f64;
    for (p, q) in [
        (-dx, x1 - x_min),
        (dx, x_max - x1),
        (-dy, y1 - y_min),
        (dy, y_max - y1),
    ] {
        if p.abs() < f64::EPSILON {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                low = low.max(t);
            } else {
                high = high.min(t);
            }
        }
    }
    low <= high && low <= 1.0 && high >= 0.0
}

pub(crate) async fn inspect_board_region(
    Path(id): Path<String>,
    Query(query): Query<BoardRegionQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !query.x_min.is_finite()
        || !query.y_min.is_finite()
        || !query.x_max.is_finite()
        || !query.y_max.is_finite()
        || query.x_min > query.x_max
        || query.y_min > query.y_max
    {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ErrorResponse {
                error: "bbox must be finite and ordered".to_string(),
            }),
        )
            .into_response();
    }
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response();
    };
    let revision = crate::project_revision(project).to_string();
    if query
        .revision
        .as_ref()
        .is_some_and(|expected| *expected != revision)
    {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "board changed since the first page; inspect the region again from offset 0",
                "expected_revision": query.revision,
                "current_revision": revision,
            })),
        )
            .into_response();
    }
    let nets: BTreeSet<&str> = query
        .net_names
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    let wanted = |net: &Option<String>| {
        nets.is_empty() || net.as_deref().is_some_and(|name| nets.contains(name))
    };
    let library = state.project_footprints(project).await;
    let pads: Vec<_> = resolve_board_pads(project, &library)
        .into_iter()
        .filter(|p| {
            wanted(&p.net)
                && rect_intersects(
                    [query.x_min, query.y_min, query.x_max, query.y_max],
                    [p.bounds()[0], p.bounds()[1], p.bounds()[2], p.bounds()[3]],
                )
        })
        .map(|p| BoardPadDto {
            refdes: p.refdes,
            component_id: p.component_id,
            component_path: p.component_path,
            pin: p.pin,
            net: p.net,
            x: p.cx,
            y: p.cy,
            w: p.w,
            h: p.h,
            side: p.side,
            plated: p.plated,
            angle: p.angle,
            shape: p.shape,
            roundrect_rratio: p.roundrect_rratio,
        })
        .collect();
    let graphics = crate::common::copper_graphics::resolved(project, &library);
    let traces: Vec<_> = project
        .board
        .traces
        .iter()
        .chain(graphics.iter())
        .filter(|t| {
            (query.include_graphics || t.layer.ends_with("_copper"))
                && wanted(&t.net_name)
                && segment_intersects_rect(
                    [[t.x1, t.y1], [t.x2, t.y2]],
                    [
                        query.x_min - t.width / 2.0,
                        query.y_min - t.width / 2.0,
                        query.x_max + t.width / 2.0,
                        query.y_max + t.width / 2.0,
                    ],
                )
        })
        .map(|t| BoardRegionTraceDto {
            id: t.id.clone(),
            net: t.net_name.clone(),
            layer: t.layer.clone(),
            width: t.width,
            x1: t.x1,
            y1: t.y1,
            x2: t.x2,
            y2: t.y2,
        })
        .collect();
    let vias: Vec<_> = project
        .board
        .vias
        .iter()
        .filter(|v| {
            wanted(&v.net_name) && {
                let cx = v.x.clamp(query.x_min, query.x_max);
                let cy = v.y.clamp(query.y_min, query.y_max);
                (v.x - cx).hypot(v.y - cy) <= v.diameter / 2.0
            }
        })
        .map(|v| BoardRegionViaDto {
            id: v.id.clone(),
            net: v.net_name.clone(),
            x: v.x,
            y: v.y,
            diameter: v.diameter,
            drill: v.drill,
        })
        .collect();
    // Placement obstacles have no net. Include the entire native DRC envelope
    // even when no pad of the part lies inside the requested region.
    let courtyards = query.include_courtyards.then(|| {
        project
            .board
            .parts
            .iter()
            .filter_map(|part| {
                let geometry = resolve_part_geometry(&part.footprint_ref, &library)?;
                let corners = resolved_courtyard_corners(part, &geometry);
                let bounds = courtyard_bounds(&corners);
                rect_intersects(
                    [query.x_min, query.y_min, query.x_max, query.y_max],
                    bounds.into(),
                )
                .then(|| BoardRegionCourtyard {
                    part_id: part.id.clone(),
                    refdes: part.refdes.clone(),
                    layer: part.layer.clone(),
                    has_plated_pads: geometry.pads.iter().any(|pad| pad.plated),
                    bounds,
                    corners,
                })
            })
            .collect::<Vec<_>>()
    });
    let total = BoardRegionCounts {
        courtyards: courtyards.as_ref().map(Vec::len),
        pads: pads.len(),
        traces: traces.len(),
        vias: vias.len(),
    };
    let limit = query.limit.min(200);
    let offset = query.offset;
    // Preserve every kind in dense regions: `limit` is a per-kind cap, not a
    // single response budget consumed by pads before copper is visible.
    let end = offset.saturating_add(limit);
    let truncated = total.pads > end
        || total.traces > end
        || total.vias > end
        || total.courtyards.unwrap_or(0) > end;
    (
        StatusCode::OK,
        Json(BoardRegionResponse {
            courtyards: courtyards.map(|rows| rows.into_iter().skip(offset).take(limit).collect()),
            pads: pads.into_iter().skip(offset).take(limit).collect(),
            traces: traces.into_iter().skip(offset).take(limit).collect(),
            vias: vias.into_iter().skip(offset).take(limit).collect(),
            truncated,
            total,
            revision,
            offset,
            next_offset: truncated.then_some(end),
        }),
    )
        .into_response()
}

pub(crate) async fn get_board_pads(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {}", id),
            }),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    let pads = resolve_board_pads(project, &library)
        .into_iter()
        .map(|p| BoardPadDto {
            refdes: p.refdes,
            component_id: p.component_id,
            component_path: p.component_path,
            pin: p.pin,
            net: p.net,
            x: p.cx,
            y: p.cy,
            w: p.w,
            h: p.h,
            side: p.side,
            plated: p.plated,
            angle: p.angle,
            shape: p.shape,
            roundrect_rratio: p.roundrect_rratio,
        })
        .collect();
    (
        StatusCode::OK,
        Json(BoardPadsResponse {
            pads,
            part_transforms: resolved_part_transforms(project, &library),
        }),
    )
        .into_response()
}

