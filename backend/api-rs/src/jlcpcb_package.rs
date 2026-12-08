//! One JLCPCB order package from one project revision.
//!
//! Gerber/Excellon, the supplier BOM, the CPL, a pin-1/rotation checklist, the
//! excluded-part list, a README and a manifest all come from the same revision
//! and the same coordinate frame, so a reviewer never reconciles files made at
//! different times by different scripts. Placement uses the Gerber export
//! bounds as its origin; bottom-side XY stays in the common top view and is
//! never mirrored a second time. Rotation is only as good as the reviewed
//! (catalog part, footprint) correction, and every assembled part without one
//! is listed as unverified rather than silently trusted.
use crate::auth::State;
use crate::export::{generate_gerber_files_with_process, placement_rows, PlacementRow};
use crate::manufacturing_status::{manufacturing_status, ManufacturingStatus, StageStatus};
use crate::routes::sourcing::{catalog, jlc_bom, sourcing_view};
use crate::{project_revision, AppState, ComponentFootprint};
use axum::{
    extract::{Path, Query},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use core_rs::Project;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Default, Deserialize)]
pub(crate) struct PackageQuery {
    /// Build even with blockers; every file is then marked DRAFT.
    #[serde(default)]
    draft: bool,
    /// "json" (default) or "zip".
    #[serde(default)]
    format: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Package {
    project_id: String,
    project_revision: String,
    catalog_revision: String,
    draft: bool,
    ready_to_order: bool,
    checks: Value,
    files: BTreeMap<String, String>,
}

fn csv_cell(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

struct AssembledPart<'a> {
    designator: String,
    candidate_id: Option<String>,
    row: &'a PlacementRow,
    offset: Option<i32>,
    orientation: &'static str,
}

/// Build every file of the package. Errors are blockers that a non-draft
/// package must not paper over.
pub(crate) fn build_package(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    status: &ManufacturingStatus,
    draft: bool,
) -> Result<Package, Value> {
    let cat = catalog();
    let view = sourcing_view(project, &cat).map_err(|error| json!({ "sourcing": error }))?;
    let bom = jlc_bom(project, &cat, draft).map_err(|error| json!({ "bom": error }))?;
    let fabrication = status
        .stages
        .iter()
        .find(|stage| stage.id == "fabrication_files")
        .expect("status always has a fabrication stage");
    if fabrication.status != StageStatus::Pass && !draft {
        return Err(json!({
            "fabrication_files": fabrication.reason,
            "blockers": fabrication.evidence,
        }));
    }
    let rows = placement_rows(project, library).map_err(|error| json!({ "placement": error }))?;
    let by_path: HashMap<String, &PlacementRow> = rows
        .iter()
        .filter_map(|row| Some((row.component_path.as_ref()?.to_string(), row)))
        .collect();
    let reviews = project
        .sourcing
        .as_ref()
        .map(|plan| plan.rotation_reviews.clone())
        .unwrap_or_default();

    let mut assembled = Vec::new();
    let mut excluded = Vec::new();
    let mut unplaced = Vec::new();
    for group in view["groups"].as_array().into_iter().flatten() {
        let status = group["status"].as_str().unwrap_or_default();
        let footprint = group["footprint_ref"].as_str().unwrap_or_default();
        for member in group["members"].as_array().into_iter().flatten() {
            let designator = member["refdes"].as_str().unwrap_or_default().to_string();
            let path = member["component_path"].as_str().unwrap_or_default();
            match status {
                "hand" => {
                    excluded.push((designator, "hand", "purchased; fitted by hand".to_string()))
                }
                "not_assembled" => excluded.push((
                    designator,
                    "not_assembled",
                    group["exclusion_reason"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                )),
                _ => {
                    let Some(row) = by_path.get(path) else {
                        unplaced.push(designator);
                        continue;
                    };
                    let candidate_id = group["candidate_id"].as_str().map(str::to_string);
                    let review = candidate_id.as_ref().and_then(|id| {
                        reviews.iter().find(|review| {
                            &review.candidate_id == id && review.footprint_ref == footprint
                        })
                    });
                    assembled.push(AssembledPart {
                        designator,
                        candidate_id,
                        row,
                        offset: review.map(|review| review.rotation_offset_deg),
                        orientation: match review {
                            Some(review) if review.status == "verified" => "verified",
                            Some(_) => "review_pending",
                            None => "no_review",
                        },
                    });
                }
            }
        }
    }
    if !unplaced.is_empty() && !draft {
        return Err(json!({ "unplaced_assembled_parts": unplaced }));
    }
    assembled.sort_by(|a, b| a.designator.cmp(&b.designator));
    excluded.sort();

    let mut cpl = String::from("Designator,Mid X,Mid Y,Layer,Rotation\r\n");
    let mut checklist = String::from(
        "Designator,Layer,Footprint,JLCPCB Part #,Export Rotation,Rotation Offset,CPL Rotation,Orientation,Pin1 Pad,Pin1 X,Pin1 Y\r\n",
    );
    for part in &assembled {
        let rotation = (part.row.rotation + f64::from(part.offset.unwrap_or(0))).rem_euclid(360.0);
        let layer = if part.row.bottom { "Bottom" } else { "Top" };
        cpl.push_str(&format!(
            "{},{:.4},{:.4},{},{:.2}\r\n",
            csv_cell(&part.designator),
            part.row.x_mm,
            part.row.y_mm,
            layer,
            rotation
        ));
        let (pin, px, py) = part
            .row
            .pin1_mm
            .clone()
            .map(|(pin, x, y)| (pin, format!("{x:.4}"), format!("{y:.4}")))
            .unwrap_or_default();
        checklist.push_str(&format!(
            "{},{},{},{},{:.2},{},{:.2},{},{},{},{}\r\n",
            csv_cell(&part.designator),
            layer,
            csv_cell(&part.row.footprint_ref),
            part.candidate_id.as_deref().unwrap_or(""),
            part.row.rotation,
            part.offset
                .map(|offset| offset.to_string())
                .unwrap_or_default(),
            rotation,
            part.orientation,
            csv_cell(&pin),
            px,
            py,
        ));
    }
    let mut excluded_csv = String::from("Designator,Method,Reason\r\n");
    for (designator, method, reason) in &excluded {
        excluded_csv.push_str(&format!(
            "{},{},{}\r\n",
            csv_cell(designator),
            method,
            csv_cell(reason)
        ));
    }

    // The BOM and the CPL must name exactly the same assembled parts.
    let bom_designators: BTreeSet<String> = bom["content"]
        .as_str()
        .unwrap_or_default()
        .lines()
        .skip(1)
        .flat_map(|line| {
            let fields = parse_csv_line(line);
            fields
                .get(1)
                .map(|designators| {
                    designators
                        .split(',')
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .collect();
    let cpl_designators: BTreeSet<String> = assembled
        .iter()
        .map(|part| part.designator.clone())
        .collect();
    let orientation_unverified: Vec<_> = assembled
        .iter()
        .filter(|part| part.orientation != "verified")
        .map(|part| json!({ "designator": part.designator, "state": part.orientation }))
        .collect();
    let checks = json!({
        "bom_cpl_match": bom_designators == cpl_designators,
        "bom_designators": bom_designators.len(),
        "cpl_designators": cpl_designators.len(),
        "only_in_bom": bom_designators.difference(&cpl_designators).collect::<Vec<_>>(),
        "only_in_cpl": cpl_designators.difference(&bom_designators).collect::<Vec<_>>(),
        "excluded": excluded.len(),
        "unplaced_assembled_parts": unplaced,
        "orientation_unverified": orientation_unverified,
        "coordinates": {
            "units": "mm",
            "origin": "same export bounds as the Gerber files in this package",
            "y_axis": "up",
            "bottom_xy": "top view; not mirrored a second time",
            "rotation": "CCW, plus the reviewed per (part, footprint) offset",
        },
    });

    let prefix = if draft { "DRAFT-" } else { "" };
    let mut files = BTreeMap::new();
    let dfm = crate::common::assembly_dfm::assembly_dfm_issues(project, library);
    let via_process = crate::common::fabrication_gate::recorded_via_process(&dfm);
    for (name, content) in generate_gerber_files_with_process(project, library, via_process) {
        files.insert(format!("gerber/{prefix}{name}"), content);
    }
    files.insert(
        format!("{prefix}{}-BOM-JLCPCB.csv", project.id),
        bom["content"].as_str().unwrap_or_default().to_string(),
    );
    files.insert(format!("{prefix}{}-CPL-JLCPCB.csv", project.id), cpl);
    files.insert(
        format!("{prefix}{}-assembly-checklist.csv", project.id),
        checklist,
    );
    files.insert(
        format!("{prefix}{}-excluded-parts.csv", project.id),
        excluded_csv,
    );
    files.insert(
        format!("{prefix}{}-assembly.svg", project.id),
        crate::export::generate_assembly_svg(project, library),
    );
    let ready = status.ready_to_order && !draft;
    files.insert(
        "README.txt".to_string(),
        readme(project, status, &checks, draft),
    );
    let manifest = json!({
        "project_id": project.id,
        "project_revision": project_revision(project).to_string(),
        "catalog_revision": cat.revision,
        "draft": draft,
        "ready_to_order": ready,
        "stages": status.stages.iter().map(|stage| json!({ "id": stage.id, "status": stage.status })).collect::<Vec<_>>(),
        "checks": checks,
        "files": files.iter().map(|(name, content)| json!({
            "name": name, "bytes": content.len(), "crc32": format!("{:08x}", crc32(content.as_bytes())),
        })).collect::<Vec<_>>(),
    });
    files.insert(
        "manifest.json".to_string(),
        serde_json::to_string_pretty(&manifest).unwrap_or_default(),
    );
    Ok(Package {
        project_id: project.id.clone(),
        project_revision: project_revision(project).to_string(),
        catalog_revision: cat.revision,
        draft,
        ready_to_order: ready,
        checks,
        files,
    })
}

fn readme(project: &Project, status: &ManufacturingStatus, checks: &Value, draft: bool) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "AIR-eda JLCPCB package — {} ({})\nProject revision: {}\n",
        project.name,
        project.id,
        project_revision(project)
    ));
    if draft {
        out.push_str("\nDRAFT: built with blockers present. Do not order from these files.\n");
    }
    out.push_str(&format!(
        "\nReady to order: {}\n\nStages (same model as get_manufacturing_status):\n",
        if status.ready_to_order && !draft {
            "yes"
        } else {
            "no"
        }
    ));
    for stage in &status.stages {
        let state = serde_json::to_value(stage.status).unwrap_or_default();
        out.push_str(&format!(
            "  - {}: {} — {}\n",
            stage.label,
            state.as_str().unwrap_or_default(),
            stage.reason
        ));
        if let Some(next) = &stage.next_action {
            out.push_str(&format!("      next: {next}\n"));
        }
    }
    out.push_str(&format!(
        "\nBOM/CPL designators match: {} ({} assembled, {} excluded — see excluded-parts.csv)\n",
        checks["bom_cpl_match"], checks["cpl_designators"], checks["excluded"]
    ));
    let unverified = checks["orientation_unverified"]
        .as_array()
        .map(Vec::len)
        .unwrap_or(0);
    out.push_str(&format!(
        "Rotation unverified for {unverified} assembled part(s); assembly-checklist.csv lists pin 1 for every part.\n"
    ));
    out.push_str(
        "\nCoordinates: mm, Y up, origin = the Gerber export bounds in this package. Bottom-side\n\
         X/Y are in the top view and are not mirrored again. Rotation is CCW plus any reviewed\n\
         per-part offset. Check every part in the supplier's placement preview before ordering.\n\
         Files are valid only for the project revision above; regenerate after any design change.\n",
    );
    out
}

/// Split one CSV line, honouring quoted fields.
fn parse_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    fields.push(field);
    fields
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A stored (uncompressed) ZIP: every unzip tool reads it, and it needs no
/// compression dependency for a package that is mostly small text files.
fn zip_store(files: &BTreeMap<String, String>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let le16 = |v: &mut Vec<u8>, n: u16| v.extend_from_slice(&n.to_le_bytes());
    let le32 = |v: &mut Vec<u8>, n: u32| v.extend_from_slice(&n.to_le_bytes());
    for (name, content) in files {
        let (name, data) = (name.as_bytes(), content.as_bytes());
        let crc = crc32(data);
        let offset = out.len() as u32;
        le32(&mut out, 0x0403_4b50);
        for n in [20u16, 0x0800, 0, 0, 0x21] {
            le16(&mut out, n); // version, UTF-8 flag, stored, time, date (1980-01-01)
        }
        le32(&mut out, crc);
        le32(&mut out, data.len() as u32);
        le32(&mut out, data.len() as u32);
        le16(&mut out, name.len() as u16);
        le16(&mut out, 0);
        out.extend_from_slice(name);
        out.extend_from_slice(data);

        le32(&mut central, 0x0201_4b50);
        for n in [20u16, 20, 0x0800, 0, 0, 0x21] {
            le16(&mut central, n);
        }
        le32(&mut central, crc);
        le32(&mut central, data.len() as u32);
        le32(&mut central, data.len() as u32);
        le16(&mut central, name.len() as u16);
        for _ in 0..4 {
            le16(&mut central, 0); // extra, comment, disk, internal attrs
        }
        le32(&mut central, 0);
        le32(&mut central, offset);
        central.extend_from_slice(name);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    le32(&mut out, 0x0605_4b50);
    le16(&mut out, 0);
    le16(&mut out, 0);
    le16(&mut out, files.len() as u16);
    le16(&mut out, files.len() as u16);
    le32(&mut out, central_size);
    le32(&mut out, central_offset);
    le16(&mut out, 0);
    out
}

/// GET /api/v1/projects/:id/export/jlcpcb-package
pub(crate) async fn export_jlcpcb_package(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<PackageQuery>,
) -> Response {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("project not found: {id}") })),
        )
            .into_response();
    };
    let status = manufacturing_status(&state, &project).await;
    let library = state.project_footprints(&project).await;
    let package = match build_package(&project, &library, &status, query.draft) {
        Ok(package) => package,
        Err(blockers) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({
                    "error": "JLCPCB package blocked; fix the blockers or request draft=true",
                    "blockers": blockers,
                })),
            )
                .into_response()
        }
    };
    if query.format.as_deref() == Some("zip") {
        let name = format!(
            "{}{}-jlcpcb-{}.zip",
            if package.draft { "DRAFT-" } else { "" },
            package.project_id,
            package.project_revision
        );
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/zip".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{name}\""),
                ),
            ],
            zip_store(&package.files),
        )
            .into_response();
    }
    Json(package).into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct FreshnessQuery {
    revision: String,
}

/// GET /api/v1/projects/:id/export/freshness?revision=… — is a package made at
/// `revision` still the current design?
pub(crate) async fn export_freshness(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<FreshnessQuery>,
) -> Response {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("project not found: {id}") })),
        )
            .into_response();
    };
    let current = project_revision(&project).to_string();
    Json(json!({
        "export_revision": query.revision,
        "current_revision": current,
        "stale": query.revision != current,
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_reference_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn stored_zip_has_one_entry_per_file_and_a_valid_end_record() {
        let files = BTreeMap::from([
            ("a.txt".to_string(), "alpha".to_string()),
            ("gerber/b.gbr".to_string(), "M02*".to_string()),
        ]);
        let zip = zip_store(&files);
        assert_eq!(&zip[..4], &[0x50, 0x4b, 0x03, 0x04]);
        let end = zip.len() - 22;
        assert_eq!(&zip[end..end + 4], &[0x50, 0x4b, 0x05, 0x06]);
        assert_eq!(u16::from_le_bytes([zip[end + 10], zip[end + 11]]), 2);
    }

    #[test]
    fn quoted_designator_lists_split_into_designators() {
        assert_eq!(
            parse_csv_line("\"10k\",\"R1,R2\",\"R_0402\",\"C25744\""),
            vec!["10k", "R1,R2", "R_0402", "C25744"]
        );
    }

    fn library(footprint: &str) -> HashMap<String, ComponentFootprint> {
        use crate::{FootprintBody, FootprintModel, FootprintPad};
        let pad = |pin: &str, x: f64| FootprintPad {
            pin: pin.to_string(),
            x,
            y: 5.0,
            width: 6.0,
            height: 6.0,
            round: None,
            shape: None,
            angle: None,
            roundrect_rratio: None,
            plated_through: None,
            hole_diameter: None,
            hole_shape: None,
            hole_width: None,
            hole_height: None,
            opposite_side: None,
        };
        HashMap::from([(
            footprint.to_string(),
            ComponentFootprint {
                id: footprint.to_string(),
                footprint_ref: Some(footprint.to_string()),
                footprint_model: Some(FootprintModel {
                    width: 20.0,
                    height: 16.0,
                    body: FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 20.0,
                        height: 16.0,
                        round: None,
                    },
                    pads: vec![pad("1", 2.0), pad("2", 12.0)],
                    silk: vec![],
                }),
                ..Default::default()
            },
        )])
    }

    fn status(fabrication: StageStatus) -> ManufacturingStatus {
        ManufacturingStatus {
            project_id: "pkg".into(),
            revision: "0".into(),
            ready_to_order: false,
            counts: BTreeMap::new(),
            stages: vec![crate::manufacturing_status::Stage {
                id: "fabrication_files",
                label: "PCB fabrication files",
                status: fabrication,
                reason: "test".into(),
                evidence: Value::Null,
                next_action: None,
            }],
        }
    }

    /// R1 (back side, reviewed rotation), R2 (front, no review), J1 by hand and
    /// H1 a mounting hole that is not a purchased part at all.
    fn project() -> (Project, String) {
        use crate::routes::sourcing::{build_plan, SaveSourcingRequest, SelectionBatch};
        use core_rs::model::{AssemblyMethod, RotationReview};
        let cat = catalog();
        let item = cat.items.first().unwrap().clone();
        let (value, footprint) = (item.values[0].clone(), item.footprint_refs[0].clone());
        let mut project = Project::new("pkg");
        for (id, refdes) in [("r1", "R1"), ("r2", "R2"), ("j1", "J1"), ("h1", "H1")] {
            project.schematic.components.push(core_rs::Component {
                id: id.into(),
                refdes: refdes.into(),
                value: value.clone(),
                footprint_ref: Some(footprint.clone()),
                symbol_ref: None,
            });
        }
        project.schematic.synchronize_top_module_from_legacy_view();
        for (index, id) in ["r1", "r2", "j1", "h1"].iter().enumerate() {
            project.board.parts.push(core_rs::BoardPart {
                lock: None,
                id: format!("bp-{id}"),
                component_id: id.to_string(),
                component_path: Some(
                    core_rs::ComponentInstancePath::parse(&format!("/top/c/{id}")).unwrap(),
                ),
                source_key: None,
                refdes: id.to_uppercase(),
                footprint_ref: footprint.clone(),
                x: 100.0 + 50.0 * index as f64,
                y: 100.0,
                layer: if *id == "r1" { "back" } else { "front" }.into(),
                rotation: 90.0,
                flipped: *id == "r1",
            });
        }
        let path =
            |id: &str| core_rs::ComponentInstancePath::parse(&format!("/top/c/{id}")).unwrap();
        let batch = |ids: &[&str],
                     method: AssemblyMethod,
                     candidate: Option<String>,
                     reason: Option<&str>| SelectionBatch {
            component_paths: ids.iter().map(|id| path(id)).collect(),
            expected_value: value.clone(),
            expected_footprint: footprint.clone(),
            method,
            candidate_id: candidate,
            exclusion_reason: reason.map(str::to_string),
        };
        let request = SaveSourcingRequest {
            expected_revision: String::new(),
            catalog_revision: cat.revision.clone(),
            board_quantity: 5,
            apply: false,
            rotation_reviews: Some(vec![RotationReview {
                candidate_id: item.id.clone(),
                footprint_ref: footprint.clone(),
                rotation_offset_deg: 180,
                status: "pending".into(),
                reviewer: None,
                note: None,
            }]),
            selections: vec![
                batch(
                    &["r1", "r2"],
                    AssemblyMethod::Jlcpcb,
                    Some(item.id.clone()),
                    None,
                ),
                batch(&["j1"], AssemblyMethod::Hand, None, None),
                batch(
                    &["h1"],
                    AssemblyMethod::NotAssembled,
                    None,
                    Some("M3 mounting hole"),
                ),
            ],
        };
        project.sourcing = Some(build_plan(&project, &request, &cat).unwrap());
        (project, footprint)
    }

    #[test]
    fn package_bom_and_cpl_name_the_same_parts_and_exclusions_carry_reasons() {
        let (project, footprint) = project();
        let package = build_package(
            &project,
            &library(&footprint),
            &status(StageStatus::Pass),
            false,
        )
        .unwrap();
        assert_eq!(package.checks["bom_cpl_match"], true, "{}", package.checks);
        assert_eq!(package.checks["cpl_designators"], 2);
        let cpl = &package.files["pkg-CPL-JLCPCB.csv"];
        assert!(cpl.contains("\r\nR1,") && cpl.contains("Bottom"), "{cpl}");
        assert!(!cpl.contains("J1") && !cpl.contains("H1"));
        let excluded = &package.files["pkg-excluded-parts.csv"];
        assert!(
            excluded.contains("H1,not_assembled,M3 mounting hole"),
            "{excluded}"
        );
        assert!(excluded.contains("J1,hand,"));
        // A pending review shifts the CPL angle but leaves the part unverified.
        let checklist = &package.files["pkg-assembly-checklist.csv"];
        assert!(
            checklist.contains(",180,") && checklist.contains("review_pending"),
            "{checklist}"
        );
        assert_eq!(
            package.checks["orientation_unverified"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(package.files.keys().any(|name| name.starts_with("gerber/")));
        let manifest: Value = serde_json::from_str(&package.files["manifest.json"]).unwrap();
        assert_eq!(
            manifest["project_revision"],
            project_revision(&project).to_string()
        );
    }

    #[test]
    fn a_blocked_gate_refuses_unless_draft_and_draft_names_every_file() {
        let (project, footprint) = project();
        let library = library(&footprint);
        assert!(build_package(&project, &library, &status(StageStatus::Fail), false).is_err());
        let draft = build_package(&project, &library, &status(StageStatus::Fail), true).unwrap();
        assert!(!draft.ready_to_order);
        assert!(draft
            .files
            .keys()
            .filter(|name| !matches!(name.as_str(), "README.txt" | "manifest.json"))
            .all(|name| name.contains("DRAFT-")));
        assert!(draft.files["README.txt"].contains("DRAFT"));
    }

    #[test]
    fn bottom_side_position_is_not_mirrored_twice() {
        let (mut project, footprint) = project();
        let library = library(&footprint);
        let rows = placement_rows(&project, &library).unwrap();
        let before = rows.iter().find(|row| row.refdes == "R1").unwrap().x_mm;
        // Flipping to the back keeps the body centre where it is in top view.
        project.board.parts[0].flipped = false;
        project.board.parts[0].layer = "front".into();
        let rows = placement_rows(&project, &library).unwrap();
        let after = rows.iter().find(|row| row.refdes == "R1").unwrap().x_mm;
        assert!((before - after).abs() < 1e-9, "{before} vs {after}");
    }
}
