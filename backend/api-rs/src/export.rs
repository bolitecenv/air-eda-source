// BOM / netlist / Gerber + Excellon export handlers and helpers.
mod submission;
use crate::auth::State;
use crate::auto_router::{copper_layers, layer_index};
use crate::board::build_board_render_model;
#[cfg(test)]
use crate::board::{PourKnockout, RenderPour};
use crate::common::footprint::*;
use crate::common::geometry::*;
use crate::common::pour_geometry::{contour_area2, filled_pour_shapes, output_coord};
use crate::{AppState, ComponentFootprint, ErrorResponse};
use axum::{
    extract::{Path, Query},
    http::{header, StatusCode},
    response::IntoResponse,
    Json,
};
use core_rs::*;
use i_overlay::{
    core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule},
    i_float::int::point::IntPoint,
    i_shape::int::shape::{IntShape, IntShapes},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Serialize)]
pub(crate) struct BomRow {
    pub(crate) value: String,
    pub(crate) footprint: String,
    pub(crate) quantity: usize,
    pub(crate) references: Vec<String>,
}

fn hierarchy_export_view(project: &Project) -> Project {
    let mut project = project.clone();
    // A hierarchy-native project may deliberately have an empty legacy top
    // projection while its top module contains instances. Only fold a populated
    // legacy view back into the module; otherwise it would erase that module.
    if !project.schematic.components.is_empty() || !project.schematic.nets.is_empty() {
        project.schematic.synchronize_top_module_from_legacy_view();
    }
    project
}

/// PCB edge fingers are copper features. Only an explicit library role
/// suppresses assembly data; ordinary plug-in connectors still need paste.
pub(crate) fn is_edge_contact(project: &Project, footprint: &str) -> bool {
    project.library.footprints.get(footprint)
        .and_then(|fp| fp.get("fabrication_role"))
        .and_then(serde_json::Value::as_str) == Some("edge_contact")
}

fn occurrence_refdes_chain(component: &ExpandedComponent) -> String {
    let mut chain: Vec<&str> = component
        .instance_chain
        .iter()
        .map(|instance| instance.refdes.as_str())
        .collect();
    chain.push(component.refdes.as_str());
    chain.join("/")
}

fn occurrence_reference(component: &ExpandedComponent) -> String {
    format!(
        "{} ({})",
        occurrence_refdes_chain(component),
        component.component_path
    )
}

/// Group components by (value, footprint) into BOM lines, sorted for stable output.
pub(crate) fn build_bom_rows(project: &Project) -> Vec<BomRow> {
    use std::collections::BTreeMap;
    let project = hierarchy_export_view(project);
    let mut grouped: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for component in expand_components(&project.schematic).components {
        if is_edge_contact(&project, component.footprint_ref.as_deref().unwrap_or_default()) {
            continue;
        }
        let value = if component.value.trim().is_empty() {
            "N/A".to_string()
        } else {
            component.value.trim().to_string()
        };
        let footprint = component
            .footprint_ref
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("N/A")
            .to_string();
        grouped
            .entry((value, footprint))
            .or_default()
            .push(occurrence_reference(&component));
    }
    grouped
        .into_iter()
        .map(|((value, footprint), mut references)| {
            references.sort();
            BomRow {
                quantity: references.len(),
                references,
                value,
                footprint,
            }
        })
        .collect()
}

pub(crate) fn csv_escape(field: &str) -> String {
    if field.contains(',') || field.contains('"') || field.contains('\n') {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

pub(crate) fn generate_bom_csv(project: &Project) -> String {
    // Keep legacy columns unchanged unless a product identity was supplied.
    let info = &project.info;
    let extra = !info.product_number.is_empty() || !info.revision.is_empty();
    let cell = |v: &str| {
        if v.trim_start().starts_with(['=', '+', '-', '@']) {
            csv_escape(&format!("'{v}"))
        } else {
            csv_escape(v)
        }
    };
    let mut out = String::from("References,Value,Footprint,Quantity");
    let suffix = if extra {
        out.push_str(",ProductNumber,Revision");
        format!(",{},{}", cell(&info.product_number), cell(&info.revision))
    } else {
        String::new()
    };
    out.push('\n');
    for row in build_bom_rows(project) {
        let references = row.references.join(" ");
        out.push_str(&format!(
            "{},{},{},{}{suffix}\n",
            csv_escape(&references),
            csv_escape(&row.value),
            csv_escape(&row.footprint),
            row.quantity
        ));
    }
    out
}

/// One placed part in the exact Gerber coordinate frame (mm, Y up).
#[derive(Debug, Clone)]
pub(crate) struct PlacementRow {
    pub(crate) refdes: String,
    pub(crate) value: String,
    pub(crate) footprint_ref: String,
    pub(crate) component_path: Option<ComponentInstancePath>,
    /// Footprint body centre.
    pub(crate) x_mm: f64,
    pub(crate) y_mm: f64,
    pub(crate) bottom: bool,
    /// CCW in the Gerber frame, on both sides.
    pub(crate) rotation: f64,
    pub(crate) mirrored: bool,
    /// Pad "1" (or the first pad when none is numbered 1), same frame.
    pub(crate) pin1_mm: Option<(String, f64, f64)>,
}

pub(crate) fn normalize_zero(value: f64) -> f64 {
    if value.is_finite() && value.abs() < 1e-9 {
        0.0
    } else {
        value
    }
}

/// Footprint body centres in the exact Gerber coordinate frame (mm, Y up).
/// Rotation is CCW in that frame; `mirrored` separately records local X flip.
/// Bottom-side XY stays in the common top view: it is not reflected again.
pub(crate) fn placement_rows(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Result<Vec<PlacementRow>, String> {
    let (rows, _) = placement_rows_with_options(project, library, false)?;
    Ok(rows)
}

pub(crate) fn placement_rows_with_options(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    allow_unresolved: bool,
) -> Result<(Vec<PlacementRow>, Vec<String>), String> {
    use std::collections::BTreeMap;

    let project = hierarchy_export_view(project);
    let components: BTreeMap<_, _> = expand_components(&project.schematic)
        .components
        .into_iter()
        .map(|component| (component.component_path.clone(), component))
        .collect();
    let mut parts: Vec<_> = project.board.parts.iter().collect();
    parts.sort_by(|left, right| left.refdes.cmp(&right.refdes).then(left.id.cmp(&right.id)));

    let bounds = export_bounds(
        &crate::common::copper_graphics::physical_board(&project, library),
        &collect_part_pad_flashes(&project, library),
    );
    let to_mm = |x: f64, y: f64| {
        (
            normalize_zero((x - bounds.min_x + 50.0) / 10.0),
            normalize_zero((bounds.max_y + 50.0 - y) / 10.0),
        )
    };
    let mut rows = Vec::new();
    let mut unresolved = Vec::new();
    for part in parts {
        if is_edge_contact(&project, &part.footprint_ref) {
            continue;
        }
        let component_path = board_part_component_path(part).ok();
        let component = component_path
            .as_ref()
            .and_then(|path| components.get(path));
        let value = component
            .map(|component| component.value.as_str())
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("N/A");
        let refdes = component
            .map(occurrence_refdes_chain)
            .unwrap_or_else(|| part.refdes.clone());
        let is_bottom = part.layer == "back" || part.flipped;
        let Some(geometry) = resolve_part_geometry(&part.footprint_ref, library) else {
            let msg = format!(
                "Unresolved placement footprint {} ({})",
                part.footprint_ref, part.refdes
            );
            if allow_unresolved {
                unresolved.push(msg);
                continue;
            }
            return Err(msg);
        };
        let body = &geometry.body;
        if ![
            part.x,
            part.y,
            part.rotation,
            geometry.width,
            geometry.height,
            body.x,
            body.y,
            body.width,
            body.height,
        ]
        .iter()
        .all(|v| v.is_finite())
            || geometry.width <= 0.0
            || geometry.height <= 0.0
            || body.width <= 0.0
            || body.height <= 0.0
        {
            let msg = format!("Invalid placement geometry for {}", part.refdes);
            if allow_unresolved {
                unresolved.push(msg);
                continue;
            }
            return Err(msg);
        }
        let (cx, cy) = transform_footprint_point(
            geometry.width,
            geometry.height,
            part.rotation,
            part.flipped,
            body.x + body.width / 2.0,
            body.y + body.height / 2.0,
        );
        let (x_mm, y_mm) = to_mm(part.x + cx, part.y + cy);
        let pin1 = geometry
            .pads
            .iter()
            .find(|pad| pad.pin.trim() == "1")
            .or_else(|| geometry.pads.first())
            .map(|pad| {
                let (px, py) = transform_footprint_point(
                    geometry.width,
                    geometry.height,
                    part.rotation,
                    part.flipped,
                    pad.cx,
                    pad.cy,
                );
                let (x, y) = to_mm(part.x + px, part.y + py);
                (pad.pin.clone(), x, y)
            });
        rows.push(PlacementRow {
            refdes,
            value: value.to_string(),
            footprint_ref: part.footprint_ref.clone(),
            component_path,
            x_mm,
            y_mm,
            bottom: is_bottom,
            rotation: normalize_zero((-part.rotation).rem_euclid(360.0)),
            mirrored: part.flipped,
            pin1_mm: pin1,
        });
    }
    Ok((rows, unresolved))
}

/// Generic assembly-review CSV over `placement_rows`; not machine feeder data.
pub(crate) fn generate_placement_csv(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Result<String, String> {
    let mut out =
        String::from("refdes,value,footprint,x_mm,y_mm,side,rotation,component_path,mirrored\n");
    for row in placement_rows(project, library)? {
        out.push_str(&format!(
            "{},{},{},{:.4},{:.4},{},{:.4},{},{}\n",
            csv_escape(&row.refdes),
            csv_escape(&row.value),
            csv_escape(&row.footprint_ref),
            normalize_zero(row.x_mm),
            normalize_zero(row.y_mm),
            if row.bottom { "bottom" } else { "top" },
            normalize_zero(row.rotation),
            csv_escape(
                &row.component_path
                    .map(|path| path.to_string())
                    .unwrap_or_default()
            ),
            row.mirrored,
        ));
    }
    Ok(out)
}

/// JLCPCB Pick-and-Place CPL CSV with resolved package zero-angle offsets
/// and flattened designators.
pub(crate) fn generate_jlcpcb_cpl_csv(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    flatten_refdes: bool,
) -> Result<String, String> {
    let rows = placement_rows(project, library)?;
    let expanded = expand_components(&hierarchy_export_view(project).schematic);
    let physical: Vec<_> = expanded
        .components
        .into_iter()
        .filter(|c| !c.refdes.starts_with('#'))
        .collect();
    let designators =
        crate::routes::sourcing::resolve_assembly_designators(&physical, flatten_refdes, false)?;
    let sourcing = project.sourcing.as_ref();
    let reviews = sourcing
        .map(|plan| plan.rotation_reviews.as_slice())
        .unwrap_or(&[]);

    let mut lines: Vec<(String, f64, f64, &'static str, f64)> = Vec::new();
    for row in rows {
        let selection = row
            .component_path
            .as_ref()
            .and_then(|path| sourcing.and_then(|plan| plan.selections.get(path)));
        if let Some(sel) = selection {
            if matches!(
                sel.method,
                core_rs::model::AssemblyMethod::Hand
                    | core_rs::model::AssemblyMethod::NotAssembled
            ) {
                continue;
            }
        }
        let designator = row
            .component_path
            .as_ref()
            .and_then(|path| designators.map.get(path).cloned())
            .unwrap_or_else(|| row.refdes.clone());
        let candidate_id = selection.and_then(|sel| sel.candidate_id.as_deref());
        let geom = resolve_part_geometry(&row.footprint_ref, library);
        let orient = crate::jlcpcb_orientation::resolve_orientation(
            candidate_id,
            &row.footprint_ref,
            geom.as_ref(),
            reviews,
        );
        let cpl_rot = normalize_zero((row.rotation + f64::from(orient.offset_deg)).rem_euclid(360.0));
        let layer = if row.bottom { "Bottom" } else { "Top" };
        lines.push((
            designator,
            normalize_zero(row.x_mm),
            normalize_zero(row.y_mm),
            layer,
            cpl_rot,
        ));
    }
    lines.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = String::from("Designator,Mid X,Mid Y,Layer,Rotation\r\n");
    for (designator, x_mm, y_mm, layer, rot) in lines {
        out.push_str(&format!(
            "{},{:.4},{:.4},{},{:.2}\r\n",
            csv_escape(&designator),
            x_mm,
            y_mm,
            layer,
            rot
        ));
    }
    Ok(out)
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct PlacementExportQuery {
    #[serde(default)]
    pub(crate) target: Option<String>,
    #[serde(default)]
    pub(crate) flatten_refdes: Option<bool>,
}

#[derive(Debug, Serialize)]
pub(crate) struct PlacementExportResponse {
    pub(crate) filename: String,
    pub(crate) content: String,
    pub(crate) schema_version: u32,
    pub(crate) coordinate_system: serde_json::Value,
}

pub(crate) async fn export_placement(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<PlacementExportQuery>,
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

    let is_jlcpcb = query
        .target
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("jlcpcb"));
    let content = if is_jlcpcb {
        generate_jlcpcb_cpl_csv(project, &library, query.flatten_refdes.unwrap_or(true))
    } else {
        generate_placement_csv(project, &library)
    };
    let content = match content {
        Ok(content) => content,
        Err(error) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response()
        }
    };
    let bounds = export_bounds(
        &crate::common::copper_graphics::physical_board(project, &library),
        &collect_part_pad_flashes(project, &library),
    );
    let (filename, rotation_note, machine_ready) = if is_jlcpcb {
        (
            format!("{}-CPL-JLCPCB.csv", project.id),
            "CCW in common Gerber XY, plus verified/cached/heuristic JLCPCB zero-angle offset",
            true,
        )
    } else {
        (
            format!("{}-placement.csv", project.id),
            "CCW in common Gerber XY, -canvas_rotation modulo 360, on both sides",
            false,
        )
    };
    (
        StatusCode::OK,
        Json(PlacementExportResponse {
            filename,
            content,
            schema_version: 2,
            coordinate_system: serde_json::json!({
                "units": "mm", "frame": "same as Gerber export", "x_axis": "right", "y_axis": "up",
                "origin_canvas": [bounds.min_x-50.0, bounds.max_y+50.0],
                "centre": "resolved footprint body centre after mirror and rotation",
                "rotation": rotation_note,
                "mirrored": "local X reflection before rotation; separately recorded in CSV",
                "bottom_xy": "common top-view frame; not reflected a second time",
                "target": if is_jlcpcb { "jlcpcb" } else { "generic" },
                "machine_ready": machine_ready,
                "note": "Verify each package zero angle and machine/fabricator convention before assembly",
            }),
        }),
    )
        .into_response()
}

fn svg_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Deterministic assembly-review drawing. It intentionally contains no release
/// claim: it is a placement review aid, not a fabrication or assembly approval.
pub(crate) fn generate_assembly_svg(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> String {
    use std::collections::BTreeMap;

    let project = hierarchy_export_view(project);
    let components: BTreeMap<_, _> = expand_components(&project.schematic)
        .components
        .into_iter()
        .map(|component| (component.component_path.clone(), component))
        .collect();
    let mut parts: Vec<_> = project.board.parts.iter().collect();
    parts.sort_by(|left, right| {
        let left_key = board_part_component_path(left)
            .ok()
            .and_then(|path| components.get(&path))
            .map(occurrence_refdes_chain)
            .unwrap_or_else(|| left.refdes.clone());
        let right_key = board_part_component_path(right)
            .ok()
            .and_then(|path| components.get(&path))
            .map(occurrence_refdes_chain)
            .unwrap_or_else(|| right.refdes.clone());
        left_key.cmp(&right_key).then(left.id.cmp(&right.id))
    });

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut add_bounds = |x: f64, y: f64| {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    };
    if let Some(profile) = &project.board.outline {
        for point in profile.polygon().unwrap_or_default() {
            add_bounds(point[0], point[1]);
        }
    }
    for trace in project
        .board
        .traces
        .iter()
        .filter(|trace| trace.layer == "board_outline")
    {
        add_bounds(trace.x1, trace.y1);
        add_bounds(trace.x2, trace.y2);
    }
    for part in &parts {
        let (x0, y0, x1, y1) = part_world_bbox(part, library).unwrap_or((
            part.x,
            part.y,
            part.x + 20.0,
            part.y + 20.0,
        ));
        add_bounds(x0, y0);
        add_bounds(x1, y1);
    }
    if !min_x.is_finite() {
        min_x = 0.0;
        min_y = 0.0;
        max_x = 100.0;
        max_y = 100.0;
    }
    let margin = 40.0;
    let view_x = min_x - margin;
    let view_y = min_y - margin;
    let view_w = (max_x - min_x).max(1.0) + margin * 2.0;
    let view_h = (max_y - min_y).max(1.0) + margin * 2.0 + 26.0;
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{view_x:.2} {view_y:.2} {view_w:.2} {view_h:.2}\">\n<style>.outline{{fill:none;stroke:#111;stroke-width:2}}.top{{fill:#dbeafe;stroke:#2563eb;stroke-width:1}}.bottom{{fill:#ffedd5;stroke:#ea580c;stroke-width:1;stroke-dasharray:3 2}}.pin1-board{{fill:#2563eb;stroke:#fff;stroke-width:0.4}}.pin1-jlcpcb{{fill:#dc2626;stroke:#fff;stroke-width:0.4}}.pin1-mismatch{{stroke:#dc2626;stroke-width:0.8;stroke-dasharray:2 1}}text{{font-family:monospace;font-size:7px;fill:#111}}.legend{{font-size:8px}}</style>\n"
    );
    svg.push_str("<g id=\"board-outline\">\n");
    if let Some(profile) = &project.board.outline {
        if let Ok(path) = profile.svg_path() {
            svg.push_str(&format!("<path class=\"outline\" d=\"{path}\"/>\n"));
        }
    }

    let mut outline: Vec<_> = project
        .board
        .traces
        .iter()
        .filter(|trace| trace.layer == "board_outline")
        .collect();
    outline.sort_by(|left, right| left.id.cmp(&right.id));
    for trace in outline {
        svg.push_str(&format!(
            "<line class=\"outline\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\"/>\n",
            trace.x1, trace.y1, trace.x2, trace.y2
        ));
    }
    svg.push_str("</g>\n<g id=\"parts\">\n");
    let sourcing = project.sourcing.as_ref();
    let reviews = sourcing
        .map(|plan| plan.rotation_reviews.as_slice())
        .unwrap_or(&[]);
    for part in parts {
        let path_obj = board_part_component_path(part).ok();
        let component = path_obj.as_ref().and_then(|path| components.get(path));
        let refdes = component
            .map(occurrence_refdes_chain)
            .unwrap_or_else(|| part.refdes.clone());
        let path = path_obj
            .as_ref()
            .map(|path| path.to_string())
            .unwrap_or_default();
        let (x0, y0, x1, y1) = part_world_bbox(part, library).unwrap_or((
            part.x,
            part.y,
            part.x + 20.0,
            part.y + 20.0,
        ));
        let (width, height) = (x1 - x0, y1 - y0);
        let bottom = part.layer == "back" || part.flipped;
        let side = if bottom { "bottom" } else { "top" };

        let selection = path_obj
            .as_ref()
            .and_then(|p| sourcing.and_then(|plan| plan.selections.get(p)));
        let candidate_id = selection.and_then(|s| s.candidate_id.as_deref());
        let geom = resolve_part_geometry(&part.footprint_ref, library);
        let orient = crate::jlcpcb_orientation::resolve_orientation(
            candidate_id,
            &part.footprint_ref,
            geom.as_ref(),
            reviews,
        );
        let mut pin1_overlay = String::new();
        if let Some(geometry) = &geom {
            if let Some(pad1) = geometry
                .pads
                .iter()
                .find(|p| p.pin.trim() == "1")
                .or_else(|| geometry.pads.first())
            {
                let (bcx, bcy) = transform_footprint_point(
                    geometry.width,
                    geometry.height,
                    part.rotation,
                    part.flipped,
                    geometry.body.x + geometry.body.width / 2.0,
                    geometry.body.y + geometry.body.height / 2.0,
                );
                let (px, py) = transform_footprint_point(
                    geometry.width,
                    geometry.height,
                    part.rotation,
                    part.flipped,
                    pad1.cx,
                    pad1.cy,
                );
                let board_p1x = part.x + px;
                let board_p1y = part.y + py;
                pin1_overlay.push_str(&format!(
                    "<circle class=\"pin1-board\" cx=\"{board_p1x:.2}\" cy=\"{board_p1y:.2}\" r=\"1.4\"/>"
                ));

                // Compute predicted JLCPCB Pin 1 in canvas coordinates when EasyEDA
                // geometry is cached (or when human-verified).
                let predicted_jlc = candidate_id
                    .and_then(crate::jlcpcb_orientation::load_cached_easyeda_footprint)
                    .and_then(|cache| {
                        let p1 = cache
                            .pads
                            .iter()
                            .find(|p| p.pin.trim().eq_ignore_ascii_case("1"))
                            .or_else(|| {
                                cache
                                    .pads
                                    .iter()
                                    .find(|p| p.pin.trim().eq_ignore_ascii_case("A1"))
                            })
                            .or_else(|| cache.pads.first())?;
                        let n = cache.pads.len() as f64;
                        let mx = cache.pads.iter().map(|p| p.x_mm).sum::<f64>() / n;
                        let my = cache.pads.iter().map(|p| p.y_mm).sum::<f64>() / n;
                        let (vx, vy) = (p1.x_mm - mx, p1.y_mm - my);
                        let cpl_rot_rad = ((-part.rotation).rem_euclid(360.0)
                            + f64::from(orient.offset_deg))
                        .rem_euclid(360.0)
                        .to_radians();
                        let (s, c) = cpl_rot_rad.sin_cos();
                        let rx_mm = vx * c - vy * s;
                        let ry_mm = vx * s + vy * c;
                        Some((part.x + bcx + rx_mm * 10.0, part.y + bcy - ry_mm * 10.0))
                    })
                    .or_else(|| {
                        if orient.verified {
                            Some((board_p1x, board_p1y))
                        } else {
                            None
                        }
                    });
                if let Some((jx, jy)) = predicted_jlc {
                    if (jx - board_p1x).hypot(jy - board_p1y) > 2.0 {
                        pin1_overlay.push_str(&format!(
                            "<line class=\"pin1-mismatch\" x1=\"{board_p1x:.2}\" y1=\"{board_p1y:.2}\" x2=\"{jx:.2}\" y2=\"{jy:.2}\"/>"
                        ));
                    }
                    pin1_overlay.push_str(&format!(
                        "<circle class=\"pin1-jlcpcb\" cx=\"{jx:.2}\" cy=\"{jy:.2}\" r=\"1.0\"/>"
                    ));
                }
            }
        }

        svg.push_str(&format!(
            "<g class=\"{side}\" data-refdes=\"{}\" data-component-path=\"{}\" data-side=\"{side}\" data-orientation-source=\"{}\" data-cpl-offset=\"{}\"><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{width:.2}\" height=\"{height:.2}\"/><circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"1.5\"/>{pin1_overlay}<text x=\"{:.2}\" y=\"{:.2}\">{}</text></g>\n",
            svg_escape(&refdes),
            svg_escape(&path),
            orient.source.as_str(),
            orient.offset_deg,
            x0,
            y0,
            x0 + width / 2.0,
            y0 + height / 2.0,
            x0,
            y0 - 2.0,
            svg_escape(&refdes)
        ));
    }
    svg.push_str("</g>\n");
    svg.push_str(&format!(
        "<g id=\"legend\"><text class=\"legend\" x=\"{:.2}\" y=\"{:.2}\">Assembly review only — units: canvas (10 = 1 mm); X right, Y down; blue=top, orange dashed=bottom; blue dot=board Pin1, red dot=JLCPCB Pin1; labels are hierarchical refdes chains.</text></g>\n</svg>\n",
        view_x, max_y + margin + 16.0
    ));
    svg
}

#[derive(Debug, Serialize)]
pub(crate) struct AssemblyExportResponse {
    pub(crate) filename: String,
    pub(crate) svg: String,
}

pub(crate) async fn export_assembly(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("project not found: {id}"),
            }),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    (
        StatusCode::OK,
        Json(AssemblyExportResponse {
            filename: format!("{}-assembly.svg", project.id),
            svg: generate_assembly_svg(project, &library),
        }),
    )
        .into_response()
}

/// A readable text netlist: component list plus every net with its resolved pins.
pub(crate) fn generate_netlist_text(project: &Project) -> String {
    let project = hierarchy_export_view(project);
    let components = expand_components(&project.schematic).components;
    let entries = build_netlist_json(&project);

    let mut out = String::new();
    out.push_str(&format!(
        "AIR-eda Netlist\nProject: {} ({})\n\n",
        project.name, project.id
    ));

    out.push_str(&format!("Components ({}):\n", components.len()));
    let mut components: Vec<_> = components.iter().collect();
    components.sort_by_key(|a| occurrence_reference(a));
    for component in components {
        let value = if component.value.trim().is_empty() {
            "-"
        } else {
            component.value.trim()
        };
        let footprint = component
            .footprint_ref
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("-");
        out.push_str(&format!(
            "  {}\t{}\t{}\n",
            occurrence_reference(component),
            value,
            footprint
        ));
    }
    out.push('\n');

    out.push_str(&format!("Nets ({}):\n", entries.len()));
    for net in entries {
        out.push_str(&format!("  {}:\n", net.name));
        for pin in net.resolved_pins {
            out.push_str(&format!("    {}\t({})\n", pin.label, pin.token));
        }
    }
    out
}

#[derive(Debug, Deserialize)]
pub(crate) struct BomExportQuery {
    pub(crate) format: Option<String>,
}

pub(crate) async fn export_bom(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<BomExportQuery>,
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

    if query.format.as_deref() == Some("json") {
        return (StatusCode::OK, Json(build_bom_rows(project))).into_response();
    }

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"bom.csv\"",
            ),
        ],
        generate_bom_csv(project),
    )
        .into_response()
}

pub(crate) async fn export_netlist(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<BomExportQuery>,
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

    if query.format.as_deref() == Some("json") {
        return (StatusCode::OK, Json(build_netlist_json(project))).into_response();
    }

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"netlist.txt\"",
            ),
        ],
        generate_netlist_text(project),
    )
        .into_response()
}

/// Structured netlist for the web editor's Netlist panel. The editor no longer
/// re-derives the list from the schematic; it draws exactly what the backend
/// stores, so the on-screen list and the exported file always agree.
#[derive(Debug, Serialize)]
pub(crate) struct NetlistPinDto {
    pub(crate) token: String,
    pub(crate) component_id: String,
    pub(crate) refdes: String,
    pub(crate) value: String,
    pub(crate) pin_number: String,
    pub(crate) label: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct NetlistEntryDto {
    pub(crate) name: String,
    pub(crate) pin_count: usize,
    pub(crate) resolved_pins: Vec<NetlistPinDto>,
    pub(crate) connections: Vec<NetlistConnectionDto>,
}

#[derive(Debug, Serialize)]
pub(crate) struct NetlistConnectionDto {
    pub(crate) from: String,
    pub(crate) to: String,
}

pub(crate) fn build_netlist_json(project: &Project) -> Vec<NetlistEntryDto> {
    let project = hierarchy_export_view(project);
    let components: HashMap<_, _> = expand_components(&project.schematic)
        .components
        .into_iter()
        .map(|component| (component.component_path.clone(), component))
        .collect();
    let mut nets: std::collections::BTreeMap<String, Vec<(ComponentInstancePath, String)>> =
        std::collections::BTreeMap::new();
    for (token, net) in resolve_schematic_pin_nets(&project) {
        let Some((path, pin)) = token.rsplit_once(':') else {
            continue;
        };
        let Ok(path) = ComponentInstancePath::parse(path) else {
            continue;
        };
        nets.entry(net).or_default().push((path, pin.to_string()));
    }

    nets.into_iter()
        .map(|(name, mut pins)| {
            pins.sort();
            let resolved_pins: Vec<_> = pins
                .into_iter()
                .map(|(path, pin_number)| {
                    let component = components.get(&path);
                    let refdes = component
                        .map(occurrence_reference)
                        .unwrap_or_else(|| format!("UNKNOWN ({path})"));
                    let value = component
                        .map(|component| component.value.clone())
                        .unwrap_or_default();
                    NetlistPinDto {
                        token: format!("{path}:{pin_number}"),
                        component_id: path.to_string(),
                        refdes: refdes.clone(),
                        value,
                        pin_number: pin_number.clone(),
                        label: format!("{refdes}.pin{pin_number}"),
                    }
                })
                .collect();
            let connections = resolved_pins
                .windows(2)
                .map(|pair| NetlistConnectionDto {
                    from: pair[0].label.clone(),
                    to: pair[1].label.clone(),
                })
                .collect();
            NetlistEntryDto {
                name,
                pin_count: resolved_pins.len(),
                resolved_pins,
                connections,
            }
        })
        .collect()
}

// ── Export: Gerber (RS-274X) + Excellon drill ────────────────────────
//
// A minimal but structurally valid fabrication output: every copper layer
// (traces + pours + part pads + vias), masks, silkscreens, board outline, and
// a plated drill file (vias + PTH pads) plus an NPTH drill file for
// non-plated holes, which carry no copper. Canvas units (10 px = 1 mm) are
// converted to mm; Y is flipped so the output is right-side up. Files carry
// X2 attributes and Protel extensions so fabs identify every layer.
// Limitation: pad-level rotation is approximated by swapping w/h for 90/270
// part rotation.

pub(crate) struct GerberLine {
    pub(crate) x1: f64,
    pub(crate) y1: f64,
    pub(crate) x2: f64,
    pub(crate) y2: f64,
    pub(crate) width: f64,
}

/// Aperture-dictionary + command accumulator for one Gerber layer.
pub(crate) struct GerberLayerBuilder {
    pub(crate) aperture_defs: Vec<String>,
    pub(crate) aperture_codes: HashMap<String, usize>,
    pub(crate) body: String,
    macro_defs: Vec<String>,
    aperture_function: Option<&'static str>,
}

impl GerberLayerBuilder {
    pub(crate) fn new() -> Self {
        Self {
            aperture_defs: Vec::new(),
            aperture_codes: HashMap::new(),
            body: String::new(),
            macro_defs: Vec::new(),
            aperture_function: None,
        }
    }

    pub(crate) fn aperture(&mut self, def: &str) -> usize {
        // Equal geometry with different manufacturing functions MUST NOT share
        // an aperture (Gerber 2026.05, section 5.6.10).
        let key = format!("{}|{}", self.aperture_function.unwrap_or(""), def);
        if let Some(code) = self.aperture_codes.get(&key) {
            return *code;
        }
        let code = 10 + self.aperture_codes.len();
        self.aperture_codes.insert(key, code);
        // Materialize rounded rectangles before writing the file. Some CAM
        // readers render the parameterized RoundRect template differently from
        // a standards-based parser. Use unique names and literal primitive
        // dimensions so the receiving CAM need not evaluate macro expressions
        // or recognize a vendor's named-template parameter convention.
        let materialized;
        let def = if let Some(dimensions) = def.strip_prefix("RoundRect,") {
            let values: Vec<f64> = dimensions
                .split('X')
                .map(|v| v.parse().expect("internal rounded rectangle dimension"))
                .collect();
            let (w, h, r) = (values[0], values[1], values[2]);
            let name = format!("AIR_RR{}", code);
            let mut definition = format!("%AM{}*\n", name);
            definition.push_str(&format!("21,1,{:.5},{:.5},0,0,0*\n", w - 2.0 * r, h));
            definition.push_str(&format!("21,1,{:.5},{:.5},0,0,0*\n", w, h - 2.0 * r));
            for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
                definition.push_str(&format!(
                    "1,1,{:.5},{:.5},{:.5},0*\n",
                    2.0 * r,
                    sx * (w / 2.0 - r),
                    sy * (h / 2.0 - r)
                ));
            }
            definition.push('%');
            self.macro_defs.push(definition);
            materialized = name;
            materialized.as_str()
        } else {
            def
        };
        self.aperture_defs.push(match self.aperture_function {
            Some(function) => format!(
                "%TA.AperFunction,{}*%\n%ADD{}{}*%\n%TD.AperFunction*%",
                function, code, def
            ),
            None => format!("%ADD{}{}*%", code, def),
        });
        code
    }

    fn copper_metadata(
        &mut self,
        function: Option<&'static str>,
        net: Option<&str>,
        pin: Option<(&str, &str)>,
    ) {
        // Clear both object and region attributes between physical objects.
        // In particular, never let a component pin leak onto a later via.
        self.body.push_str("%TD*%\n");
        self.aperture_function = function;
        if let Some(function) = function {
            self.body
                .push_str(&format!("%TA.AperFunction,{}*%\n", function));
        }
        if let Some(net) = net {
            self.body
                .push_str(&format!("%TO.N,{}*%\n", gerber_field(net)));
        }
        if let Some((refdes, pin)) = pin {
            self.body.push_str(&format!(
                "%TO.P,{},{}*%\n",
                gerber_field(refdes),
                gerber_field(pin)
            ));
        }
    }

    /// `file_function`/`polarity` are the Gerber X2 `.FileFunction` and
    /// `.FilePolarity` values. Fabs (JLCPCB included) identify each file's
    /// layer from them; without them inner layers get dropped or misordered.
    pub(crate) fn render(&self, layer_name: &str, file_function: &str, polarity: &str) -> String {
        let mut out = String::new();
        out.push_str(&format!("G04 AIR-eda {} *\n", layer_name));
        out.push_str(concat!(
            "%TF.GenerationSoftware,AIR-eda,AIR-eda,",
            env!("CARGO_PKG_VERSION"),
            "*%\n"
        ));
        out.push_str("%TF.SameCoordinates,Original*%\n");
        out.push_str(&format!("%TF.FileFunction,{}*%\n", file_function));
        out.push_str(&format!("%TF.FilePolarity,{}*%\n", polarity));
        out.push_str("%FSLAX34Y34*%\n%MOMM*%\n%LPD*%\n");
        for definition in &self.macro_defs {
            out.push_str(definition);
            out.push('\n');
        }
        for def in &self.aperture_defs {
            out.push_str(def);
            out.push('\n');
        }
        out.push_str("G01*\n");
        out.push_str(&self.body);
        out.push_str("M02*\n");
        out
    }
}

/// Attribute field escaping, Gerber 2026.05 section 3.4. Printable ASCII also
/// keeps comment attributes safe in legacy Excellon readers.
fn gerber_field(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_ascii_graphic() && !matches!(ch, '%' | '*' | ',' | '\\') || ch == ' ' {
            out.push(ch);
        } else if (ch as u32) <= 0xffff {
            out.push_str(&format!("\\u{:04X}", ch as u32));
        } else {
            out.push_str(&format!("\\U{:08X}", ch as u32));
        }
    }
    out
}

/// An explicit export option, never inferred from free-form project notes or
/// from a via overlapping a pad. Applies to BoardVia objects only, not PTH pads.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GerberViaProcess {
    EpoxyFilledCapped,
}

#[derive(Debug, Clone)]
pub(crate) struct PasteAperture {
    pub(crate) cx: f64,
    pub(crate) cy: f64,
    pub(crate) w: f64,
    pub(crate) h: f64,
    pub(crate) shape: String,
    pub(crate) roundrect_rratio: f64,
    pub(crate) angle: f64,
}

fn is_non_paste_refdes(refdes: &str) -> bool {
    let leaf = refdes.rsplit('/').next().unwrap_or(refdes).trim().to_ascii_uppercase();
    let matches_prefix = |prefix: &str| {
        leaf == prefix
            || (leaf.starts_with(prefix)
                && leaf[prefix.len()..]
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '_' || c == '-'))
    };
    matches_prefix("FID") || matches_prefix("TP")
}

/// Generate solder-paste stencil apertures for one pad flash.
/// Excludes PTH/NPTH/mechanical holes, fiducials, and test points, and applies
/// windowpane segmentation (50–65% coverage) to large exposed/thermal pads.
pub(crate) fn paste_apertures_for_pad(board: &core_rs::Board, flash: &GerberFlash) -> Vec<PasteAperture> {
    if flash.plated || flash.npth || flash.mechanical || is_non_paste_refdes(&flash.refdes) {
        return Vec::new();
    }
    let w_mm = flash.w / 10.0;
    let h_mm = flash.h / 10.0;
    if w_mm >= 2.0 && h_mm >= 2.0 && w_mm * h_mm >= 4.0 {
        let nx = (w_mm / 1.8).ceil().clamp(2.0, 5.0) as usize;
        let ny = (h_mm / 1.8).ceil().clamp(2.0, 5.0) as usize;
        let web_mm = 0.30_f64.min(w_mm * 0.15).min(h_mm * 0.15);
        let margin_mm = 0.10_f64.min(w_mm * 0.08).min(h_mm * 0.08);
        let avail_w = (w_mm - 2.0 * margin_mm - (nx - 1) as f64 * web_mm).max(0.2);
        let avail_h = (h_mm - 2.0 * margin_mm - (ny - 1) as f64 * web_mm).max(0.2);
        let mut pane_w = avail_w / nx as f64;
        let mut pane_h = avail_h / ny as f64;
        let coverage = (nx * ny) as f64 * pane_w * pane_h / (w_mm * h_mm);
        if coverage > 0.65 {
            let scale = (0.62 / coverage).sqrt();
            pane_w *= scale;
            pane_h *= scale;
        }
        let span_x = (w_mm - 2.0 * margin_mm - pane_w).max(0.0);
        let span_y = (h_mm - 2.0 * margin_mm - pane_h).max(0.0);
        let (s, c) = flash.angle.to_radians().sin_cos();
        let mut panes = Vec::with_capacity(nx * ny);
        for ix in 0..nx {
            let lx_mm = -span_x / 2.0 + span_x * (ix as f64 / (nx - 1).max(1) as f64);
            for iy in 0..ny {
                let ly_mm = -span_y / 2.0 + span_y * (iy as f64 / (ny - 1).max(1) as f64);
                let lx = lx_mm * 10.0;
                let ly = ly_mm * 10.0;
                panes.push(PasteAperture {
                    cx: flash.cx + lx * c - ly * s,
                    cy: flash.cy + lx * s + ly * c,
                    w: pane_w * 10.0,
                    h: pane_h * 10.0,
                    shape: "rect".into(),
                    roundrect_rratio: 0.0,
                    angle: flash.angle,
                });
            }
        }
        return panes;
    }

    // Windowpanes above have their own margin. Keep at least 80% of
    // each ordinary land dimension even after a footprint replacement.
    let inset = flash.component_path.as_ref()
        .and_then(|path| board.paste_inset_um.get(path))
        .map_or(0.0, |um| f64::from(*um) / 100.0)
        .min(flash.w.min(flash.h) * 0.1);
    vec![PasteAperture {
        cx: flash.cx,
        cy: flash.cy,
        w: flash.w - 2.0 * inset,
        h: flash.h - 2.0 * inset,
        shape: flash.shape.clone(),
        roundrect_rratio: flash.roundrect_rratio,
        angle: flash.angle,
    }]
}

pub(crate) fn gerber_coord(mm: f64) -> i64 {
    output_coord(mm)
}

/// Preserve the stored land shape; equal width/height does not imply a circle.
/// Expansion grows both the bounding box and the corner radius, so mask windows
/// follow the land contour instead of replacing rounded lands with rectangles.
fn pad_aperture(flash: &GerberFlash, expansion: f64) -> String {
    let w = (flash.w + 2.0 * expansion) / 10.0;
    let h = (flash.h + 2.0 * expansion) / 10.0;
    match flash.shape.as_str() {
        "circle" => format!("C,{:.4}", w.min(h)),
        "oval" => {
            if (w - h).abs() < 1e-9 {
                format!("C,{:.4}", w)
            } else {
                format!("O,{:.4}X{:.4}", w, h)
            }
        }
        "roundrect" => {
            let r = (flash.w.min(flash.h) * flash.roundrect_rratio + expansion) / 10.0;
            if r < 0.00005 {
                format!("R,{:.4}X{:.4}", w, h)
            } else if (2.0 * r - w.min(h)).abs() < 0.00005 {
                if (w - h).abs() < 1e-9 {
                    format!("C,{:.4}", w)
                } else {
                    format!("O,{:.4}X{:.4}", w, h)
                }
            } else {
                format!("RoundRect,{:.4}X{:.4}X{:.4}", w, h, r)
            }
        }
        _ => format!("R,{:.4}X{:.4}", w, h),
    }
}

/// Split weakly-simple clipping output into simple contours at the actual
/// Gerber resolution. Concave pour clipping can return an out-and-back boundary
/// walk, and coordinate rounding can collapse its vertices. Those zero-area
/// excursions must not become self-touching G36 regions in a CAM reader.
#[cfg(test)]
fn gerber_region_contours(mut points: Vec<[i64; 2]>) -> Vec<Vec<[i64; 2]>> {
    loop {
        points.dedup();
        if points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        if points.len() < 3 {
            return Vec::new();
        }
        // Split before simplifying: a repeated junction can be collinear on
        // one visit but still bound two separate islands on the other visit.
        for i in 0..points.len() {
            if let Some(j) = (i + 1..points.len()).find(|&j| points[i] == points[j]) {
                let mut result = gerber_region_contours(points[i..j].to_vec());
                let remainder = points[..i].iter().chain(&points[j..]).copied().collect();
                result.extend(gerber_region_contours(remainder));
                return result;
            }
        }
        let collinear = (0..points.len()).find(|&i| {
            let a = points[(i + points.len() - 1) % points.len()];
            let b = points[i];
            let c = points[(i + 1) % points.len()];
            let u = [b[0] as i128 - a[0] as i128, b[1] as i128 - a[1] as i128];
            let v = [c[0] as i128 - b[0] as i128, c[1] as i128 - b[1] as i128];
            let cross = u[0] * v[1] - u[1] * v[0];
            let dot = u[0] * v[0] + u[1] * v[1];
            // Rounding an exactly retraced edge may turn it into a tiny
            // crossing sliver. Collapse only reversals within one output
            // grid unit (0.0001 mm), not ordinary shallow-angle corners.
            let len2 = (u[0] * u[0] + u[1] * u[1]).max(v[0] * v[0] + v[1] * v[1]);
            cross == 0 || (dot < 0 && cross * cross <= len2)
        });
        if let Some(i) = collinear {
            points.remove(i);
        } else {
            break;
        }
    }
    vec![points]
}

fn validate_pth_drills(flashes: &[(GerberFlash, bool)]) -> Result<(), String> {
    for (flash, _) in flashes.iter().filter(|(flash, _)| flash.plated) {
        if !flash.hole_width.is_finite()
            || !flash.hole_height.is_finite()
            || flash.hole_width <= 0.0
            || flash.hole_height <= 0.0
        {
            return Err("plated through-hole pad has no valid drill metadata".to_string());
        }
        let cardinal = (flash.hole_angle / 90.0).round() * 90.0;
        if (flash.hole_width - flash.hole_height).abs() > 0.01
            && (flash.hole_angle - cardinal).abs() > 0.01
        {
            return Err(format!(
                "oval plated through-hole drill angle {:.3} is not supported (only 0/90/180/270)",
                flash.hole_angle
            ));
        }
    }
    Ok(())
}

/// Gerber file-name stem for a copper layer name ("front_copper" → "F_Cu",
/// "in1_copper" → "In1_Cu", "back_copper" → "B_Cu").
fn copper_layer_stem(name: &str) -> String {
    match name {
        "front_copper" => "F_Cu".to_string(),
        "back_copper" => "B_Cu".to_string(),
        _ => {
            let num = name.trim_start_matches("in").trim_end_matches("_copper");
            format!("In{}_Cu", num)
        }
    }
}

/// Human-readable copper layer label ("front_copper" → "F.Cu", …).
fn copper_layer_label(name: &str) -> String {
    match name {
        "front_copper" => "F.Cu".to_string(),
        "back_copper" => "B.Cu".to_string(),
        _ => {
            let num = name.trim_start_matches("in").trim_end_matches("_copper");
            format!("In{}.Cu", num)
        }
    }
}

/// Protel extension for a copper layer ("gtl", "g1" … "gbl"), as KiCad writes
/// with "Use Protel filename extensions". Fab upload tools sort layers by it.
fn copper_layer_extension(name: &str) -> String {
    match name {
        "front_copper" => "gtl".to_string(),
        "back_copper" => "gbl".to_string(),
        _ => format!(
            "g{}",
            name.trim_start_matches("in").trim_end_matches("_copper")
        ),
    }
}

/// X2 `.FileFunction` for copper layer `index` of `count` (1-based Ln).
fn copper_file_function(index: usize, count: usize) -> String {
    let position = if index == 0 {
        "Top"
    } else if index + 1 == count {
        "Bot"
    } else {
        "Inr"
    };
    format!("Copper,L{},{}", index + 1, position)
}

fn emit_integer_region(builder: &mut GerberLayerBuilder, points: &[IntPoint<i64>]) {
    if points.len() < 3 {
        return;
    }
    builder.body.push_str("G36*\n");
    for (i, p) in points.iter().chain(points.first()).enumerate() {
        builder.body.push_str(&format!(
            "X{}Y{}D0{}*\n",
            p.x,
            p.y,
            if i == 0 { 2 } else { 1 }
        ));
    }
    builder.body.push_str("G37*\n");
}

// Compound physical pads (for example a MOSFET drain and its fingers) may
// overlap in the library. Unite their mask windows without joining unrelated
// pins or changing the copper. Ordinary isolated windows retain exact flashes.
pub(crate) fn compound_mask_shapes(
    pads: &[&GerberFlash],
    expansion: f64,
    tx: &impl Fn(f64) -> f64,
    ty: &impl Fn(f64) -> f64,
) -> IntShapes<i64> {
    let contours: Vec<Vec<IntPoint<i64>>> = pads
        .iter()
        .map(|f| {
            let mut points = crate::common::pad_geometry::Land::from_pad(f)
                .contour(expansion)
                .into_iter()
                .map(|p| IntPoint::new(output_coord(tx(p[0])), output_coord(ty(p[1]))))
                .collect::<Vec<_>>();
            points.dedup();
            if contour_area2(&points) < 0 {
                points.reverse();
            }
            points
        })
        .collect();
    let mut overlay = Overlay::from_subj(&contours);
    overlay.options.ogc = true;
    overlay.overlay(OverlayRule::Subject, FillRule::NonZero)
}

// Shared Gerber/placement frame. Keep existing Gerber coordinates byte-stable.
fn export_bounds(board: &Board, pad_flashes: &[(GerberFlash, bool)]) -> GerberBounds {
    // Collect bounds across every feature so we can offset to positive, Y-up mm.
    let mut bounds = GerberBounds::default();
    if let Some(outline) = &board.outline {
        for point in outline.polygon().unwrap_or_default() {
            bounds.add(point[0], point[1]);
        }
    }
    for trace in &board.traces {
        bounds.add(trace.x1, trace.y1);
        bounds.add(trace.x2, trace.y2);
    }
    for via in &board.vias {
        let r = via.diameter.max(via.drill).max(1.0) / 2.0;
        bounds.add(via.x - r, via.y - r);
        bounds.add(via.x + r, via.y + r);
    }
    for (flash, _) in pad_flashes {
        let (s, c) = flash.angle.to_radians().sin_cos();
        let (w, h) = (
            (flash.w * c.abs() + flash.h * s.abs()) / 2.,
            (flash.w * s.abs() + flash.h * c.abs()) / 2.,
        );
        bounds.add(flash.cx - w, flash.cy - h);
        bounds.add(flash.cx + w, flash.cy + h);
    }
    if !bounds.seen {
        bounds.add(0.0, 0.0);
        bounds.add(400.0, 300.0);
    }
    bounds
}

// Origin of the Y-up Gerber coordinate frame in Y-down board units.
fn gerber_origin(bounds: &GerberBounds) -> [f64; 2] {
    [bounds.min_x - GERBER_MARGIN, bounds.max_y + GERBER_MARGIN]
}
const GERBER_MARGIN: f64 = 50.0; // 5 mm

pub(crate) fn silk_registration_origin(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> [f64; 2] {
    let physical = crate::common::copper_graphics::physical_board(project, library);
    let flashes = collect_part_pad_flashes(project, library);
    gerber_origin(&export_bounds(physical.as_ref(), &flashes))
}

/// Build the default-process file set for geometry regression tests.
#[cfg(test)]
pub(crate) fn generate_gerber_files(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> std::collections::BTreeMap<String, String> {
    generate_gerber_files_with_process(project, library, None)
}

pub(crate) fn generate_gerber_files_with_process(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    via_process: Option<GerberViaProcess>,
) -> std::collections::BTreeMap<String, String> {
    let physical = crate::common::copper_graphics::physical_board(project, library);
    let board = physical.as_ref();
    let pad_flashes = collect_part_pad_flashes(project, library);
    // Callers gate this first; retain the assertion here so direct generator
    // use never silently emits an unsafe no-drill PTH pad.
    validate_pth_drills(&pad_flashes).expect("invalid plated-through-hole drill metadata");

    let bounds = export_bounds(board, &pad_flashes);
    // 5mm margin (canvas units) around the content.
    let [min_x, max_y] = gerber_origin(&bounds);
    let min_y = bounds.min_y - GERBER_MARGIN;
    let max_x = bounds.max_x + GERBER_MARGIN;

    // Canvas (px, Y-down) → mm (Y-up), offset to positive.
    let tx = |x: f64| (x - min_x) / 10.0;
    let ty = |y: f64| (max_y - y) / 10.0;
    let mm = |v: f64| v / 10.0;

    let emit_line = |layer: &mut GerberLayerBuilder, line: &GerberLine| {
        let width = if line.width > 0.0 {
            mm(line.width)
        } else {
            0.05
        };
        let code = layer.aperture(&format!("C,{:.4}", width));
        layer.body.push_str(&format!("D{}*\n", code));
        layer.body.push_str(&format!(
            "X{}Y{}D02*\n",
            gerber_coord(tx(line.x1)),
            gerber_coord(ty(line.y1))
        ));
        layer.body.push_str(&format!(
            "X{}Y{}D01*\n",
            gerber_coord(tx(line.x2)),
            gerber_coord(ty(line.y2))
        ));
    };

    let emit_arc = |layer: &mut GerberLayerBuilder,
                    start: [f64; 2],
                    end: [f64; 2],
                    center: [f64; 2],
                    clockwise: bool,
                    width: f64| {
        let width_mm = if width > 0.0 { mm(width) } else { 0.1 };
        let code = layer.aperture(&format!("C,{:.4}", width_mm));
        // `clockwise` is visual CW in the Y-down canvas; `ty` flips Y into Gerber
        // Y-up, where visual CW stays CW (G02) and visual CCW stays CCW (G03).
        let interpolation = if clockwise { "G02" } else { "G03" };
        layer.body.push_str(&format!(
            "D{code}*\nG75*\nX{}Y{}D02*\n{interpolation}X{}Y{}I{}J{}D01*\nG01*\n",
            gerber_coord(tx(start[0])),
            gerber_coord(ty(start[1])),
            gerber_coord(tx(end[0])),
            gerber_coord(ty(end[1])),
            gerber_coord(mm(center[0] - start[0])),
            gerber_coord(mm(start[1] - center[1]))
        ));
    };

    let emit_flash =
        |layer: &mut GerberLayerBuilder, cx: f64, cy: f64, w: f64, h: f64, round: bool| {
            let def = if round {
                format!("C,{:.4}", mm(w.min(h)).max(0.05))
            } else {
                format!("R,{:.4}X{:.4}", mm(w).max(0.05), mm(h).max(0.05))
            };
            let code = layer.aperture(&def);
            layer.body.push_str(&format!("D{}*\n", code));
            layer.body.push_str(&format!(
                "X{}Y{}D03*\n",
                gerber_coord(tx(cx)),
                gerber_coord(ty(cy))
            ));
        };

    let emit_pad = |layer: &mut GerberLayerBuilder, flash: &GerberFlash, expansion: f64| {
        if flash.shape == "right_triangle" || (flash.angle.abs() > 1e-9 && flash.shape != "circle") {
            let mut expanded = GerberFlash {
                w: flash.w + 2. * expansion,
                h: flash.h + 2. * expansion,
                ..flash.clone()
            };
            if flash.shape == "roundrect" {
                expanded.roundrect_rratio = (flash.w.min(flash.h) * flash.roundrect_rratio
                    + expansion)
                    / expanded.w.min(expanded.h);
            }
            let contour = if flash.shape == "right_triangle" {
                crate::common::pour_geometry::expanded_land_contour(flash, expansion)
            } else {
                crate::common::pour_geometry::land_contour(&expanded)
            };
            let points = contour
                .into_iter()
                .map(|p| {
                    i_overlay::i_float::int::point::IntPoint::new(
                        gerber_coord(tx(p.x as f64 / 1000.)),
                        gerber_coord(ty(p.y as f64 / 1000.)),
                    )
                })
                .collect::<Vec<_>>();
            let code = layer.aperture("C,0.0100");
            layer.body.push_str(&format!("D{code}*\n"));
            emit_integer_region(layer, &points);
            return;
        }
        let code = layer.aperture(&pad_aperture(flash, expansion));
        layer.body.push_str(&format!(
            "D{}*\nX{}Y{}D03*\n",
            code,
            gerber_coord(tx(flash.cx)),
            gerber_coord(ty(flash.cy))
        ));
    };

    let copper_names = copper_layers(board.layer_count);
    let layer_count = copper_names.len();
    let mut copper: Vec<GerberLayerBuilder> = (0..layer_count)
        .map(|_| GerberLayerBuilder::new())
        .collect();
    let mut outline = GerberLayerBuilder::new();
    let mut silk_front = GerberLayerBuilder::new();
    let mut silk_back = GerberLayerBuilder::new();
    let mut mask_front = GerberLayerBuilder::new();
    let mut mask_back = GerberLayerBuilder::new();
    let mut paste_front = GerberLayerBuilder::new();
    let mut paste_back = GerberLayerBuilder::new();

    // Union adjoining/overlapping pieces of each net after resolving their
    // own knockouts. Emit larger enclosing shapes first so a subsequent copper
    // island inside a hole cannot be erased by its enclosing shape's clear hole.
    let mut groups = std::collections::BTreeMap::<(usize, String), IntShapes<i64>>::new();
    for pour in &build_board_render_model(project, library).pours {
        let idx = layer_index(&pour.layer, layer_count);
        if idx >= layer_count || pour.outline.len() < 3 {
            continue;
        }
        groups
            .entry((idx, pour.net.clone()))
            .or_default()
            .extend(filled_pour_shapes(pour, &tx, &ty));
    }
    let mut filled: Vec<(usize, String, IntShape<i64>)> = Vec::new();
    for ((idx, net), shapes) in groups {
        let mut overlay = Overlay::from_subj(&shapes);
        overlay.options.ogc = true;
        for shape in overlay.overlay(OverlayRule::Subject, FillRule::NonZero) {
            filled.push((idx, net.clone(), shape));
        }
    }
    filled.sort_by_key(|(idx, _, shape)| (*idx, std::cmp::Reverse(contour_area2(&shape[0]).abs())));
    for (idx, net, shape) in filled {
        let builder = &mut copper[idx];
        builder.copper_metadata(Some("Conductor"), Some(&net), None);
        builder.body.push_str("%LPD*%\n");
        emit_integer_region(builder, &shape[0]);
        if shape.len() > 1 {
            builder.copper_metadata(None, None, None);
            builder.body.push_str("%LPC*%\n");
            for hole in &shape[1..] {
                emit_integer_region(builder, hole);
            }
        }
        builder.body.push_str("%LPD*%\n");
    }

    let model = build_board_render_model(project, library);

    // Use the same resolved land shape on copper and mask. The display model's
    // axis-aligned mask envelopes deliberately lose rounded corners and ovals.
    // Vias remain tented; through holes retain openings on both outer sides.
    for (back, builder) in [(false, &mut mask_front), (true, &mut mask_back)] {
        let mut groups = std::collections::BTreeMap::new();
        for (flash, side) in &pad_flashes {
            if flash.plated || *side == back {
                groups
                    .entry((&flash.component_path, &flash.refdes, &flash.pin))
                    .or_insert_with(Vec::new)
                    .push(flash);
            }
        }
        // Keep input order and aperture numbering for all unchanged windows.
        let mut emitted = std::collections::BTreeSet::new();
        for (flash, side) in &pad_flashes {
            if !flash.plated && *side != back {
                continue;
            }
            let key = (&flash.component_path, &flash.refdes, &flash.pin);
            if !emitted.insert(key) {
                continue;
            }
            let group = &groups[&key];
            let mask_expansion =
                crate::board::part_mask_expansion(&project.board, flash.component_path.as_deref());
            let merged = if group.len() > 1 {
                compound_mask_shapes(group, mask_expansion, &tx, &ty)
            } else {
                vec![]
            };
            if !merged.is_empty() && merged.len() < group.len() {
                for shape in merged {
                    builder.body.push_str("%LPD*%\n");
                    emit_integer_region(builder, &shape[0]);
                    if shape.len() > 1 {
                        builder.body.push_str("%LPC*%\n");
                        for hole in &shape[1..] {
                            emit_integer_region(builder, hole);
                        }
                        builder.body.push_str("%LPD*%\n");
                    }
                }
            } else {
                for pad in group {
                    emit_pad(builder, pad, mask_expansion);
                }
            }
        }
    }

    // Solder paste stencils: positive SMD openings only, with thermal-pad
    // windowpane segmentation. Never emits paste on PTH/NPTH/fiducials.
    let mut no_paste: std::collections::HashSet<_> = project.board.parts.iter()
        .filter(|part| is_edge_contact(project, &part.footprint_ref))
        .filter_map(|part| board_part_component_path(part).ok())
        .map(|path| path.to_string())
        .collect();
    // Never remove a paste aperture on a stale exclusion after a part change.
    if let Some(plan) = &project.sourcing {
        for component in expand_components(&project.schematic).components {
            if let Some(sel) = plan.selections.get(&component.component_path) {
                if sel.method == core_rs::model::AssemblyMethod::NotAssembled
                    && sel.expected_value == component.value
                    && component.footprint_ref.as_ref() == Some(&sel.expected_footprint)
                    && sel.exclusion_reason.as_deref().is_some_and(|s| !s.trim().is_empty())
                    && sel.candidate_id.is_none()
                {
                    no_paste.insert(component.component_path.to_string());
                }
            }
        }
    }
    for (flash, is_back) in &pad_flashes {
        if flash.component_path.as_ref().is_some_and(|path| no_paste.contains(path)) {
            continue;
        }
        let builder = if *is_back {
            &mut paste_back
        } else {
            &mut paste_front
        };
        for ap in paste_apertures_for_pad(&project.board, flash) {
            let pane_flash = GerberFlash {
                cx: ap.cx,
                cy: ap.cy,
                w: ap.w,
                h: ap.h,
                shape: ap.shape,
                roundrect_rratio: ap.roundrect_rratio,
                angle: ap.angle,
                ..flash.clone()
            };
            emit_pad(builder, &pane_flash, 0.0);
        }
    }

    // Authored mask graphics are positive mask openings, never copper.
    for graphic in &board.mask_graphics {
        let Some(points) = crate::common::board_artwork::mask_points(project, library, graphic)
        else {
            continue;
        };
        let side = crate::common::board_artwork::physical_layer(
            project,
            graphic.owner_part_id.as_deref(),
            &graphic.side,
        );
        let builder = if side == "back" {
            &mut mask_back
        } else {
            &mut mask_front
        };
        if graphic.filled {
            let points = points
                .iter()
                .map(|p| IntPoint::new(output_coord(tx(p[0])), output_coord(ty(p[1]))))
                .collect::<Vec<_>>();
            emit_integer_region(builder, &points);
        }
        if graphic.width > 0. {
            for pair in points.windows(2) {
                emit_line(
                    builder,
                    &GerberLine {
                        x1: pair[0][0],
                        y1: pair[0][1],
                        x2: pair[1][0],
                        y2: pair[1][1],
                        width: graphic.width,
                    },
                );
            }
        }
    }
    for text in &board.texts {
        let layer = crate::common::board_artwork::physical_layer(
            project,
            text.owner_part_id.as_deref(),
            &text.layer,
        );
        let builder = match layer.as_str() {
            "front_mask" => &mut mask_front,
            "back_mask" => &mut mask_back,
            _ => continue,
        };
        for stroke in crate::common::board_artwork::text_strokes(project, library, text) {
            for pair in stroke.points.windows(2) {
                emit_line(
                    builder,
                    &GerberLine {
                        x1: pair[0][0],
                        y1: pair[0][1],
                        x2: pair[1][0],
                        y2: pair[1][1],
                        width: stroke.width,
                    },
                );
            }
        }
    }

    // Silkscreen, from the same placed + pad-clipped strokes the viewers draw.
    // Emit artwork before text and component legends, so transparent
    // counters cannot erase existing silk. Coordinates already include back mirroring.
    for side in ["front","back"] {
        let builder = if side=="back" { &mut silk_back } else { &mut silk_front };
        let mut shapes = board_engine_rs::common::silk_art::combined(&project.board,side);
        shapes.sort_by_key(|s|std::cmp::Reverse(contour_area2(&s[0]).abs()));
        for shape in shapes {
            for (i,ring) in shape.iter().enumerate() {
                builder.body.push_str(if i==0 {"%LPD*%\n"}else{"%LPC*%\n"});
                let points=ring.iter().map(|p|IntPoint::new(output_coord(tx(p.x as f64/1000.)),output_coord(ty(p.y as f64/1000.)))).collect::<Vec<_>>();
                emit_integer_region(builder,&points);
            }
            builder.body.push_str("%LPD*%\n");
        }
    }
    for stroke in &model.silk {
        let builder = if stroke.side == "back" {
            &mut silk_back
        } else {
            &mut silk_front
        };
        for pair in stroke.points.windows(2) {
            emit_line(
                &mut *builder,
                &GerberLine {
                    x1: pair[0][0],
                    y1: pair[0][1],
                    x2: pair[1][0],
                    y2: pair[1][1],
                    width: stroke.width,
                },
            );
        }
    }

    // Copper traces by layer.
    for trace in &board.traces {
        let line = GerberLine {
            x1: trace.x1,
            y1: trace.y1,
            x2: trace.x2,
            y2: trace.y2,
            width: trace.width,
        };
        if trace.layer == "board_outline" {
            emit_line(&mut outline, &line);
        } else if copper_names.contains(&trace.layer) {
            let idx = layer_index(&trace.layer, layer_count);
            let builder = &mut copper[idx];
            builder.copper_metadata(Some("Conductor"), trace.net_name.as_deref(), None);
            if let Some(center) = trace.arc_center() {
                emit_arc(
                    builder, [trace.x1, trace.y1], [trace.x2, trace.y2],
                    center, trace.bulge > 0., trace.width,
                );
            } else {
                emit_line(builder, &line);
            }
        }
    }

    // Native circular profiles retain true arcs in Edge.Cuts (Gerber Y is up).
    if let Some(profile) = &board.outline {
        for edge in profile.edges().expect("invalid native board profile") {
            match edge {
                core_rs::OutlineEdge::Line { start, end } => emit_line(
                    &mut outline,
                    &GerberLine {
                        x1: start[0],
                        y1: start[1],
                        x2: end[0],
                        y2: end[1],
                        width: 1.,
                    },
                ),
                core_rs::OutlineEdge::Arc {
                    start,
                    end,
                    center,
                    clockwise,
                } => {
                    emit_arc(&mut outline, start, end, center, clockwise, 1.0);
                }
            }
        }
    }

    // If no explicit outline, synthesize a bounding rectangle on Edge.Cuts.
    if board.outline.is_none() && !board.traces.iter().any(|t| t.layer == "board_outline") {
        let rect = [
            (min_x, min_y, max_x, min_y),
            (max_x, min_y, max_x, max_y),
            (max_x, max_y, min_x, max_y),
            (min_x, max_y, min_x, min_y),
        ];
        for (x1, y1, x2, y2) in rect {
            emit_line(
                &mut outline,
                &GerberLine {
                    x1,
                    y1,
                    x2,
                    y2,
                    width: 1.5,
                },
            );
        }
    }

    // Part pads. SMD pads flash only on their outer layer; through-hole pads
    // (plated) flash on every copper layer — their barrel lands on each plane.
    // A non-plated hole carries no copper: it only appears in the NPTH drill.
    let mut refdes_counts = HashMap::<&str, usize>::new();
    for part in &board.parts {
        *refdes_counts.entry(&part.refdes).or_default() += 1;
    }
    for (flash, is_back) in &pad_flashes {
        if flash.npth {
            continue;
        }
        // Hierarchical occurrences may have identical local refdes. Do not
        // merge them into a single CAD-netlist component in the output.
        let refdes = if refdes_counts
            .get(flash.refdes.as_str())
            .copied()
            .unwrap_or(0)
            > 1
        {
            format!(
                "{}@{}",
                flash.refdes,
                flash.component_path.as_deref().unwrap_or("unknown")
            )
        } else {
            flash.refdes.clone()
        };
        let function = if flash.mechanical {
            "OtherPad,MountingHole"
        } else if flash.plated {
            "ComponentPad"
        } else {
            "SMDPad,CuDef"
        };
        for (idx, builder) in copper.iter_mut().enumerate() {
            if !flash.plated && idx != if *is_back { layer_count - 1 } else { 0 } {
                continue;
            }
            // .P is defined on OUTER copper pads, not inner-layer annuli.
            let pin = if idx == 0 || idx == layer_count - 1 {
                Some((refdes.as_str(), flash.pin.as_str()))
            } else {
                None
            };
            // A resolved physical component pad absent from the schematic
            // net map is an individual unconnected pad, not an unnamed net
            // shared with every other unconnected pad (Gerber .N,N/C).
            builder.copper_metadata(
                Some(function),
                Some(flash.net.as_deref().unwrap_or("N/C")),
                pin,
            );
            emit_pad(builder, flash, 0.0);
        }
    }

    // A via lands on each copper layer its barrel reaches: every layer for a
    // through via, only its span for a blind, buried or micro via.
    for via in &board.vias {
        for (b, layer) in copper.iter_mut().zip(&copper_names) {
            if !via.connects_layer(layer) {
                continue;
            }
            let dia = match via.diameter_on(layer) {
                d if d > 0.0 => d,
                _ => 12.0,
            };
            b.copper_metadata(Some("ViaPad"), via.net_name.as_deref(), None);
            emit_flash(b, via.x, via.y, dia, dia, true);
        }
    }

    // Excellon drill files, grouped by diameter AND function: one for plated holes
    // (vias + PTH pads), one for non-plated holes. Fabs plate every hole in
    // the PTH file, so a mounting hole or locating peg must not be in it.
    // Cardinal oval drills use G85 slots.
    enum DrillHit {
        Round(f64, f64),
        Slot(f64, f64, f64, f64),
    }
    type DrillTools = std::collections::BTreeMap<(String, &'static str), (usize, Vec<DrillHit>)>;
    let add_hit = |tools: &mut DrillTools, diameter: f64, function: &'static str, hit: DrillHit| {
        let key = (format!("{:.4}", mm(diameter)), function);
        let next = tools.len() + 1;
        tools
            .entry(key)
            .or_insert_with(|| (next, Vec::new()))
            .1
            .push(hit);
    };
    let mut plated_tools = DrillTools::new();
    let mut npth_tools = DrillTools::new();
    // A blind, buried or micro via is drilled in its own lamination step, so
    // each layer pair gets its own Excellon file keyed by 1-based layer
    // numbers. Only through vias belong in the through-hole file.
    let layer_number = |name: &str| copper_names.iter().position(|n| n == name).map(|i| i + 1);
    let mut pair_tools = std::collections::BTreeMap::<(usize, usize), DrillTools>::new();
    for via in &board.vias {
        let d = if via.drill > 0.0 { via.drill } else { 5.0 };
        // IPC-4761 class: a board-wide process wins; otherwise the via's own
        // imported filling/capping (VII = filled and capped, V = filled).
        let function = match (via_process, via.stack.as_ref()) {
            (Some(GerberViaProcess::EpoxyFilledCapped), _) => "ViaDrill,VII",
            (None, Some(s)) if s.filling == Some(true) && s.capping == Some(true) => "ViaDrill,VII",
            (None, Some(s)) if s.filling == Some(true) => "ViaDrill,V",
            (None, _) => "ViaDrill",
        };
        let tools = match via.stack.as_ref() {
            Some(stack) if !via.is_through() => {
                // The fabrication gate refuses a span outside the stackup
                // (MFG_VIA_SPAN_INVALID); never let it reach the through file.
                let (Some(a), Some(b)) = (
                    layer_number(&stack.start_layer),
                    layer_number(&stack.end_layer),
                ) else {
                    continue;
                };
                pair_tools.entry((a.min(b), a.max(b))).or_default()
            }
            _ => &mut plated_tools,
        };
        add_hit(tools, d, function, DrillHit::Round(tx(via.x), ty(via.y)));
    }
    for (flash, _) in &pad_flashes {
        if !flash.plated {
            continue;
        }
        let tools = if flash.npth {
            &mut npth_tools
        } else {
            &mut plated_tools
        };
        let function = if flash.mechanical {
            "MechanicalDrill"
        } else {
            "ComponentDrill"
        };
        let diameter = flash.hole_width.min(flash.hole_height);
        if (flash.hole_width - flash.hole_height).abs() <= 0.01 {
            add_hit(
                tools,
                diameter,
                function,
                DrillHit::Round(tx(flash.cx), ty(flash.cy)),
            );
        } else {
            let length = flash.hole_width.max(flash.hole_height) - diameter;
            let horizontal = (flash.hole_angle.rem_euclid(180.0)).abs() < 0.01;
            let (dx, dy) = if horizontal {
                (length / 2.0, 0.0)
            } else {
                (0.0, length / 2.0)
            };
            add_hit(
                tools,
                diameter,
                function,
                DrillHit::Slot(
                    tx(flash.cx - dx),
                    ty(flash.cy - dy),
                    tx(flash.cx + dx),
                    ty(flash.cy + dy),
                ),
            );
        }
    }
    // `span` is the 1-based copper layer pair; `kind` is PTH, NPTH, Blind
    // (one end on an outer layer) or Buried.
    let render_drill = |tools: &DrillTools,
                        function: &str,
                        span: (usize, usize),
                        kind: &str|
     -> String {
        let mut drill = format!(
            "M48\n; #@! TF.GenerationSoftware,AIR-eda,AIR-eda,{}\n; #@! TF.FileFunction,{},{},{},{}\nFMAT,2\nMETRIC,TZ\nG90\n",
            env!("CARGO_PKG_VERSION"),
            function,
            span.0,
            span.1,
            kind
        );
        if project.design_rules.hdi_steps.is_some()
            && function == "Plated"
            && span != (1, layer_count)
        {
            if project.design_rules.hdi_core(layer_count) == Some((span.0 - 1, span.1 - 1)) {
                drill.push_str("; HDI core: mechanical drill, resin fill and copper cap.\n");
            } else {
                drill.push_str("; HDI build-up: laser drill, copper fill and planarize.\n");
            }
        } else if via_process.is_some() && function == "Plated" {
            drill.push_str("; BoardVia holes only: epoxy fill, planarize, copper cap both faces.\n; Leave ComponentDrill and MechanicalDrill holes open.\n");
        }
        for ((size, aperture_function), (tool, _)) in tools {
            drill.push_str(&format!(
                "; #@! TA.AperFunction,{}\nT{}C{}\n; #@! TD.AperFunction\n",
                aperture_function, tool, size
            ));
        }
        drill.push_str("%\nG05\n");
        for (tool, holes) in tools.values() {
            drill.push_str(&format!("T{}\n", tool));
            for hit in holes {
                match hit {
                    DrillHit::Round(x, y) => drill.push_str(&format!("X{:.4}Y{:.4}\n", x, y)),
                    // Excellon G85 requires the start coordinate before the command.
                    // A G85 prefix makes CAM readers cut from the previous hole.
                    DrillHit::Slot(x1, y1, x2, y2) => {
                        drill.push_str(&format!("X{:.4}Y{:.4}G85X{:.4}Y{:.4}\n", x1, y1, x2, y2))
                    }
                }
            }
        }
        drill.push_str("M30\n");
        drill
    };
    let drill = render_drill(&plated_tools, "Plated", (1, layer_count), "PTH");
    // Named in stack order (front, in1 … back), e.g. `<id>-front-in1.drl`.
    let short_layer = |number: usize| match number {
        1 => "front".to_string(),
        n if n == layer_count => "back".to_string(),
        n => format!("in{}", n - 1),
    };
    let pair_drills: Vec<(String, String)> = pair_tools
        .iter()
        .map(|(&(a, b), tools)| {
            let kind = if a == 1 || b == layer_count {
                "Blind"
            } else {
                "Buried"
            };
            (
                format!("{}-{}-{}.drl", project.id, short_layer(a), short_layer(b)),
                render_drill(tools, "Plated", (a, b), kind),
            )
        })
        .collect();

    // KiCad-style stems with Protel extensions, plus X2 file attributes inside:
    // fab upload tools key the layer (and inner-layer order) off either.
    let mut files = std::collections::BTreeMap::new();
    for (index, (name, builder)) in copper_names.iter().zip(copper.iter()).enumerate() {
        files.insert(
            format!(
                "{}-{}.{}",
                project.id,
                copper_layer_stem(name),
                copper_layer_extension(name)
            ),
            builder.render(
                &copper_layer_label(name),
                &copper_file_function(index, layer_count),
                "Positive",
            ),
        );
    }
    files.insert(
        format!("{}-Edge_Cuts.gm1", project.id),
        outline.render("Edge.Cuts", "Profile,NP", "Positive"),
    );
    if !silk_front.body.is_empty() {
        files.insert(
            format!("{}-F_Silkscreen.gto", project.id),
            silk_front.render("F.SilkS", "Legend,Top", "Positive"),
        );
    }
    if !silk_back.body.is_empty() {
        files.insert(
            format!("{}-B_Silkscreen.gbo", project.id),
            silk_back.render("B.SilkS", "Legend,Bot", "Positive"),
        );
    }
    // Mask files draw the openings, i.e. the image is negative.
    if !mask_front.body.is_empty() {
        files.insert(
            format!("{}-F_Mask.gts", project.id),
            mask_front.render("F.Mask", "Soldermask,Top", "Negative"),
        );
    }
    if !mask_back.body.is_empty() {
        files.insert(
            format!("{}-B_Mask.gbs", project.id),
            mask_back.render("B.Mask", "Soldermask,Bot", "Negative"),
        );
    }
    if !paste_front.body.is_empty() {
        files.insert(
            format!("{}-F_Paste.gtp", project.id),
            paste_front.render("F.Paste", "Paste,Top", "Positive"),
        );
    }
    if !paste_back.body.is_empty() {
        files.insert(
            format!("{}-B_Paste.gbp", project.id),
            paste_back.render("B.Paste", "Paste,Bot", "Positive"),
        );
    }
    files.insert(format!("{}.drl", project.id), drill);
    files.extend(pair_drills);
    if !npth_tools.is_empty() {
        files.insert(
            format!("{}-NPTH.drl", project.id),
            render_drill(&npth_tools, "NonPlated", (1, layer_count), "NPTH"),
        );
    }
    // A declared stackup travels to the fabricator in a Gerber job file.
    // Boards without one keep their exact previous file set.
    if let Some(stackup) = &board.stackup {
        let job = gerber_job_file(project, board, stackup, &files);
        files.insert(format!("{}-job.gbrjob", project.id), job);
    }
    files
}

/// Gerber job file (Ucamco format 1.0): general specs, the file list with
/// each file's X2 function, and the material stackup top to bottom. Written
/// without a creation date so identical boards produce identical output.
fn gerber_job_file(
    project: &Project,
    board: &core_rs::Board,
    stackup: &core_rs::BoardStackup,
    files: &std::collections::BTreeMap<String, String>,
) -> String {
    use core_rs::StackupLayerKind as Kind;
    use serde_json::{json, Map, Value};
    let round = |v: f64| (v * 1e6).round() / 1e6;
    // Board extent from the Edge.Cuts strokes (including their width), or
    // the exact outline when the board has one.
    let mut extent = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    fn grow(extent: &mut [f64; 4], x: f64, y: f64, r: f64) {
        *extent = [
            extent[0].min(x - r),
            extent[1].min(y - r),
            extent[2].max(x + r),
            extent[3].max(y + r),
        ];
    }
    for t in board.traces.iter().filter(|t| t.layer == "board_outline") {
        grow(&mut extent, t.x1, t.y1, t.width / 2.0);
        grow(&mut extent, t.x2, t.y2, t.width / 2.0);
    }
    if !extent[0].is_finite() {
        if let Some(points) = board.outline.as_ref().and_then(|o| o.polygon().ok()) {
            for p in points {
                grow(&mut extent, p[0], p[1], 0.0);
            }
        }
    }
    let mut general = Map::new();
    general.insert(
        "ProjectId".into(),
        json!({"Name": if project.info.product_number.is_empty(){&project.id}else{&project.info.product_number}, "GUID": job_guid(&project.id), "Revision": if project.info.revision.is_empty() {"rev?"}else{project.info.revision.as_str()}}),
    );
    if extent[0].is_finite() {
        general.insert("Size".into(), json!({"X": round((extent[2] - extent[0]) / 10.0), "Y": round((extent[3] - extent[1]) / 10.0)}));
    }
    general.insert("LayerNumber".into(), json!(board.layer_count));
    let thickness = stackup
        .board_thickness_mm
        .unwrap_or_else(|| stackup.laminated_thickness_mm());
    general.insert("BoardThickness".into(), json!(round(thickness)));
    if let Some(finish) = &stackup.copper_finish {
        general.insert("Finish".into(), json!(finish));
    }
    if stackup.impedance_controlled {
        general.insert("ImpedanceControlled".into(), json!(true));
    }
    if stackup.castellated_pads {
        general.insert("Castellated".into(), json!(true));
    }
    if stackup.edge_plating {
        general.insert("EdgePlating".into(), json!(true));
    }
    if stackup.edge_connector {
        general.insert("EdgeConnector".into(), json!(true));
        general.insert(
            "EdgeConnectorBevelled".into(),
            json!(stackup.edge_connector_bevelled),
        );
    }

    let attribute = |content: &str, key: &str| -> Option<String> {
        content.lines().find_map(|l| {
            let l = l.trim_start_matches("; #@! ").trim_start_matches('%');
            l.strip_prefix(&format!("TF.{key},"))
                .map(|v| v.trim_end_matches("*%").trim_end_matches('*').to_string())
        })
    };
    let files_attributes: Vec<Value> = files
        .iter()
        .filter_map(|(path, content)| {
            let function = attribute(content, "FileFunction")?;
            let mut row = json!({"Path": path, "FileFunction": function});
            if let Some(polarity) = attribute(content, "FilePolarity") {
                row["FilePolarity"] = json!(polarity);
            }
            Some(row)
        })
        .collect();

    let first_copper = stackup
        .layers
        .iter()
        .position(|l| l.kind == Kind::Copper)
        .unwrap_or(0);
    let mut dielectric_index = 0;
    let material: Vec<Value> = stackup
        .layers
        .iter()
        .enumerate()
        .map(|(i, layer)| {
            let side = if i < first_copper { "Top" } else { "Bottom" };
            let mut row = Map::new();
            let (kind, name) = match layer.kind {
                Kind::Copper => ("Copper", layer.name.clone()),
                Kind::Core | Kind::Prepreg => {
                    let above = stackup.layers[..i]
                        .iter()
                        .rev()
                        .find(|l| l.kind == Kind::Copper);
                    let below = stackup.layers[i + 1..]
                        .iter()
                        .find(|l| l.kind == Kind::Copper);
                    let (a, b) = (
                        above.map_or("", |l| l.name.as_str()),
                        below.map_or("", |l| l.name.as_str()),
                    );
                    ("Dielectric", format!("{a}/{b}"))
                }
                Kind::SolderMask => ("SolderMask", format!("{side} Solder Mask")),
                Kind::SolderPaste => ("SolderPaste", format!("{side} Solder Paste")),
                Kind::Silkscreen => ("Legend", format!("{side} Silk Screen")),
            };
            row.insert("Type".into(), json!(kind));
            if let Some(t) = layer.thickness_mm {
                row.insert("Thickness".into(), json!(round(t)));
            }
            if let Some(m) = &layer.material {
                row.insert("Material".into(), json!(m));
            }
            if layer.kind.is_dielectric() && stackup.impedance_controlled {
                if let Some(e) = layer.epsilon_r {
                    row.insert("DielectricConstant".into(), json!(e));
                }
                if let Some(l) = layer.loss_tangent {
                    row.insert("LossTangent".into(), json!(l));
                }
            }
            if let Some(c) = &layer.color {
                row.insert("Color".into(), json!(c));
            }
            row.insert("Name".into(), json!(name));
            if layer.kind.is_dielectric() {
                dielectric_index += 1;
                let (a, b) = name.split_once('/').unwrap_or(("", ""));
                row.insert(
                    "Notes".into(),
                    json!(format!(
                        "Type: dielectric layer {dielectric_index} (from {a} to {b}); {}",
                        if layer.kind == Kind::Core {
                            "core"
                        } else {
                            "prepreg"
                        }
                    )),
                );
            }
            Value::Object(row)
        })
        .collect();
    let job = json!({
        "Header": {"GenerationSoftware": {"Vendor": "AIR-eda", "Application": "AIR-eda", "Version": env!("CARGO_PKG_VERSION")}},
        "GeneralSpecs": general,
        "FilesAttributes": files_attributes,
        "MaterialStackup": material,
    });
    serde_json::to_string_pretty(&job).unwrap() + "\n"
}

/// A stable RFC 4122 name-based identifier for the job file's ProjectId.
fn job_guid(name: &str) -> String {
    let digest = crate::project_archive::hash(name.as_bytes());
    let hex: String = digest
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .take(32)
        .collect();
    let hex = format!("{hex:0<32}");
    format!(
        "{}-{}-5{}-{}{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[13..16],
        ['8', '9', 'a', 'b'][usize::from_str_radix(&hex[16..17], 16).unwrap_or(0) % 4],
        &hex[17..20],
        &hex[20..32]
    )
}

/// The drill check the Gerber export runs before anything else: a plated hole
/// the Excellon writer cannot express blocks export rather than vanishing.
pub(crate) fn pth_drill_gate(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Result<(), String> {
    validate_pth_drills(&collect_part_pad_flashes(project, library))
}

#[derive(Debug, Serialize)]
pub(crate) struct GerberExportResponse {
    pub(crate) files: std::collections::BTreeMap<String, String>,
    pub(crate) release_eligible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) submission_files: Option<std::collections::BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) blocking_issues: Vec<ValidationIssue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) via_process: Option<GerberViaProcess>,
    pub(crate) via_process_acceptance: crate::common::fabrication_gate::ViaProcessAcceptanceSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) via_process_scope: Option<&'static str>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct GerberExportQuery {
    #[serde(default)]
    preview: bool,
    #[serde(default)]
    via_process: Option<GerberViaProcess>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParsedGerberInterp {
    Linear,
    CwArc,
    CcwArc,
}

#[derive(Debug, Clone)]
struct ParsedGerberOutline {
    polygon_mm: Vec<[f64; 2]>,
    arc_sweeps_rad: Vec<f64>,
}

fn parse_gerber_signed_coord(rest: &str, key: char) -> Option<(i64, &str)> {
    let rest = rest.strip_prefix(key)?;
    let end = rest
        .char_indices()
        .find(|&(idx, ch)| !(ch.is_ascii_digit() || (idx == 0 && (ch == '-' || ch == '+'))))
        .map(|(idx, _)| idx)
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let val = rest[..end].parse::<i64>().ok()?;
    Some((val, &rest[end..]))
}

fn signed_polygon_area(points: &[[f64; 2]]) -> f64 {
    if points.len() < 3 {
        return 0.0;
    }
    let sum: f64 = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum();
    0.5 * sum
}

fn point_inside_or_near_polygon(x: f64, y: f64, polygon: &[[f64; 2]], tol: f64) -> bool {
    if point_in_polygon(x, y, polygon) {
        return true;
    }
    polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .take(polygon.len())
        .any(|(a, b)| point_segment_distance(x, y, a[0], a[1], b[0], b[1]) <= tol)
}

/// Independently parse `Edge_Cuts.gm1` RS-274X linear/circular commands into a
/// closed Y-up mm polygon and per-arc sweep angles.
fn parse_gerber_edge_cuts(gerber: &str) -> Result<ParsedGerberOutline, String> {
    let mut interp = ParsedGerberInterp::Linear;
    let mut cur: Option<[f64; 2]> = None;
    let mut polygon_mm: Vec<[f64; 2]> = Vec::new();
    let mut arc_sweeps_rad: Vec<f64> = Vec::new();
    let scale = 1.0 / 10_000.0;

    for raw_line in gerber.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() || line.starts_with('%') || line.starts_with("G04") {
            continue;
        }
        line = line.trim_end_matches('*');
        if line.is_empty() || line == "M02" || line == "G75" || line == "G74" || line.starts_with('D')
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix("G01") {
            interp = ParsedGerberInterp::Linear;
            line = rest;
        } else if let Some(rest) = line.strip_prefix("G02") {
            interp = ParsedGerberInterp::CwArc;
            line = rest;
        } else if let Some(rest) = line.strip_prefix("G03") {
            interp = ParsedGerberInterp::CcwArc;
            line = rest;
        }
        if line.is_empty() {
            continue;
        }
        if !line.starts_with('X') {
            continue;
        }
        let (xi, rest) = parse_gerber_signed_coord(line, 'X')
            .ok_or_else(|| format!("malformed X coordinate in Edge_Cuts: {raw_line}"))?;
        let (yi, mut rest) = parse_gerber_signed_coord(rest, 'Y')
            .ok_or_else(|| format!("malformed Y coordinate in Edge_Cuts: {raw_line}"))?;
        let mut i_off = 0.0;
        let mut j_off = 0.0;
        let mut has_ij = false;
        if rest.starts_with('I') {
            let (ii, r2) = parse_gerber_signed_coord(rest, 'I')
                .ok_or_else(|| format!("malformed I offset in Edge_Cuts: {raw_line}"))?;
            i_off = ii as f64 * scale;
            rest = r2;
            has_ij = true;
        }
        if rest.starts_with('J') {
            let (ji, r2) = parse_gerber_signed_coord(rest, 'J')
                .ok_or_else(|| format!("malformed J offset in Edge_Cuts: {raw_line}"))?;
            j_off = ji as f64 * scale;
            rest = r2;
            has_ij = true;
        }
        let next = [xi as f64 * scale, yi as f64 * scale];
        match rest {
            "D02" => {
                if polygon_mm
                    .last()
                    .is_none_or(|p| (p[0] - next[0]).abs() > 1e-6 || (p[1] - next[1]).abs() > 1e-6)
                {
                    polygon_mm.push(next);
                }
                cur = Some(next);
            }
            "D01" => {
                let start = cur.unwrap_or(next);
                match interp {
                    ParsedGerberInterp::Linear => {
                        polygon_mm.push(next);
                    }
                    ParsedGerberInterp::CwArc | ParsedGerberInterp::CcwArc => {
                        if !has_ij {
                            return Err(format!("circular Edge_Cuts segment missing I/J: {raw_line}"));
                        }
                        let center = [start[0] + i_off, start[1] + j_off];
                        let r = (start[0] - center[0]).hypot(start[1] - center[1]);
                        if r <= 1e-6 {
                            return Err(format!("zero-radius Edge_Cuts arc: {raw_line}"));
                        }
                        let a0 = (start[1] - center[1]).atan2(start[0] - center[0]);
                        let a1 = (next[1] - center[1]).atan2(next[0] - center[0]);
                        let mut delta = a1 - a0;
                        match interp {
                            ParsedGerberInterp::CcwArc => {
                                // Y-up CCW: angle increases.
                                while delta <= 1e-7 {
                                    delta += std::f64::consts::TAU;
                                }
                            }
                            ParsedGerberInterp::CwArc => {
                                // Y-up CW: angle decreases.
                                while delta >= -1e-7 {
                                    delta -= std::f64::consts::TAU;
                                }
                            }
                            ParsedGerberInterp::Linear => unreachable!(),
                        }
                        arc_sweeps_rad.push(delta.abs());
                        let step = (5.0_f64).to_radians();
                        let count = (delta.abs() / step).ceil().max(4.0) as usize;
                        for k in 1..=count {
                            let theta = a0 + delta * (k as f64 / count as f64);
                            let pt = if k == count {
                                next
                            } else {
                                [center[0] + r * theta.cos(), center[1] + r * theta.sin()]
                            };
                            polygon_mm.push(pt);
                        }
                    }
                }
                cur = Some(next);
            }
            _ => {}
        }
    }
    if polygon_mm.len() > 1 {
        let first = polygon_mm[0];
        let last = *polygon_mm.last().unwrap();
        if (first[0] - last[0]).abs() < 1e-4 && (first[1] - last[1]).abs() < 1e-4 {
            polygon_mm.pop();
        }
    }
    if polygon_mm.len() < 3 {
        return Err("parsed Edge_Cuts.gm1 does not form a closed polygon".into());
    }
    Ok(ParsedGerberOutline {
        polygon_mm,
        arc_sweeps_rad,
    })
}

/// Self-verify the emitted `Edge_Cuts.gm1` against the project's native board
/// outline: checks signed area (winding), bounding box, arc sweeps, and pad/drill containment.
pub(crate) fn verify_gerber_outline(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    files: &std::collections::BTreeMap<String, String>,
) -> Vec<ValidationIssue> {
    let physical = crate::common::copper_graphics::physical_board(project, library);
    let board = physical.as_ref();
    let Some(profile) = &board.outline else {
        return Vec::new();
    };
    let edge_cuts_name = format!("{}-Edge_Cuts.gm1", project.id);
    let Some(edge_cuts) = files.get(&edge_cuts_name) else {
        return vec![ValidationIssue {
            code: "MFG_GERBER_OUTLINE_SELF_CHECK".into(),
            severity: ValidationSeverity::Error,
            message: format!("missing {edge_cuts_name} in generated Gerber output"),
            hint: Some("Regenerate fabrication files".into()),
            location: None,
            detail: None,
        }];
    };

    let mut issues = Vec::new();
    let pad_flashes = collect_part_pad_flashes(project, library);
    let bounds = export_bounds(board, &pad_flashes);
    let [min_x, max_y] = gerber_origin(&bounds);
    let tx = |x: f64| (x - min_x) / 10.0;
    let ty = |y: f64| (max_y - y) / 10.0;

    let parsed = match parse_gerber_edge_cuts(edge_cuts) {
        Ok(parsed) => parsed,
        Err(error) => {
            issues.push(ValidationIssue {
                code: "MFG_GERBER_OUTLINE_SELF_CHECK".into(),
                severity: ValidationSeverity::Error,
                message: format!("failed to parse generated {edge_cuts_name}: {error}"),
                hint: Some("Check board outline geometry and Gerber arc output".into()),
                location: None,
                detail: None,
            });
            return issues;
        }
    };

    let expected_poly_canvas = match profile.polygon() {
        Ok(poly) => poly,
        Err(error) => {
            issues.push(ValidationIssue {
                code: "MFG_GERBER_OUTLINE_SELF_CHECK".into(),
                severity: ValidationSeverity::Error,
                message: format!("invalid board outline during Gerber verification: {error}"),
                hint: None,
                location: None,
                detail: None,
            });
            return issues;
        }
    };
    let expected_poly_mm: Vec<[f64; 2]> = expected_poly_canvas
        .iter()
        .map(|p| [tx(p[0]), ty(p[1])])
        .collect();

    // 1. Signed area (both magnitude and winding sign).
    let expected_area = signed_polygon_area(&expected_poly_mm);
    let parsed_area = signed_polygon_area(&parsed.polygon_mm);
    let area_tol = (expected_area.abs() * 0.005).max(0.05);
    if expected_area.signum() != parsed_area.signum()
        || (expected_area.abs() - parsed_area.abs()).abs() > area_tol
    {
        issues.push(ValidationIssue {
            code: "MFG_GERBER_OUTLINE_SELF_CHECK".into(),
            severity: ValidationSeverity::Error,
            message: format!(
                "{edge_cuts_name} signed area ({parsed_area:.3} mm^2) diverges from board outline ({expected_area:.3} mm^2); arc direction or closure is corrupted"
            ),
            hint: Some("Verify G02/G03 arc interpolation direction against Y-up Gerber coordinates".into()),
            location: None,
            detail: None,
        });
    }

    // 2. Bounding box check.
    let bbox = |pts: &[[f64; 2]]| -> (f64, f64, f64, f64) {
        let mut b = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in pts {
            b.0 = b.0.min(p[0]);
            b.1 = b.1.min(p[1]);
            b.2 = b.2.max(p[0]);
            b.3 = b.3.max(p[1]);
        }
        b
    };
    let eb = bbox(&expected_poly_mm);
    let pb = bbox(&parsed.polygon_mm);
    if (eb.0 - pb.0).abs() > 0.05
        || (eb.1 - pb.1).abs() > 0.05
        || (eb.2 - pb.2).abs() > 0.05
        || (eb.3 - pb.3).abs() > 0.05
    {
        issues.push(ValidationIssue {
            code: "MFG_GERBER_OUTLINE_SELF_CHECK".into(),
            severity: ValidationSeverity::Error,
            message: format!(
                "{edge_cuts_name} bounding box ({:.3},{:.3})..({:.3},{:.3}) mm does not match expected ({:.3},{:.3})..({:.3},{:.3}) mm",
                pb.0, pb.1, pb.2, pb.3, eb.0, eb.1, eb.2, eb.3
            ),
            hint: Some("Check Edge_Cuts arc sweep and coordinates".into()),
            location: None,
            detail: None,
        });
    }

    // 3. Per-arc sweep check (catches 90° corner fillets flipping into 270° cutouts).
    if let Ok(edges) = profile.edges() {
        let expected_sweeps: Vec<f64> = edges
            .iter()
            .filter_map(|edge| edge.arc_angles().map(|(_, _, sweep)| sweep.abs()))
            .collect();
        if expected_sweeps.len() != parsed.arc_sweeps_rad.len() {
            issues.push(ValidationIssue {
                code: "MFG_GERBER_OUTLINE_SELF_CHECK".into(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "{edge_cuts_name} arc count ({}) does not match board outline ({})",
                    parsed.arc_sweeps_rad.len(),
                    expected_sweeps.len()
                ),
                hint: None,
                location: None,
                detail: None,
            });
        } else {
            let sweep_tol = (2.0_f64).to_radians();
            for (idx, (exp, got)) in expected_sweeps
                .iter()
                .zip(&parsed.arc_sweeps_rad)
                .enumerate()
            {
                if (exp - got).abs() > sweep_tol
                    || (*exp <= std::f64::consts::PI + 1e-3 && *got > std::f64::consts::PI + 1e-3)
                {
                    issues.push(ValidationIssue {
                        code: "MFG_GERBER_OUTLINE_SELF_CHECK".into(),
                        severity: ValidationSeverity::Error,
                        message: format!(
                            "{edge_cuts_name} arc #{} sweep is {:.1}° (expected {:.1}°)",
                            idx + 1,
                            got.to_degrees(),
                            exp.to_degrees()
                        ),
                        hint: Some("Arc direction (G02/G03) likely wrapped around the wrong side of the circle".into()),
                        location: None,
                        detail: None,
                    });
                }
            }
        }
    }

    // 4. Pad and drill containment check: any feature inside the expected
    // board outline must remain inside the parsed Gerber Edge_Cuts polygon.
    let mut check_point = |label: String, x_canvas: f64, y_canvas: f64, part_id: Option<&str>| {
        let x_mm = tx(x_canvas);
        let y_mm = ty(y_canvas);
        if point_inside_or_near_polygon(x_mm, y_mm, &expected_poly_mm, 0.05)
            && !point_inside_or_near_polygon(x_mm, y_mm, &parsed.polygon_mm, 0.05)
        {
            issues.push(ValidationIssue {
                code: "MFG_GERBER_OUTLINE_SELF_CHECK".into(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "{label} at ({x_mm:.3}, {y_mm:.3}) mm falls outside parsed {edge_cuts_name} outline"
                ),
                hint: Some("Check corner fillet arc direction and board outline closure".into()),
                location: part_id.map(|id| IssueLocation::default().with_part(id)),
                detail: None,
            });
        }
    };
    for (flash, _) in &pad_flashes {
        let kind = if flash.npth {
            "NPTH drill"
        } else if flash.plated {
            "PTH pad/drill"
        } else {
            "SMD pad"
        };
        check_point(
            format!("{kind} {}.{}", flash.refdes, flash.pin),
            flash.cx,
            flash.cy,
            None,
        );
    }
    for via in &board.vias {
        check_point(format!("via {}", via.id), via.x, via.y, None);
    }

    issues
}

pub(crate) async fn export_gerber(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<GerberExportQuery>,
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
    if project.board.needs_color_print() {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"COLOR_SILK_EXPORT_UNVERIFIED"}))).into_response();
    }
    let library = state.project_footprints(project).await;

    if let Err(error) = pth_drill_gate(project, &library) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({
                "error": "fabrication export blocked by unsupported plated-through-hole drill",
                "issues": [{ "code": "MFG_PTH_DRILL_UNSUPPORTED", "message": error }],
            })),
        )
            .into_response();
    }

    let checked = crate::projects::board_design_check_issues(project, &library, &state.paths.root);
    let via_process = query
        .via_process
        .or_else(|| crate::common::fabrication_gate::recorded_via_process(&checked));
    let via_process_acceptance = crate::common::fabrication_gate::via_process_acceptance(&checked);
    let mut issues: Vec<_> = checked
        .iter()
        .filter(|i| crate::common::fabrication_gate::blocks_fabrication(i))
        .cloned()
        .collect();
    if !issues.is_empty() && !query.preview {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({
                "error": "fabrication export blocked by unresolved board or manufacturing issues",
                "issues": issues,
            })),
        )
            .into_response();
    }

    let files = generate_gerber_files_with_process(project, &library, via_process);
    let mut self_check_issues = verify_gerber_outline(project, &library, &files);
    if let Err(message) = submission::verify(project, &files) {
        self_check_issues.push(ValidationIssue {
            code: "MFG_CAM_INCOMPLETE".into(), severity: ValidationSeverity::Error,
            message, hint: None, detail: None, location: None,
        });
    }
    if !self_check_issues.is_empty() {
        issues.extend(self_check_issues);
        if !query.preview {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(serde_json::json!({
                    "error": "fabrication export blocked by CAM verification failure",
                    "issues": issues,
                })),
            )
                .into_response();
        }
    }
    (
        StatusCode::OK,
        Json(GerberExportResponse {
            submission_files: (!query.preview && issues.is_empty())
                .then(|| submission::documents(project, &checked, &files)),
            files,
            release_eligible: issues.is_empty(),
            blocking_issues: issues,
            via_process,
            via_process_acceptance,
            via_process_scope: via_process.map(|_| {
                if project.design_rules.hdi_steps.is_some() {
                    "through_board_vias"
                } else {
                    "all_board_vias"
                }
            }),
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::footprint::KicadSilkDto;
    use crate::{FootprintBody, FootprintModel, FootprintPad};

    #[test]
    fn hdi_pair_drills_and_process_gate() {
        use crate::common::fabrication_gate::{blocks_fabrication, configuration_issues};
        use core_rs::{BoardVia, ViaKind, ViaStack};
        let mut p = Project::new("hdi");
        p.board.layer_count = 10;
        p.design_rules = core_rs::DesignRulesConfig::jlcpcb_hdi(2);
        let layers = core_rs::copper_layer_names(10);
        for (a, b) in [(0, 1), (1, 2), (2, 7), (7, 8), (8, 9)] {
            let core = a == 2;
            p.board.vias.push(BoardVia {
                id: format!("v{a}"),
                x: 60.,
                y: 70.,
                net_name: Some("GND".into()),
                diameter: if core { 3.5 } else { 2.5 },
                drill: if core { 1.5 } else { 1. },
                stack: Some(ViaStack {
                    kind: if core {
                        ViaKind::Buried
                    } else {
                        ViaKind::Micro
                    },
                    start_layer: layers[a].clone(),
                    end_layer: layers[b].clone(),
                    filling: Some(true),
                    capping: Some(true),
                    layer_diameters: Default::default(),
                }),
            });
        }
        assert!(configuration_issues(&p)
            .iter()
            .any(|i| i.code == "MFG_HDI_STACKUP_REQUIRED" && blocks_fabrication(i)));
        let files = generate_gerber_files(&p, &HashMap::new());
        verify_hdi_drills(&p, &files);
        assert!(!files["hdi.drl"].contains("ViaDrill"));
    }

    fn verify_hdi_drills(p: &Project, files: &std::collections::BTreeMap<String, String>) {
        let n = p.board.layer_count;
        let mut pairs = std::collections::BTreeMap::new();
        for via in p.board.vias.iter().filter(|v| !v.is_through()) {
            let (a, b) = via.layer_span();
            let tools = pairs.entry((a + 1, b.min(n - 1) + 1))
                .or_insert_with(std::collections::BTreeMap::new);
            *tools.entry(format!("{:.4}", via.drill / 10.)).or_insert(0usize) += 1;
        }
        assert!(!pairs.is_empty());
        for ((a, b), expected) in pairs {
            let count = expected.values().sum::<usize>();
            let tag = format!("TF.FileFunction,Plated,{a},{b},");
            let matches: Vec<_> = files.values().filter(|data| data.contains(&tag)).collect();
            assert_eq!(matches.len(), 1);
            let data = matches[0];
            assert_eq!(data.lines().filter(|l| l.starts_with('X')).count(), count);
            let core = p.design_rules.hdi_core(n) == Some((a - 1, b - 1));
            assert!(data.contains(if core {
                "mechanical drill"
            } else {
                "laser drill"
            }));
            // Compare actual drill hits per diameter, including mixed laser sizes.
            let mut tools = std::collections::BTreeMap::new();
            let mut hits = std::collections::BTreeMap::new();
            let mut selected = None;
            for line in data.lines() {
                if let Some(tool) = line.strip_prefix('T') {
                    if let Some((id, size)) = tool.split_once('C') {
                        assert!(tools.insert(id, size).is_none());
                    } else {
                        selected = Some(tools[tool]);
                    }
                } else if line.starts_with('X') {
                    let size = selected.expect("drill hit without a tool");
                    *hits.entry(size.to_owned()).or_insert(0usize) += 1;
                }
            }
            assert_eq!(hits, expected, "L{a}-L{b} drill diameters");
            println!("L{a}-L{b}: {count}");
        }
    }

    /// Audit a locally routed measurement without checking customer data into Git.
    #[test]
    #[ignore = "set AIR_HDI_PROJECT to a routed HDI measurement"]
    fn hdi_local_manufacturing_preview() {
        let path = std::env::var("AIR_HDI_PROJECT").unwrap();
        let p: Project = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let lib = p
            .library
            .footprints
            .iter()
            .map(|(k, v)| (k.clone(), ComponentFootprint::from_record(k, v).unwrap()))
            .collect();
        pth_drill_gate(&p, &lib).unwrap();
        let issues =
            crate::projects::board_design_check_issues(&p, &lib, std::path::Path::new("."));
        let mut counts = std::collections::BTreeMap::new();
        for i in issues
            .iter()
            .filter(|i| crate::common::fabrication_gate::blocks_fabrication(i))
        {
            *counts.entry(i.code.as_str()).or_insert(0usize) += 1;
        }
        println!("Fabrication blockers: {counts:?}");
        let files = generate_gerber_files(&p, &lib);
        assert!(verify_gerber_outline(&p, &lib, &files).is_empty());
        verify_hdi_drills(&p, &files);
    }

    #[test]
    fn native_profile_gerber_retains_circle_and_fillet_arcs() {
        let mut project = Project::new("native-profile");
        project.board.outline = Some(core_rs::BoardOutline::Circle {
            center: [100., 200.],
            radius: 50.,
        });
        let files = generate_gerber_files(&project, &HashMap::new());
        let profile = &files["native-profile-Edge_Cuts.gm1"];
        assert_eq!(profile.matches("G02X").count(), 2, "{profile}");
        assert_eq!(profile.matches("G03X").count(), 0, "{profile}");
        assert!(profile.contains("I-50000J0D01*"), "{profile}");
        assert!(profile.contains("I50000J0D01*"), "{profile}");
        assert!(profile.contains("%TF.FileFunction,Profile,NP*%"));
        assert!(profile.trim_end().ends_with("M02*"));
        assert_eq!(
            profile.matches("D01*").count(),
            2,
            "No rectangle fallback: {profile}"
        );
        assert!(verify_gerber_outline(&project, &HashMap::new(), &files).is_empty());

        project.board.outline = Some(core_rs::BoardOutline::rectangle(
            0.,
            0.,
            100.,
            80.,
            core_rs::OutlineCorner::Fillet { size: 10. },
        ));
        let files = generate_gerber_files(&project, &HashMap::new());
        let profile = &files["native-profile-Edge_Cuts.gm1"];
        assert_eq!(profile.matches("G02X").count(), 4, "{profile}");
        assert_eq!(profile.matches("G03X").count(), 0, "{profile}");
        assert_eq!(profile.matches("D01*").count(), 8);
        assert!(verify_gerber_outline(&project, &HashMap::new(), &files).is_empty());

        if let Some(core_rs::BoardOutline::Polygon { vertices }) = &mut project.board.outline {
            vertices.reverse();
        }
        let files = generate_gerber_files(&project, &HashMap::new());
        assert_eq!(
            files["native-profile-Edge_Cuts.gm1"]
                .matches("G03X")
                .count(),
            4
        );
        assert!(verify_gerber_outline(&project, &HashMap::new(), &files).is_empty());
    }

    #[test]
    fn native_trace_interpolation_restores_linear_mode() {
        let mut project = Project::new("copper-arcs");
        for (i, bulge) in [1.0, -1.0].into_iter().enumerate() {
            project.board.traces.push(core_rs::BoardTrace {
                id: i.to_string(), layer: "front_copper".into(), net_name: Some("A".into()),
                x1: 20., y1: 30., x2: 40., y2: 30., width: 1., bulge,
            });
        }
        let files = generate_gerber_files(&project, &HashMap::new());
        let copper = files.values().find(|s| s.contains("G02X") && s.contains("G03X")).unwrap();
        assert!(copper.contains("I10000J0D01*"));
        assert!(copper.matches("D01*\nG01*").count()>=2);
    }

    #[test]
    fn gerber_outline_self_check_catches_arc_inversion_and_passes_corner_mounting_holes() {
        let mut project = Project::new("fillet-m2");
        // 58.0 x 70.0 mm board (580 x 700 canvas units) with R=5.0 mm (50 canvas) fillets.
        project.board.outline = Some(core_rs::BoardOutline::rectangle(
            0.,
            0.,
            580.,
            700.,
            core_rs::OutlineCorner::Fillet { size: 50. },
        ));
        // M2 mounting hole near corner fillet center (5.5, 5.5 mm = 55, 55 canvas).
        project
            .board
            .parts
            .push(part("h1", "H1", 55.0, 55.0, "front", 0.0));
        let mut hole = pth_pad("1", 0.0, Some(22.0), Some(22.0));
        hole.width = 38.0;
        hole.height = 38.0;
        let library = HashMap::from([(
            "m2".to_string(),
            ComponentFootprint {
                id: "m2".to_string(),
                footprint_ref: Some("Package:Test".to_string()),
                footprint_model: Some(FootprintModel {
                    width: 38.0,
                    height: 38.0,
                    body: FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 38.0,
                        height: 38.0,
                        round: None,
                    },
                    pads: vec![hole],
                    silk: vec![],
                }),
                ..Default::default()
            },
        )]);
        // Note: part() in test helper uses "Package:Test" and pad is centered at (19,19) -> (74,74) canvas inside outline.
        let mut files = generate_gerber_files(&project, &library);
        let issues = verify_gerber_outline(&project, &library, &files);
        assert!(issues.is_empty(), "{issues:?}");

        // Inject the exact G02->G03 regression and verify the self-check catches both
        // arc sweep/area corruption and the corner mounting hole falling outside.
        let corrupted = files["fillet-m2-Edge_Cuts.gm1"].replace("G02X", "G03X");
        files.insert("fillet-m2-Edge_Cuts.gm1".to_string(), corrupted);
        let caught = verify_gerber_outline(&project, &library, &files);
        assert!(!caught.is_empty(), "inverted G03 arcs must fail self-check");
        assert!(caught.iter().all(|i| i.code == "MFG_GERBER_OUTLINE_SELF_CHECK"));
        assert!(caught.iter().any(|i| i.message.contains("sweep") || i.message.contains("signed area")));
        assert!(caught.iter().any(|i| i.message.contains("falls outside")));
    }

    #[test]
    fn compound_mask_unites_only_overlapping_same_physical_pin() {
        let mut project = Project::new("mask-compound");
        project
            .board
            .parts
            .push(part("q1", "Q1", 100.0, 100.0, "front", 0.0));
        project.board.soldermask_expansion = Some(0.0);
        let mut library = placement_test_library();
        let mut a = pth_pad("5", 0.0, None, None);
        a.plated_through = Some(false);
        a.shape = Some("rect".into());
        a.round = Some(false);
        a.width = 20.0;
        a.height = 10.0;
        let mut b = a.clone();
        b.x = 10.0;
        library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads = vec![a, b];
        let flashes = collect_part_pad_flashes(&project, &library);
        let shapes = compound_mask_shapes(
            &flashes.iter().map(|x| &x.0).collect::<Vec<_>>(),
            0.5,
            &|x| x / 10.0,
            &|y| y / 10.0,
        );
        assert_eq!(shapes.len(), 1);
        // Exact 3.1 x 1.1 mm union; positive expansion must keep square corners.
        assert!((contour_area2(&shapes[0][0]).abs() as f64 / 2e8 - 3.41).abs() < 1e-9);
        let merged = generate_gerber_files(&project, &library);
        assert_eq!(
            merged["mask-compound-F_Mask.gts"].matches("G36*").count(),
            1
        );
        assert_eq!(
            merged["mask-compound-F_Mask.gts"].matches("D03*").count(),
            0
        );
        library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads[1]
            .pin = "6".into();
        let separate = generate_gerber_files(&project, &library);
        assert_eq!(
            separate["mask-compound-F_Mask.gts"].matches("D03*").count(),
            2
        );
        assert!(!separate["mask-compound-F_Mask.gts"].contains("G36*"));
        // Repeated pin numbers in disconnected lands must not bridge a gap.
        let pads = &mut library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads;
        pads[1].pin = "5".into();
        pads[1].x = 40.0;
        let separate = generate_gerber_files(&project, &library);
        assert_eq!(
            separate["mask-compound-F_Mask.gts"].matches("D03*").count(),
            2
        );
    }

    #[test]
    fn triangle_copper_region_tracks_each_physical_vertex_after_rotation_and_flip() {
        let mut library = placement_test_library();
        let model = library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap();
        let mut pad = pth_pad("1", 2., None, None);
        pad.width = 12.;
        pad.height = 6.;
        pad.round = Some(false);
        pad.shape = Some("right_triangle".into());
        pad.plated_through = Some(false);
        model.pads = vec![pad];
        let (width, height) = (model.width, model.height);
        for (rotation, flipped) in [(0., false), (90., false), (0., true), (270., true)] {
            let mut project = Project::new("tri");
            let mut device = part("u1", "U1", 100., 100., "front", rotation);
            device.flipped = flipped;
            project.board.parts.push(device);
            let flashes = collect_part_pad_flashes(&project, &library);
            let bounds = export_bounds(&project.board, &flashes);
            let files = generate_gerber_files(&project, &library);
            let copper = &files[if flipped {
                "tri-B_Cu.gbl"
            } else {
                "tri-F_Cu.gtl"
            }];
            let region = copper
                .split_once("G36*")
                .unwrap()
                .1
                .split_once("G37*")
                .unwrap()
                .0;
            assert_eq!(region.lines().filter(|l| l.starts_with('X')).count(), 4);
            for (x, y) in [(2., 0.), (14., 0.), (2., 6.)] {
                let (x, y) = crate::common::geometry::transform_footprint_point(
                    width, height, rotation, flipped, x, y,
                );
                let gx = gerber_coord((100. + x - bounds.min_x + 50.) / 10.);
                let gy = gerber_coord((bounds.max_y + 50. - 100. - y) / 10.);
                assert!(region.contains(&format!("X{gx}Y{gy}D")), "{region}");
            }
        }
    }

    #[test]
    fn square_and_rounded_lands_preserve_library_shape_on_copper_and_mask() {
        let mut project = Project::new("shape-r1");
        project.board.layer_count = 4;
        project
            .board
            .parts
            .push(part("j1", "J1", 100.0, 100.0, "front", 0.0));
        let mut library = placement_test_library();
        let mut pad = pth_pad("1", 0.0, Some(17.5), Some(17.5));
        // Real RA6T2 solder-wire terminal: square roundrect, not a circle.
        pad.width = 27.5;
        pad.height = 27.5;
        pad.shape = Some("roundrect".into());
        pad.round = Some(false);
        pad.roundrect_rratio = Some(0.1);
        library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads = vec![pad];
        let files = generate_gerber_files(&project, &library);
        for ext in ["F_Cu.gtl", "In1_Cu.g1", "In2_Cu.g2", "B_Cu.gbl"] {
            let content = &files[&format!("shape-r1-{ext}")];
            assert!(content.contains("21,1,2.20000,2.75000,0,0,0*"));
            assert!(content.contains("1,1,0.55000,1.10000,1.10000,0*"));
            assert!(!content.contains("C,2.7500*%"));
            assert_eq!(content.matches("%AMAIR_RR").count(), 1);
            assert!(!content.contains('$'));
            assert_eq!(content.matches("D03*").count(), 1);
        }
        for ext in ["F_Mask.gts", "B_Mask.gbs"] {
            let content = &files[&format!("shape-r1-{ext}")];
            assert!(content.contains("21,1,2.20000,2.85000,0,0,0*"));
            assert!(content.contains("1,1,0.65000,1.10000,1.10000,0*"));
        }
        assert!(files["shape-r1.drl"].contains("C1.7500"));
        project.board.soldermask_expansion = Some(0.0);
        let one_to_one = generate_gerber_files(&project, &library);
        for ext in ["F_Mask.gts", "B_Mask.gbs"] {
            let content = &one_to_one[&format!("shape-r1-{ext}")];
            assert!(content.contains("21,1,2.20000,2.75000,0,0,0*"));
            assert!(content.contains("1,1,0.55000,1.10000,1.10000,0*"));
            assert_eq!(content.matches("D03*").count(), 1);
        }
        for (name, content) in &files {
            if !name.contains("_Mask.") {
                assert_eq!(content, &one_to_one[name], "{name}");
            }
        }
        project.board.soldermask_expansion = None;
        assert_eq!(generate_gerber_files(&project, &library), files);
        let stored = &mut library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads[0];
        stored.shape = Some("rect".into());
        let files = generate_gerber_files(&project, &library);
        assert!(files["shape-r1-F_Cu.gtl"].contains("R,2.7500X2.7500*%"));
        assert!(!files["shape-r1-F_Cu.gtl"].contains("%AM"));
    }

    #[test]
    fn oval_and_roundrect_pads_rotate_and_flip_without_changing_drills() {
        let mut project = Project::new("shape-rotation");
        let mut placed = part("j1", "J1", 100.0, 100.0, "back", 90.0);
        placed.flipped = true;
        project.board.parts.push(placed);
        let mut library = placement_test_library();
        let mut pad = pth_pad("1", 0.0, Some(10.0), Some(10.0));
        pad.width = 30.0;
        pad.height = 20.0;
        pad.shape = Some("oval".into());
        library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads = vec![pad];
        let files = generate_gerber_files(&project, &library);
        assert!(files["shape-rotation-F_Cu.gtl"].contains("O,2.0000X3.0000*%"));
        assert!(files["shape-rotation-B_Mask.gbs"].contains("O,2.1000X3.1000*%"));
        let stored = &mut library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads[0];
        stored.shape = Some("roundrect".into());
        stored.roundrect_rratio = Some(0.25);
        let rounded = generate_gerber_files(&project, &library);
        assert!(rounded["shape-rotation-B_Cu.gbl"].contains("21,1,1.00000,3.00000,0,0,0*"));
        assert!(rounded["shape-rotation-B_Cu.gbl"].contains("1,1,1.00000,0.50000,1.00000,0*"));
        assert_eq!(files["shape-rotation.drl"], rounded["shape-rotation.drl"]);
    }

    /// Read-only clone preview for a user-selected part on a captured project.
    #[test]
    fn gerber_fields_escape_delimiters_backslashes_and_line_breaks() {
        assert_eq!(
            gerber_field("A,B%*\\\n電"),
            "A\\u002CB\\u0025\\u002A\\u005C\\u000A\\u96FB"
        );
        assert_eq!(gerber_field("/top/i/a/c/U1 GND"), "/top/i/a/c/U1 GND");
    }

    #[test]
    fn aperture_identity_includes_function_and_object_attributes_do_not_leak() {
        let mut b = GerberLayerBuilder::new();
        b.copper_metadata(Some("SMDPad,CuDef"), Some("GND"), Some(("U1", "3")));
        let pad = b.aperture("C,0.5500");
        b.body.push_str(&format!("D{}*\nX0Y0D03*\n", pad));
        b.copper_metadata(Some("ViaPad"), Some("VCC"), None);
        let via = b.aperture("C,0.5500");
        assert_ne!(pad, via);
        b.body.push_str(&format!("D{}*\nX100Y100D03*\n", via));
        b.copper_metadata(Some("ViaPad"), None, None);
        assert_eq!(via, b.aperture("C,0.5500"));
        let rendered = b.render("F.Cu", "Copper,L1,Top", "Positive");
        assert!(rendered.contains("%TD.AperFunction*%\nG01*"));
        let objects: Vec<_> = b.body.split("%TD*%\n").collect();
        assert!(objects[1].contains("%TO.P,U1,3*%"));
        assert!(objects[2].contains("%TO.N,VCC*%") && !objects[2].contains("TO.P"));
        assert!(!objects[3].contains("TO.N") && !objects[3].contains("TO.P"));
    }

    #[test]
    fn filled_capped_is_explicit_and_never_applies_to_component_or_mounting_holes() {
        let mut project = Project::new("via-process");
        let mut library = placement_test_library();
        library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads = vec![pth_pad("1", 0.0, Some(2.5), Some(2.5))];
        let mut mounting = library["test"].clone();
        mounting.footprint_ref = Some("MountingHole:Test".into());
        library.insert("mounting".into(), mounting);
        project
            .board
            .parts
            .push(part("j1", "J1", 0.0, 0.0, "front", 0.0));
        let mut h = part("h1", "H1", 100.0, 100.0, "front", 0.0);
        h.footprint_ref = "MountingHole:Test".into();
        project.board.parts.push(h);
        project.board.vias.push(BoardVia {
            id: "v1".into(),
            x: 60.0,
            y: 60.0,
            diameter: 5.5,
            drill: 2.5,
            net_name: Some("GND".into()),
            stack: None,
        });
        let normal = generate_gerber_files(&project, &library);
        let filled = generate_gerber_files_with_process(
            &project,
            &library,
            Some(GerberViaProcess::EpoxyFilledCapped),
        );
        assert!(!normal["via-process.drl"].contains("ViaDrill,VII"));
        let d = &filled["via-process.drl"];
        assert!(d.contains("TA.AperFunction,ViaDrill,VII\nT1C0.2500"));
        assert!(d.contains("TA.AperFunction,ComponentDrill\nT2C0.2500"));
        assert!(d.contains("TA.AperFunction,MechanicalDrill\nT3C0.2500"));
        assert!(!d.contains("ComponentDrill,VII") && !d.contains("MechanicalDrill,VII"));
        for (name, content) in &normal {
            if !name.ends_with(".drl") {
                assert_eq!(content, &filled[name]);
            }
        }
        let hits = |s: &str| {
            s.lines()
                .filter(|l| l.starts_with('X') || l.starts_with("G85"))
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(hits(&normal["via-process.drl"]), hits(d));
        assert_eq!(hits(d).len(), 3);
    }

    #[test]
    fn gerber_regions_drop_retraced_edges_after_quantization() {
        // Real RA6T2 back-copper clipped rectangle: the top edge walks left
        // and then returns across itself. Emit exactly the retained rectangle.
        let contours = gerber_region_contours(vec![
            [295000, 264400],
            [295000, 275600],
            [293900, 275600],
            [293900, 275600],
            [304500, 275600],
            [304500, 264400],
            [295000, 264400],
        ]);
        assert_eq!(
            contours,
            vec![vec![
                [295000, 264400],
                [295000, 275600],
                [304500, 275600],
                [304500, 264400],
            ]]
        );
        assert!(gerber_region_contours(vec![[0, 0], [10, 0], [20, 0], [10, 0], [0, 0]]).is_empty());
        // Another actual contour: quantizing its retraced arc leaves a
        // sub-grid crossing at x=145000. Retain the polygon, drop the spike.
        let rounded = gerber_region_contours(vec![
            [145104, 216249],
            [145000, 216194],
            [145000, 215000],
            [143564, 215000],
            [143963, 215487],
            [144496, 215924],
        ]);
        assert_eq!(rounded.len(), 1);
        assert!(!rounded[0].contains(&[145104, 216249]));
        assert!(rounded[0].contains(&[145000, 216194]));
    }

    #[test]
    fn gerber_regions_separate_islands_without_clearing_the_bridge() {
        // Two squares connected only by an out-and-back walk must produce
        // two regions, never a single self-touching contour or filled bridge.
        let contours = gerber_region_contours(vec![
            [0, 0],
            [10, 0],
            [10, 10],
            [0, 10],
            [0, 0],
            [-10, 0],
            [-20, 0],
            [-20, -10],
            [-10, -10],
            [-10, 0],
            [0, 0],
        ]);
        assert_eq!(contours.len(), 2);
        let mut areas: Vec<i128> = contours
            .iter()
            .map(|ring| {
                assert_eq!(ring.len(), 4);
                ring.iter()
                    .zip(ring.iter().cycle().skip(1))
                    .map(|(a, b)| a[0] as i128 * b[1] as i128 - b[0] as i128 * a[1] as i128)
                    .sum::<i128>()
                    .abs()
                    / 2
            })
            .collect();
        areas.sort();
        assert_eq!(areas, vec![100, 100]);
    }

    fn part(id: &str, refdes: &str, x: f64, y: f64, layer: &str, rotation: f64) -> BoardPart {
        BoardPart {
            lock: None,
            id: id.to_string(),
            component_id: id.to_string(),
            component_path: None,
            source_key: None,
            refdes: refdes.to_string(),
            footprint_ref: "Package:Test".to_string(),
            x,
            y,
            layer: layer.to_string(),
            rotation,
            flipped: false,
        }
    }

    fn placement_test_library() -> HashMap<String, ComponentFootprint> {
        HashMap::from([(
            "test".into(),
            ComponentFootprint {
                footprint_ref: Some("Package:Test".into()),
                footprint_model: Some(FootprintModel {
                    width: 40.0,
                    height: 20.0,
                    body: FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 40.0,
                        height: 20.0,
                        round: None,
                    },
                    pads: vec![],
                    silk: vec![],
                }),
                ..Default::default()
            },
        )])
    }

    #[test]
    fn placement_centres_transform_asymmetric_body_and_reject_missing_geometry() {
        let mut project = Project::new("centroid");
        let mut p = part("u1", "U1", 100.0, 200.0, "back", 90.0);
        p.flipped = true;
        project.board.parts.push(p);
        let mut library = placement_test_library();
        // Body centre (10,5), footprint centre (20,10). Mirror → (30,5),
        // rotate 90 → (25,20), world → (125,220), Gerber → (17.5,13).
        let model = library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap();
        model.body.width = 20.0;
        model.body.height = 10.0;
        let csv = generate_placement_csv(&project, &library).unwrap();
        assert!(
            csv.contains("17.5000,13.0000,bottom,270.0000,/top/c/u1,true"),
            "{csv}"
        );
        assert!(generate_placement_csv(&project, &HashMap::new()).is_err());
        library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .body
            .width = f64::NAN;
        assert!(generate_placement_csv(&project, &library).is_err());
    }

    #[test]
    fn placement_csv_is_sorted_converts_units_and_reflects_bottom_rotation() {
        let mut project = Project::new("hub-r1");
        project.board.parts = vec![
            part("part-r2", "R2", 125.0, 250.0, "back", 90.0),
            part("part-r1", "R1", 10.0, 20.0, "front", 450.0),
        ];

        assert_eq!(
            generate_placement_csv(&project, &placement_test_library()).unwrap(),
            concat!(
                "refdes,value,footprint,x_mm,y_mm,side,rotation,component_path,mirrored\n",
                "R1,N/A,Package:Test,8.0000,32.0000,top,270.0000,/top/c/part-r1,false\n",
                "R2,N/A,Package:Test,19.5000,9.0000,bottom,270.0000,/top/c/part-r2,false\n",
            )
        );
    }

    #[test]
    fn placement_csv_uses_the_resolved_schematic_value() {
        let mut project = Project::new("hub-r1");
        project
            .schematic
            .modules
            .get_mut(&project.schematic.top_module_id)
            .unwrap()
            .components
            .push(Component {
                id: "part-c1".to_string(),
                refdes: "C1".to_string(),
                value: "10 uF".to_string(),
                footprint_ref: Some("Package:Test".to_string()),
                symbol_ref: None,
            });
        project
            .board
            .parts
            .push(part("part-c1", "C1", 0.0, 0.0, "front", 0.0));

        assert!(generate_placement_csv(&project, &placement_test_library())
            .unwrap()
            .contains("C1,10 uF,Package:Test"));
    }

    #[test]
    fn assembly_svg_uses_rotated_part_world_bbox_and_centre() {
        let mut project = Project::new("assembly-r1");
        project
            .board
            .parts
            .push(part("r1", "R1", 10.0, 20.0, "front", 90.0));
        let library = HashMap::from([(
            "rotated".to_string(),
            ComponentFootprint {
                id: "rotated".to_string(),
                footprint_ref: Some("Package:Test".to_string()),
                footprint_model: Some(FootprintModel {
                    width: 40.0,
                    height: 20.0,
                    body: FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 40.0,
                        height: 20.0,
                        round: None,
                    },
                    pads: vec![],
                    silk: vec![],
                }),
                ..Default::default()
            },
        )]);

        let svg = generate_assembly_svg(&project, &library);
        assert!(svg.contains("<rect x=\"20.00\" y=\"10.00\" width=\"20.00\" height=\"40.00\"/>"));
        assert!(svg.contains("<circle cx=\"30.00\" cy=\"30.00\" r=\"1.5\"/>"));
    }

    fn pth_pad(
        pin: &str,
        x: f64,
        hole_width: Option<f64>,
        hole_height: Option<f64>,
    ) -> FootprintPad {
        FootprintPad {
            pin: pin.to_string(),
            x,
            y: 0.0,
            width: 30.0,
            height: 30.0,
            round: Some(true),
            shape: Some("circle".to_string()),
            angle: Some(0.0),
            roundrect_rratio: None,
            plated_through: Some(true),
            hole_diameter: hole_width,
            hole_shape: Some("oval".to_string()),
            hole_width,
            hole_height,
            opposite_side: None,
        }
    }

    #[test]
    fn gerber_emits_via_and_rotated_pth_round_and_slot_drills() {
        let mut project = Project::new("drill-r1");
        project
            .board
            .parts
            .push(part("j1", "J1", 100.0, 200.0, "front", 90.0));
        project.board.vias.push(BoardVia {
            id: "v1".to_string(),
            x: 50.0,
            y: 50.0,
            diameter: 20.0,
            drill: 10.0,
            net_name: None,
            stack: None,
        });
        let library = HashMap::from([(
            "pth".to_string(),
            ComponentFootprint {
                id: "pth".to_string(),
                footprint_ref: Some("Package:Test".to_string()),
                footprint_model: Some(FootprintModel {
                    width: 80.0,
                    height: 40.0,
                    body: FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 80.0,
                        height: 40.0,
                        round: None,
                    },
                    pads: vec![
                        pth_pad("1", 0.0, Some(10.0), Some(10.0)),
                        pth_pad("2", 40.0, Some(10.0), Some(30.0)),
                    ],
                    silk: vec![],
                }),
                ..Default::default()
            },
        )]);
        let drill = &generate_gerber_files(&project, &library)["drill-r1.drl"];
        let (header, body) = drill.split_once("%\n").unwrap();
        assert!(header.lines().any(|line| line == "G90"));
        assert!(!body.lines().any(|line| line == "G90"));
        assert!(drill.contains("T1C1.0000")); // Via and component drill must have distinct tools.
        assert!(drill.contains("T2C1.0000"));
        assert!(drill.contains("TA.AperFunction,ViaDrill"));
        assert!(drill.contains("TA.AperFunction,ComponentDrill"));
        assert_eq!(drill.matches("T1\n").count(), 1);
        // A complete start/G85/end block prevents a long diagonal from the
        // preceding round hole when an independent CAM reader loads the file.
        let slots: Vec<_> = drill.lines().filter(|line| line.contains("G85")).collect();
        assert_eq!(slots, vec!["X14.5000Y6.5000G85X16.5000Y6.5000"]);
        assert_eq!(
            drill
                .lines()
                .filter(|line| line.starts_with('X') && !line.contains("G85"))
                .count(),
            2
        );
        assert!(drill.trim_end().ends_with("M30"));
    }

    fn zone(id: &str, net: &str, x0: f64, x1: f64) -> BoardZone {
        BoardZone {
            id: id.to_string(),
            layer: "front_copper".to_string(),
            net_name: net.to_string(),
            outline: vec![[x0, 0.0], [x1, 0.0], [x1, 100.0], [x0, 100.0]],
            clearance: 5.0,
            edge_clearance: 0.0,
            thermal_relief: false,
            spoke_width: 0.0,
        }
    }

    #[test]
    fn touching_clearances_emit_separate_simple_gerber_holes() {
        let pour = RenderPour {
            regions: None,
            fill_stale: false,
            id: "touching-holes".into(),
            net: "GND".into(),
            layer: "front_copper".into(),
            outline: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]],
            edge_clearance: 0.0,
            spokes: vec![],
            knockouts: vec![
                PourKnockout::Rect {
                    x: 20.0,
                    y: 20.0,
                    w: 20.0,
                    h: 20.0,
                },
                PourKnockout::Rect {
                    x: 40.0,
                    y: 40.0,
                    w: 20.0,
                    h: 20.0,
                },
            ],
        };
        let shapes = filled_pour_shapes(&pour, &|x| x / 10.0, &|y| y / 10.0);
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes[0].len(), 3);
        for contour in &shapes[0] {
            let vertices: std::collections::HashSet<_> =
                contour.iter().map(|p| (p.x, p.y)).collect();
            assert_eq!(
                vertices.len(),
                contour.len(),
                "G36 contour must not revisit a touching junction"
            );
        }
        let area2: i128 = shapes[0].iter().map(|c| contour_area2(c)).sum();
        assert_eq!(
            area2,
            2 * (100_000_i128 * 100_000 - 2 * 20_000_i128 * 20_000)
        );
    }

    #[test]
    fn adjoining_diagonal_pours_have_no_foreign_copper_sliver() {
        // A foreign circular land straddles an oblique subdivision. The old
        // independently rounded clipped clears left a conductive seam here.
        let make = |outline| RenderPour {
            regions: None,
            fill_stale: false,
            id: "seam".into(),
            net: "GND".into(),
            layer: "front_copper".into(),
            outline,
            edge_clearance: 0.0,
            spokes: vec![],
            knockouts: vec![PourKnockout::Disc {
                x: 50.0,
                y: 36.5173,
                r: 8.0,
            }],
        };
        let a = make(vec![[0.0, 0.0], [100.0, 0.0], [100.0, 73.0346]]);
        let b = make(vec![
            [0.0, 0.0],
            [100.0, 73.0346],
            [100.0, 100.0],
            [0.0, 100.0],
        ]);
        let mut pieces = filled_pour_shapes(&a, &|x| x / 10.0, &|y| y / 10.0);
        pieces.extend(filled_pour_shapes(&b, &|x| x / 10.0, &|y| y / 10.0));
        let shapes = Overlay::from_subj(&pieces).overlay(OverlayRule::Subject, FillRule::NonZero);
        assert_eq!(
            shapes.len(),
            1,
            "same-net seam must remain conducting outside the clearance"
        );
        assert_eq!(
            shapes[0].len(),
            2,
            "the foreign land must leave one closed clearance hole"
        );
        let hole: Vec<_> = shapes[0][1]
            .iter()
            .map(|p| [p.x as f64, p.y as f64])
            .collect();
        // Sample the former sliver at sub-output-grid offsets on both sides
        // of the diagonal, including the complete foreign land diameter.
        for i in -60..=60 {
            let x = 50.0 + i as f64 / 10.0;
            for offset in [-0.0001, 0.0, 0.0001] {
                let y = x * 0.730346 + offset;
                assert!(point_in_polygon(x * 1000.0, y * 1000.0, &hole));
            }
        }
    }

    #[test]
    fn pour_knockouts_never_clear_a_neighbouring_pour() {
        // Pour A (0..100) and pour B (102..200) abut. A's own via sits 3 units
        // from B, so B must clear around it — but only inside B's outline.
        let mut project = Project::new("pours-r1");
        project.board.zones.push(zone("a", "A", 0.0, 100.0));
        project.board.zones.push(zone("b", "B", 102.0, 200.0));
        project.board.vias.push(BoardVia {
            id: "v1".to_string(),
            x: 95.0,
            y: 50.0,
            diameter: 6.0,
            drill: 3.0,
            net_name: Some("A".to_string()),
            stack: None,
        });
        let files = generate_gerber_files(&project, &HashMap::new());
        let front = &files["pours-r1-F_Cu.gtl"];
        assert!(front.contains("G36*"));
        assert!(!front.contains("AIR_POUR"));
        let model = build_board_render_model(&project, &HashMap::new());
        let shapes = filled_pour_shapes(&model.pours[1], &|x| x / 10.0, &|y| y / 10.0);
        assert!(!shapes.is_empty());
        // Every emitted positive contour stays inside B. Its clearance can
        // no longer delete the copper at A's via outside B.
        assert!(shapes
            .iter()
            .flat_map(|s| s.iter())
            .flatten()
            .all(|p| p.x >= gerber_coord(10.2)));
    }

    #[test]
    fn four_layer_gerbers_are_identified_by_x2_attributes_and_protel_extensions() {
        let mut project = Project::new("stack-r1");
        project.board.layer_count = 4;
        project.board.zones.push(zone("a", "A", 0.0, 100.0));
        let files = generate_gerber_files(&project, &HashMap::new());
        for (name, function) in [
            ("stack-r1-F_Cu.gtl", "Copper,L1,Top"),
            ("stack-r1-In1_Cu.g1", "Copper,L2,Inr"),
            ("stack-r1-In2_Cu.g2", "Copper,L3,Inr"),
            ("stack-r1-B_Cu.gbl", "Copper,L4,Bot"),
            ("stack-r1-Edge_Cuts.gm1", "Profile,NP"),
        ] {
            let content = files
                .get(name)
                .unwrap_or_else(|| panic!("missing {name}: {:?}", files.keys()));
            assert!(
                content.contains(&format!("%TF.FileFunction,{function}*%")),
                "{name}"
            );
            assert!(content.ends_with("M02*\n"));
        }
        assert!(files["stack-r1.drl"].contains("TF.FileFunction,Plated,1,4,PTH"));
    }

    #[test]
    fn non_plated_holes_carry_no_copper_and_drill_in_their_own_file() {
        let mut project = Project::new("npth-r1");
        project
            .board
            .parts
            .push(part("h1", "H1", 100.0, 100.0, "front", 0.0));
        let mut hole = pth_pad("", 0.0, Some(22.0), Some(22.0));
        hole.width = 22.0;
        hole.height = 22.0;
        hole.plated_through = Some(false);
        hole.hole_shape = Some("circle".to_string());
        let library = HashMap::from([(
            "pth".to_string(),
            ComponentFootprint {
                id: "pth".to_string(),
                footprint_ref: Some("Package:Test".to_string()),
                footprint_model: Some(FootprintModel {
                    width: 32.0,
                    height: 32.0,
                    body: FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 32.0,
                        height: 32.0,
                        round: None,
                    },
                    pads: vec![hole],
                    silk: vec![],
                }),
                ..Default::default()
            },
        )]);
        let files = generate_gerber_files(&project, &library);
        for copper in ["npth-r1-F_Cu.gtl", "npth-r1-B_Cu.gbl"] {
            assert!(
                !files[copper].contains("D03*"),
                "{copper} must carry no copper for a hole"
            );
        }
        let npth = &files["npth-r1-NPTH.drl"];
        assert!(npth.contains("TF.FileFunction,NonPlated,1,2,NPTH"));
        assert!(npth.contains("T1C2.2000"));
        assert_eq!(npth.lines().filter(|l| l.starts_with('X')).count(), 1);
        assert!(!files["npth-r1.drl"].lines().any(|l| l.starts_with('X')));
        // Exposed on both sides, like KiCad's *.Mask hole.
        assert!(files["npth-r1-F_Mask.gts"].contains("D03*"));
        assert!(files["npth-r1-B_Mask.gbs"].contains("D03*"));
    }

    #[test]
    fn pth_drill_validation_rejects_missing_or_non_cardinal_oval_holes() {
        let missing = GerberFlash {
            angle: 0.0,
            refdes: "J1".into(),
            component_path: None,
            pin: "1".into(),
            net: None,
            mechanical: false,
            cx: 0.0,
            cy: 0.0,
            w: 10.0,
            h: 10.0,
            shape: "circle".into(),
            roundrect_rratio: 0.0,
            plated: true,
            npth: false,
            hole_width: 0.0,
            hole_height: 0.0,
            hole_angle: 0.0,
        };
        assert!(validate_pth_drills(&[(missing, false)]).is_err());
        let angled = GerberFlash {
            angle: 0.0,
            refdes: "J1".into(),
            component_path: None,
            pin: "1".into(),
            net: None,
            mechanical: false,
            cx: 0.0,
            cy: 0.0,
            w: 10.0,
            h: 10.0,
            shape: "circle".into(),
            roundrect_rratio: 0.0,
            plated: true,
            npth: false,
            hole_width: 10.0,
            hole_height: 20.0,
            hole_angle: 45.0,
        };
        assert!(validate_pth_drills(&[(angled, false)]).is_err());
    }

    #[test]
    fn stored_silk_survives_legacy_deserialization_and_clips_on_the_part_side() {
        let legacy: FootprintModel = serde_json::from_str(
            r#"{"width":80.0,"height":40.0,"body":{"x":0.0,"y":0.0,"width":80.0,"height":40.0,"round":null},"pads":[]}"#,
        ).unwrap();
        assert!(legacy.silk.is_empty());

        let mut project = Project::new("silk-r1");
        project
            .board
            .parts
            .push(part("j1", "J1", 0.0, 0.0, "front", 0.0));
        let library = HashMap::from([(
            "silk".to_string(),
            ComponentFootprint {
                id: "silk".to_string(),
                footprint_ref: Some("Package:Test".to_string()),
                footprint_model: Some(FootprintModel {
                    width: 80.0,
                    height: 40.0,
                    body: FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 80.0,
                        height: 40.0,
                        round: None,
                    },
                    pads: vec![pth_pad("1", 0.0, Some(10.0), Some(10.0))],
                    silk: vec![
                        KicadSilkDto {
                            side: "front".to_string(),
                            width: 1.0,
                            points: vec![[0.0, 39.0], [80.0, 39.0]],
                        },
                        KicadSilkDto {
                            side: "front".to_string(),
                            width: 1.0,
                            points: vec![[0.0, 15.0], [80.0, 15.0]],
                        },
                    ],
                }),
                ..Default::default()
            },
        )]);
        let pads = vec![crate::common::footprint::BoardPad {
            angle: 0.0,
            shape: String::new(),
            roundrect_rratio: 0.25,
            refdes: "J1".to_string(),
            component_id: "j1".to_string(),
            component_path: None,
            pin: "1".to_string(),
            net: None,
            cx: 15.0,
            cy: 15.0,
            w: 30.0,
            h: 30.0,
            part_cx: 40.0,
            part_cy: 20.0,
            side: "front".to_string(),
            plated: false,
            round: true,
        }];
        let silk = crate::board::build_board_silk(&project, &library, &pads);
        assert_eq!(silk.len(), 1); // crossing stroke is clipped away; safe stroke remains.
        assert_eq!(silk[0].side, "front");
        assert!(generate_gerber_files(&project, &library).contains_key("silk-r1-F_Silkscreen.gto"));

        project.board.parts[0].flipped = true;
        let flipped = crate::board::build_board_silk(&project, &library, &pads);
        assert_eq!(flipped[0].side, "back");
    }

    #[test]
    fn hierarchical_exports_keep_repeated_instance_references_unique() {
        let mut project = Project::new("hub-r1");
        project.schematic.modules.insert(
            "port".to_string(),
            SchematicModule {
                id: "port".to_string(),
                name: "Port".to_string(),
                interface_version: 1,
                description: None,
                ports: vec![],
                components: vec![Component {
                    id: "r1".to_string(),
                    refdes: "R1".to_string(),
                    value: "10k".to_string(),
                    footprint_ref: Some("R_0603".to_string()),
                    symbol_ref: None,
                }],
                instances: vec![],
                nets: vec![HierarchicalNet {
                    name: "SIG".to_string(),
                    endpoints: vec![NetEndpoint::ComponentPin {
                        component_id: "r1".to_string(),
                        pin: "1".to_string(),
                    }],
                }],
                layout: Default::default(),
            },
        );
        project
            .schematic
            .modules
            .get_mut(&project.schematic.top_module_id)
            .unwrap()
            .instances = vec![
            ModuleInstance {
                id: "port-a".to_string(),
                refdes: "PORT_A".to_string(),
                module_id: "port".to_string(),
                expected_interface_version: 1,
                parameters: Default::default(),
            },
            ModuleInstance {
                id: "port-b".to_string(),
                refdes: "PORT_B".to_string(),
                module_id: "port".to_string(),
                expected_interface_version: 1,
                parameters: Default::default(),
            },
        ];

        let rows = build_bom_rows(&project);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].quantity, 2);
        assert_eq!(
            rows[0].references,
            vec![
                "PORT_A/R1 (/top/i/port-a/c/r1)".to_string(),
                "PORT_B/R1 (/top/i/port-b/c/r1)".to_string(),
            ]
        );

        let nets = build_netlist_json(&project);
        assert_eq!(nets.len(), 2);
        assert_eq!(
            nets[0].resolved_pins[0].refdes,
            "PORT_A/R1 (/top/i/port-a/c/r1)"
        );
        assert_eq!(
            nets[1].resolved_pins[0].refdes,
            "PORT_B/R1 (/top/i/port-b/c/r1)"
        );

        let mut left = part("placed-a", "R1", 0.0, 0.0, "front", 0.0);
        left.component_id = "r1".to_string();
        left.component_path = Some(ComponentInstancePath::parse("/top/i/port-a/c/r1").unwrap());
        let mut right = part("placed-b", "R1", 10.0, 0.0, "front", 0.0);
        right.component_id = "r1".to_string();
        right.component_path = Some(ComponentInstancePath::parse("/top/i/port-b/c/r1").unwrap());
        project.board.parts = vec![left, right];
        let placement = generate_placement_csv(&project, &placement_test_library()).unwrap();
        assert!(placement.contains("PORT_A/R1,10k,Package:Test,7.0000"));
        assert!(placement.contains("PORT_B/R1,10k,Package:Test,8.0000"));

        let mut library = placement_test_library();
        let mut pad = pth_pad("1", 0.0, None, None);
        pad.plated_through = Some(false);
        library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads = vec![pad];
        let files = generate_gerber_files(&project, &library);
        let front = &files["hub-r1-F_Cu.gtl"];
        assert!(front.contains("%TO.P,R1@/top/i/port-a/c/r1,1*%"));
        assert!(front.contains("%TO.P,R1@/top/i/port-b/c/r1,1*%"));
        assert!(front.contains("%TO.N,port-a/SIG*%"));
        assert!(front.contains("%TO.N,port-b/SIG*%"));

        let assembly = generate_assembly_svg(&project, &HashMap::new());
        assert_eq!(assembly.matches("data-refdes=").count(), 2);
        assert!(assembly.contains("data-refdes=\"PORT_A/R1\""));
        assert!(assembly.contains("data-refdes=\"PORT_B/R1\""));
        assert!(assembly.contains("data-component-path=\"/top/i/port-a/c/r1\""));
        assert!(assembly.contains("blue=top, orange dashed=bottom"));
    }

    #[test]
    fn jlcpcb_cpl_normalizes_negative_zero_and_assembly_svg_marks_pin1() {
        let mut project = Project::new("cpl-pin1");
        project.schematic.components.push(Component {
            id: "u1".into(),
            refdes: "U1".into(),
            value: "USBLC6-2SC6".into(),
            footprint_ref: Some("Package_TO_SOT_SMD:SOT-23-6".into()),
            symbol_ref: None,
        });
        project.schematic.synchronize_top_module_from_legacy_view();
        let mut p = part("u1-p", "U1", 100.0, 100.0, "front", -0.0);
        p.component_id = "u1".into();
        p.component_path = Some(ComponentInstancePath::parse("/top/c/u1").unwrap());
        p.footprint_ref = "Package_TO_SOT_SMD:SOT-23-6".into();
        project.board.parts.push(p);

        let mut lib = placement_test_library();
        let mut entry = lib.remove("test").unwrap();
        entry.id = "sot".into();
        entry.footprint_ref = Some("Package_TO_SOT_SMD:SOT-23-6".into());
        let mut pad1 = pth_pad("1", 0.0, None, None);
        pad1.plated_through = Some(false);
        entry.footprint_model.as_mut().unwrap().pads = vec![pad1];
        lib.insert("sot".into(), entry);

        let generic = generate_placement_csv(&project, &lib).unwrap();
        assert!(!generic.contains("-0.0000"), "{generic}");

        let cpl = generate_jlcpcb_cpl_csv(&project, &lib, true).unwrap();
        assert!(cpl.contains("U1,"), "{cpl}");
        assert!(cpl.contains(",270.00\r\n"), "{cpl}");
        assert!(!cpl.contains("-0.00"), "{cpl}");

        let svg = generate_assembly_svg(&project, &lib);
        assert!(svg.contains("class=\"pin1-board\""), "{svg}");
        assert!(svg.contains("data-orientation-source=\"package_heuristic\""), "{svg}");
        assert!(svg.contains("data-cpl-offset=\"270\""), "{svg}");
    }

    #[test]
    fn explicit_edge_contact_keeps_copper_and_mask_but_has_no_assembly_outputs() {
        let mut project = Project::new("edge");
        project.board.parts.push(part("j", "JP1", 100., 100., "front", 0.));
        project.schematic.modules.get_mut(&project.schematic.top_module_id).unwrap()
            .components.push(Component {
                id: "j".into(),
                refdes: "JP1".into(),
                value: "test".into(),
                footprint_ref: Some("Package:Test".into()),
                symbol_ref: None,
            });
        let mut lib = placement_test_library();
        let mut pad = pth_pad("1", 0., None, None);
        pad.plated_through = Some(false);
        lib.get_mut("test").unwrap().footprint_model.as_mut().unwrap().pads = vec![pad];
        let before = generate_gerber_files(&project, &lib);
        assert!(before.contains_key("edge-F_Paste.gtp"));
        assert_eq!(build_bom_rows(&project).len(), 1);
        assert_eq!(placement_rows(&project, &lib).unwrap().len(), 1);
        let path = board_part_component_path(&project.board.parts[0]).unwrap();
        let selection = core_rs::model::SourcingSelection {
            expected_value: "test".into(), expected_footprint: "Package:Test".into(),
            method: core_rs::model::AssemblyMethod::NotAssembled,
            exclusion_reason: Some("DNP".into()), candidate_id: None,
            catalog_revision: "test".into(), candidate_fingerprint: None,
        };
        project.sourcing = Some(core_rs::model::SourcingPlan {
            board_quantity: 1, selections: [(path.clone(), selection)].into(),
            rotation_reviews: vec![],
        });
        let dnp = generate_gerber_files(&project, &lib);
        assert!(!dnp.contains_key("edge-F_Paste.gtp"));
        assert_eq!(before["edge-F_Cu.gtl"], dnp["edge-F_Cu.gtl"]);
        project.sourcing.as_mut().unwrap().selections.get_mut(&path).unwrap()
            .expected_value = "stale".into();
        assert_eq!(generate_gerber_files(&project, &lib), before);
        project.sourcing = None;
        project.library.footprints.insert("Package:Test".into(),
            serde_json::json!({"fabrication_role":"edge_contact"}));
        let after = generate_gerber_files(&project, &lib);
        assert!(!after.contains_key("edge-F_Paste.gtp"));
        for key in ["edge-F_Cu.gtl", "edge-F_Mask.gts"] {
            assert_eq!(before[key], after[key]);
        }
        assert!(build_bom_rows(&project).is_empty());
        assert!(placement_rows(&project, &lib).unwrap().is_empty());
    }

    #[test]
    fn solder_paste_gerber_segments_thermal_pads_and_excludes_fiducials_and_holes() {
        let mut project = Project::new("paste-r1");
        project
            .board
            .parts
            .push(part("u1", "U1", 100.0, 100.0, "front", 0.0));
        project
            .board
            .parts
            .push(part("fid1", "FID1", 20.0, 20.0, "front", 0.0));
        project
            .board
            .parts
            .push(part("h1", "H1", 200.0, 200.0, "front", 0.0));

        let mut smd = pth_pad("1", 0.0, None, None);
        smd.plated_through = Some(false);
        smd.width = 6.0;
        smd.height = 12.0;

        let mut thermal = pth_pad("9", 20.0, None, None);
        thermal.plated_through = Some(false);
        thermal.width = 40.0; // 4.0 x 4.0 mm exposed pad
        thermal.height = 40.0;

        let mut fid = pth_pad("1", 0.0, None, None);
        fid.plated_through = Some(false);
        fid.width = 10.0;
        fid.height = 10.0;

        let hole = pth_pad("1", 0.0, Some(22.0), Some(22.0));

        let mut lib = HashMap::new();
        let mut u1_fp = placement_test_library().remove("test").unwrap();
        u1_fp.id = "qfn".into();
        u1_fp.footprint_ref = Some("Package_DFN_QFN:QFN-8".into());
        u1_fp.footprint_model.as_mut().unwrap().pads = vec![smd, thermal];
        project.board.parts[0].footprint_ref = "Package_DFN_QFN:QFN-8".into();
        lib.insert("qfn".into(), u1_fp);

        let mut fid_fp = placement_test_library().remove("test").unwrap();
        fid_fp.id = "fid".into();
        fid_fp.footprint_ref = Some("Fiducial:Fiducial_1mm_Mask2mm".into());
        fid_fp.footprint_model.as_mut().unwrap().pads = vec![fid];
        project.board.parts[1].footprint_ref = "Fiducial:Fiducial_1mm_Mask2mm".into();
        lib.insert("fid".into(), fid_fp);

        let mut h_fp = placement_test_library().remove("test").unwrap();
        h_fp.id = "mh".into();
        h_fp.footprint_ref = Some("MountingHole:MountingHole_2.2mm_M2".into());
        h_fp.footprint_model.as_mut().unwrap().pads = vec![hole];
        project.board.parts[2].footprint_ref = "MountingHole:MountingHole_2.2mm_M2".into();
        lib.insert("mh".into(), h_fp);

        let files = generate_gerber_files(&project, &lib);
        let f_paste = files
            .get("paste-r1-F_Paste.gtp")
            .expect("F_Paste.gtp should be emitted");
        assert!(f_paste.contains("%TF.FileFunction,Paste,Top*%"));
        assert!(!files.contains_key("paste-r1-B_Paste.gbp"));

        // 1 normal SMD pad + 3x3=9 windowpane apertures = 10 flashes (fiducial and hole excluded).
        assert_eq!(f_paste.matches("D03*").count(), 10, "{f_paste}");

        // Verify windowpane coverage of the 4.0 x 4.0 mm thermal pad is in 50%..70%.
        let thermal_flash = collect_part_pad_flashes(&project, &lib)
            .into_iter()
            .find(|(f, _)| f.refdes == "U1" && f.pin == "9")
            .unwrap()
            .0;
        let panes = paste_apertures_for_pad(&project.board, &thermal_flash);
        assert!(panes.len() >= 4, "{panes:?}");
        let coverage: f64 = panes.iter().map(|p| p.w * p.h).sum::<f64>()
            / (thermal_flash.w * thermal_flash.h);
        assert!(
            (0.50..=0.70).contains(&coverage),
            "unexpected thermal pad paste coverage {coverage:.3}"
        );
    }
}
