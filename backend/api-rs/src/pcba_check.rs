//! PCBA (SMT assembly) manufacturability checks.
//!
//! Kept separate from the bare-board `export_gerber` fabrication gate so
//! hand-soldered bare boards are never blocked, while automated SMT builds
//! surface orientation, edge clearance, solder-mask bridge, screw-head,
//! thermal tombstone, and fine-pitch fiducial risks early.
use crate::auth::State;
use crate::board::part_mask_expansion;
use crate::common::footprint::{collect_part_pad_flashes, resolve_part_geometry, GerberFlash};
use crate::common::geometry::{board_outline_polygon, point_in_polygon, transform_footprint_point};
use crate::common::pad_geometry::Land;
use crate::export::{paste_apertures_for_pad, PasteAperture};
use crate::jlcpcb_orientation::resolve_orientation;
use crate::routes::sourcing::{
    catalog, jlc_bom_with_options, physical_components_with_options, resolve_assembly_designators,
    sourcing_view_with_options,
};
use crate::{AppState, ComponentFootprint};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use board_engine_rs::board::parametric_3d::{self, ParametricOutcome};
use core_rs::{
    board_part_component_path, expand_components, BoardPart, ComponentInstancePath, IssueCollision,
    IssueDetail, IssueLocation, IssueObject, Project, ValidationIssue, ValidationSeverity,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PcbaProfile {
    #[default]
    JlcpcbEconomic,
    JlcpcbStandard,
    GeneralSmt,
}

#[derive(Debug, Clone, Copy)]
struct ProfileRules {
    min_smd_edge_mm: f64,
    min_solder_mask_dam_mm: f64,
    min_screw_head_margin_mm: f64,
    stencil_thickness_mm: f64,
    min_stencil_area_ratio: f64,
    min_stencil_web_mm: f64,
    single_sided_preferred: bool,
    max_extended_unique_parts: Option<usize>,
}

impl PcbaProfile {
    fn rules(self) -> ProfileRules {
        match self {
            Self::JlcpcbEconomic => ProfileRules {
                min_smd_edge_mm: 0.50,
                min_solder_mask_dam_mm: 0.08,
                min_screw_head_margin_mm: 0.30,
                stencil_thickness_mm: 0.12,
                min_stencil_area_ratio: 0.66,
                min_stencil_web_mm: 0.15,
                single_sided_preferred: true,
                max_extended_unique_parts: Some(10),
            },
            Self::JlcpcbStandard | Self::GeneralSmt => ProfileRules {
                min_smd_edge_mm: 0.50,
                min_solder_mask_dam_mm: 0.08,
                min_screw_head_margin_mm: 0.30,
                stencil_thickness_mm: 0.12,
                min_stencil_area_ratio: 0.66,
                min_stencil_web_mm: 0.15,
                single_sided_preferred: false,
                max_extended_unique_parts: None,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PcbaSummary {
    pub(crate) errors: usize,
    pub(crate) warnings: usize,
    pub(crate) info: usize,
    pub(crate) assembled_count: usize,
    pub(crate) front_smt: usize,
    pub(crate) back_smt: usize,
    pub(crate) unplaced_count: usize,
    pub(crate) verified_orientation_count: usize,
    pub(crate) unverified_orientation_count: usize,
    pub(crate) polarized_unverified_count: usize,
    pub(crate) non_polarized_unverified_count: usize,
    pub(crate) extended_unique_parts: usize,
    pub(crate) recommended_service: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PcbaCheckReport {
    pub(crate) project_id: String,
    pub(crate) profile: PcbaProfile,
    pub(crate) applicable: bool,
    pub(crate) summary: PcbaSummary,
    pub(crate) issues: Vec<ValidationIssue>,
}

fn is_mechanical_part(refdes: &str, footprint_ref: &str) -> bool {
    let r = refdes.trim().to_ascii_uppercase();
    let f = footprint_ref.trim().to_ascii_uppercase();
    r.starts_with("FID")
        || r.starts_with("TP")
        || r.starts_with("MH")
        || (r.starts_with('H') && r[1..].chars().all(|c| c.is_ascii_digit()))
        || f.contains("MOUNTINGHOLE")
        || f.contains("FIDUCIAL")
        || f.contains("TESTPOINT")
}

fn is_fiducial(refdes: &str, footprint_ref: &str) -> bool {
    let r = refdes.trim().to_ascii_uppercase();
    let f = footprint_ref.trim().to_ascii_uppercase();
    r.starts_with("FID") || f.contains("FIDUCIAL")
}

fn is_edge_mounted(refdes: &str, footprint_ref: &str) -> bool {
    let f = footprint_ref.to_ascii_uppercase();
    let r = refdes.to_ascii_uppercase();
    const EDGE_TOKENS: [&str; 16] = [
        "USB",
        "TYPE-C",
        "TYPE_C",
        "MICROSD",
        "SD_CARD",
        "HDMI",
        "RJ45",
        "JACK",
        "BARREL",
        "SMA",
        "BNC",
        "EDGE",
        "PINHEADER",
        "SW_SLIDE",
        "CASTELLATED",
        "CARD_EDGE",
    ];
    EDGE_TOKENS.iter().any(|tok| f.contains(tok)) || r.starts_with("USB")
}

fn refdes_prefix(refdes: &str) -> String {
    let leaf = refdes.rsplit('/').next().unwrap_or(refdes).trim();
    leaf.chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_uppercase()
}

pub(crate) fn is_polarized(refdes: &str, footprint_ref: &str, pad_count: usize) -> bool {
    if pad_count >= 3 {
        return true;
    }
    let prefix = refdes_prefix(refdes);
    if matches!(
        prefix.as_str(),
        "U" | "IC" | "D" | "LED" | "Q" | "J" | "CN" | "SW" | "Y" | "X" | "T" | "VR"
    ) {
        return true;
    }
    let fp = footprint_ref.to_ascii_uppercase();
    const POLARIZED_TOKENS: [&str; 22] = [
        "SOT-", "SOIC", "SOP-", "SSOP", "TSSOP", "VSSOP", "MSOP", "QFN", "DFN", "QFP", "BGA",
        "LED", "SOD-", "SMA", "SMB", "SMC", "DO-", "USB", "CP_", "TANT", "ELEC", "DIODE",
    ];
    POLARIZED_TOKENS.iter().any(|tok| fp.contains(tok))
}

fn is_mounting_hole_flash(flash: &GerberFlash) -> bool {
    let drill = flash.hole_width.max(flash.hole_height);
    if drill < 10.0 {
        return false;
    }
    if flash.mechanical {
        return true;
    }
    let r = flash.refdes.trim().to_ascii_uppercase();
    (r.starts_with('H') && r[1..].chars().all(|c| c.is_ascii_digit()) && drill >= 18.0)
        || r.starts_with("MH")
}

fn pad_issue_object(p: &GerberFlash) -> IssueObject {
    IssueObject {
        kind: "pad".into(),
        part_id: p.component_path.clone(),
        pad: Some(format!("{}.{}", p.refdes, p.pin)),
        net_name: p.net.clone(),
        ..Default::default()
    }
}

fn part_issue_object(part: &BoardPart, refdes: &str) -> IssueObject {
    IssueObject {
        kind: "part".into(),
        id: Some(refdes.to_string()),
        part_id: Some(part.id.clone()),
        ..Default::default()
    }
}

fn find_footprint_entry<'a>(
    footprint_ref: &str,
    library: &'a HashMap<String, ComponentFootprint>,
) -> Option<&'a ComponentFootprint> {
    library.get(footprint_ref).or_else(|| {
        library
            .values()
            .find(|fp| fp.footprint_ref.as_deref() == Some(footprint_ref))
    })
}

fn estimate_part_height_mm(
    part: &BoardPart,
    library: &HashMap<String, ComponentFootprint>,
) -> Option<f64> {
    if let Some(entry) = find_footprint_entry(&part.footprint_ref, library) {
        if let Some(model) = &entry.footprint_model {
            let origin = entry
                .origin
                .unwrap_or([model.width / 2.0, model.height / 2.0]);
            match parametric_3d::generate(
                &part.footprint_ref,
                entry.source_footprint.as_deref(),
                model,
                origin,
            ) {
                ParametricOutcome::Model(pm) if pm.height_mm > 0.0 => return Some(pm.height_mm),
                ParametricOutcome::None => return None,
                _ => {}
            }
        }
    }
    let fp = part.footprint_ref.to_ascii_uppercase();
    if fp.contains("BARREL") {
        Some(11.0)
    } else if fp.contains("PINHEADER") || fp.contains("PIN_HEADER") || fp.contains("PINSOCKET") {
        Some(8.5)
    } else if fp.contains("ELECTROLYTIC") || fp.contains("CP_RADIAL") || fp.contains("CP_ELEC") {
        Some(6.5)
    } else if fp.contains("USB_C") || fp.contains("TYPE-C") || fp.contains("TYPE_C") {
        Some(3.2)
    } else if fp.contains("0402") {
        Some(0.45)
    } else if fp.contains("0603") {
        Some(0.60)
    } else if fp.contains("0805") {
        Some(0.80)
    } else {
        None
    }
}

fn is_fine_pitch_ic(
    footprint_ref: &str,
    library: &HashMap<String, ComponentFootprint>,
) -> bool {
    let Some(geom) = resolve_part_geometry(footprint_ref, library) else {
        return false;
    };
    if geom.pads.len() < 8 {
        return false;
    }
    let mut min_pitch = f64::INFINITY;
    for i in 0..geom.pads.len() {
        for j in (i + 1)..geom.pads.len() {
            if geom.pads[i].pin != geom.pads[j].pin {
                let d = (geom.pads[i].cx - geom.pads[j].cx)
                    .hypot(geom.pads[i].cy - geom.pads[j].cy);
                if d > 0.5 {
                    min_pitch = min_pitch.min(d);
                }
            }
        }
    }
    min_pitch <= 5.5
}

struct AssembledTarget<'a> {
    path: ComponentInstancePath,
    refdes: String,
    footprint_ref: String,
    candidate_id: Option<String>,
    part: Option<&'a BoardPart>,
}

pub(crate) fn run_pcba_check(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    profile: PcbaProfile,
) -> PcbaCheckReport {
    let mut rules = profile.rules();
    if let Some(um) = project.board.stencil_thickness_um {
        rules.stencil_thickness_mm = f64::from(um.get()) / 1000.0;
    }
    let cat = catalog();
    let reviews = project
        .sourcing
        .as_ref()
        .map(|plan| plan.rotation_reviews.as_slice())
        .unwrap_or(&[]);

    let mut issues = Vec::new();
    let expanded = expand_components(&project.schematic);
    let comp_by_path: HashMap<String, _> = expanded
        .components
        .iter()
        .map(|c| (c.component_path.to_string(), c))
        .collect();
    let mut part_by_path: HashMap<String, &BoardPart> = HashMap::new();
    for part in &project.board.parts {
        if let Ok(path) = board_part_component_path(part) {
            part_by_path.insert(path.to_string(), part);
        }
    }

    let mut targets: Vec<AssembledTarget<'_>> = Vec::new();
    let mut extended_ids: BTreeSet<String> = BTreeSet::new();

    if project.sourcing.is_some() {
        if let Ok(view) = sourcing_view_with_options(project, &cat, true) {
            for group in view["groups"].as_array().into_iter().flatten() {
                if group["method"].as_str() != Some("jlcpcb") {
                    continue;
                }
                let candidate_id = group["candidate_id"].as_str().map(str::to_string);
                if let Some(id) = candidate_id.as_deref() {
                    if cat
                        .items
                        .iter()
                        .any(|item| item.id == id && item.tier.eq_ignore_ascii_case("extended"))
                    {
                        extended_ids.insert(id.to_string());
                    }
                }
                let group_fp = group["footprint_ref"].as_str().unwrap_or_default();
                for member in group["members"].as_array().into_iter().flatten() {
                    let path_str = member["component_path"].as_str().unwrap_or_default();
                    let Ok(path) = ComponentInstancePath::parse(path_str) else {
                        continue;
                    };
                    let refdes = member["refdes"].as_str().unwrap_or_default().to_string();
                    let part = part_by_path.get(path_str).copied();
                    let footprint_ref = part
                        .map(|p| p.footprint_ref.clone())
                        .unwrap_or_else(|| group_fp.to_string());
                    targets.push(AssembledTarget {
                        path,
                        refdes,
                        footprint_ref,
                        candidate_id: candidate_id.clone(),
                        part,
                    });
                }
            }
        }
    } else {
        for part in &project.board.parts {
            let Ok(path) = board_part_component_path(part) else {
                continue;
            };
            let refdes = comp_by_path
                .get(&path.to_string())
                .map(|c| {
                    c.instance_chain
                        .iter()
                        .map(|i| i.refdes.clone())
                        .chain(std::iter::once(c.refdes.clone()))
                        .collect::<Vec<_>>()
                        .join("/")
                })
                .unwrap_or_else(|| part.refdes.clone());
            if crate::export::is_edge_contact(project, &part.footprint_ref) || is_mechanical_part(&refdes, &part.footprint_ref) {
                continue;
            }
            targets.push(AssembledTarget {
                path,
                refdes,
                footprint_ref: part.footprint_ref.clone(),
                candidate_id: None,
                part: Some(part),
            });
        }
        if !targets.is_empty() {
            issues.push(ValidationIssue {
                code: "PCBA_NO_SOURCING_PLAN".into(),
                severity: ValidationSeverity::Info,
                message: format!(
                    "No JLCPCB sourcing plan saved; checking {} placed non-mechanical part(s) with footprint defaults",
                    targets.len()
                ),
                hint: Some("Save a sourcing plan with set_project_sourcing to verify exact LCSC parts, Extended part counts, and BOM/CPL matching".into()),
                location: None,
                detail: None,
            });
        }
    }

    let applicable = !targets.is_empty();
    if !applicable {
        return PcbaCheckReport {
            project_id: project.id.clone(),
            profile,
            applicable: false,
            summary: PcbaSummary {
                errors: 0,
                warnings: 0,
                info: 0,
                assembled_count: 0,
                front_smt: 0,
                back_smt: 0,
                unplaced_count: 0,
                verified_orientation_count: 0,
                unverified_orientation_count: 0,
                polarized_unverified_count: 0,
                non_polarized_unverified_count: 0,
                extended_unique_parts: 0,
                recommended_service: "not_applicable",
            },
            issues,
        };
    }

    // 1. Placement & BOM/CPL consistency.
    let mut unplaced_count = 0usize;
    let mut assembled_count = 0usize;
    let mut front_smt = 0usize;
    let mut back_smt = 0usize;
    let mut verified_orientation_count = 0usize;
    let mut unverified_orientation_count = 0usize;
    let mut polarized_unverified_count = 0usize;
    let mut non_polarized_unverified_count = 0usize;
    let mut assembled_paths: BTreeSet<String> = BTreeSet::new();

    for t in &targets {
        let Some(part) = t.part else {
            unplaced_count += 1;
            issues.push(ValidationIssue {
                code: "PCBA_UNPLACED_PART".into(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Assembled part {} ({}) is not placed on the PCB",
                    t.refdes, t.footprint_ref
                ),
                hint: Some("Place the component on the board or mark it hand / not_assembled in sourcing".into()),
                location: Some(IssueLocation::component(&t.path.to_string())),
                detail: None,
            });
            continue;
        };
        assembled_count += 1;
        assembled_paths.insert(t.path.to_string());

        let geom = resolve_part_geometry(&t.footprint_ref, library);
        let has_smd = geom
            .as_ref()
            .is_some_and(|g| g.pads.iter().any(|p| !p.plated && !p.npth));
        if has_smd {
            if part.layer == "back" || part.flipped {
                back_smt += 1;
            } else {
                front_smt += 1;
            }
        }

        // 2. Polarized / orientation verification check.
        let pad_count = geom.as_ref().map_or(0, |g| g.pads.len());
        let orient = resolve_orientation(
            t.candidate_id.as_deref(),
            &t.footprint_ref,
            geom.as_ref(),
            reviews,
        );
        if orient.verified {
            verified_orientation_count += 1;
        } else {
            unverified_orientation_count += 1;
            if is_polarized(&t.refdes, &t.footprint_ref, pad_count) {
                polarized_unverified_count += 1;
                issues.push(ValidationIssue {
                    code: "PCBA_POLARIZED_ORIENTATION_UNVERIFIED".into(),
                    severity: ValidationSeverity::Warning,
                    message: format!(
                        "Polarized part {} ({}, {}) rotation offset ({}°) is {} and not verified against EasyEDA/JLCPCB",
                        t.refdes,
                        t.footprint_ref,
                        t.candidate_id.as_deref().unwrap_or("no LCSC ID"),
                        orient.offset_deg,
                        orient.source.as_str()
                    ),
                    hint: Some("Run resolve_jlcpcb_orientations or verify Pin 1 in JLCPCB preview and record rotation_reviews".into()),
                    location: Some(IssueLocation::default().with_part(&part.id).with_point(part.x, part.y)),
                    detail: None,
                });
            } else {
                non_polarized_unverified_count += 1;
            }
        }
    }

    if let Ok(physical) = physical_components_with_options(project, true) {
        if let Err(err) = resolve_assembly_designators(&physical, true, false) {
            issues.push(ValidationIssue {
                code: "PCBA_REFDES_COLLISION".into(),
                severity: ValidationSeverity::Error,
                message: format!("Assembly designators cannot be uniquely flattened: {err}"),
                hint: Some("Rename duplicate designators across hierarchical modules".into()),
                location: None,
                detail: None,
            });
        }
    }
    if project.sourcing.is_some() && unplaced_count == 0 {
        if let Ok(bom) = jlc_bom_with_options(project, &cat, true, true) {
            let bom_count = bom["content"]
                .as_str()
                .unwrap_or_default()
                .lines()
                .skip(1)
                .filter_map(|line| line.split(',').nth(1))
                .count();
            if bom_count == 0 && assembled_count > 0 {
                issues.push(ValidationIssue {
                    code: "PCBA_BOM_CPL_MISMATCH".into(),
                    severity: ValidationSeverity::Error,
                    message: "JLCPCB BOM contains zero assembled rows while PCB has assembled parts".into(),
                    hint: Some("Verify sourcing selections and BOM export".into()),
                    location: None,
                    detail: None,
                });
            }
        }
    }

    let flashes = collect_part_pad_flashes(project, library);
    let smd_flashes: Vec<&(GerberFlash, bool)> = flashes
        .iter()
        .filter(|(f, _)| {
            !f.npth
                && !f.plated
                && !f.mechanical
                && f.component_path
                    .as_ref()
                    .is_some_and(|p| assembled_paths.contains(p))
        })
        .collect();

    // 3. SMD pad-to-board-edge clearance.
    if let Some(outline) = board_outline_polygon(&project.board) {
        if outline.len() >= 3 {
            let mut worst_by_part: BTreeMap<String, (&GerberFlash, f64)> = BTreeMap::new();
            for (flash, _) in &smd_flashes {
                let Some(path_str) = flash.component_path.as_deref() else {
                    continue;
                };
                if is_edge_mounted(&flash.refdes, &part_by_path.get(path_str).map(|p| p.footprint_ref.as_str()).unwrap_or("")) {
                    continue;
                }
                let land = Land::from_pad(flash);
                let edge_canvas = (0..outline.len())
                    .map(|i| {
                        land.line_gap(outline[i], outline[(i + 1) % outline.len()], 0.0)
                    })
                    .fold(f64::INFINITY, f64::min);
                let inside = point_in_polygon(flash.cx, flash.cy, &outline);
                let gap_mm = if inside {
                    edge_canvas / 10.0
                } else {
                    -(edge_canvas.abs() / 10.0).max(0.01)
                };
                if gap_mm < rules.min_smd_edge_mm {
                    let entry = worst_by_part
                        .entry(path_str.to_string())
                        .or_insert((flash, gap_mm));
                    if gap_mm < entry.1 {
                        *entry = (flash, gap_mm);
                    }
                }
            }
            for (path_str, (flash, gap_mm)) in worst_by_part {
                let severity = if gap_mm < 0.25 {
                    ValidationSeverity::Error
                } else {
                    ValidationSeverity::Warning
                };
                let part = part_by_path.get(&path_str).copied();
                issues.push(ValidationIssue {
                    code: "PCBA_SMD_EDGE_CLEARANCE".into(),
                    severity,
                    message: format!(
                        "SMD pad {}.{} is {:.3} mm from board edge (PCBA target >= {:.2} mm)",
                        flash.refdes, flash.pin, gap_mm, rules.min_smd_edge_mm
                    ),
                    hint: Some("Move SMD component inward from the board edge or verify rail/V-cut clearance with assembler".into()),
                    location: Some(
                        IssueLocation::default()
                            .with_component(&path_str)
                            .with_pin(&flash.pin)
                            .with_point(flash.cx, flash.cy),
                    ),
                    detail: Some(IssueDetail {
                        requirements: vec![],
                        collision: Some(IssueCollision {
                            kind: "pcba_smd_edge_clearance".into(),
                            layer: part.map(|p| p.layer.clone()),
                            subject: pad_issue_object(flash),
                            other: IssueObject {
                                kind: "board_edge".into(),
                                ..Default::default()
                            },
                            actual_gap_mm: gap_mm,
                            required_gap_mm: Some(rules.min_smd_edge_mm),
                            rule: Some("pcba_smd_edge_clearance".into()),
                            nearest_points: None,
                        }),
                    }),
                });
            }
        }
    }

    // 4. Solder mask dam (bridge) check between SMD pads on the same side.
    let mut mask_worst: BTreeMap<(String, String), (&GerberFlash, &GerberFlash, bool, f64)> =
        BTreeMap::new();
    for i in 0..smd_flashes.len() {
        let (a, back_a) = smd_flashes[i];
        let exp_a = part_mask_expansion(&project.board, a.component_path.as_deref());
        let land_a = Land::from_pad(a);
        let ext_a = land_a.world_half_extents();
        for j in (i + 1)..smd_flashes.len() {
            let (b, back_b) = smd_flashes[j];
            if back_a != back_b {
                continue;
            }
            if a.component_path == b.component_path && a.refdes == b.refdes && a.pin == b.pin {
                continue;
            }
            let same_part = a.component_path == b.component_path && a.refdes == b.refdes;
            if !same_part && a.net.is_some() && a.net == b.net {
                continue;
            }
            let exp_b = part_mask_expansion(&project.board, b.component_path.as_deref());
            let land_b = Land::from_pad(b);
            let ext_b = land_b.world_half_extents();
            let max_reach = (rules.min_solder_mask_dam_mm * 10.0) + exp_a.max(0.0) + exp_b.max(0.0) + 0.5;
            if (a.cx - b.cx).abs() > ext_a.0 + ext_b.0 + max_reach
                || (a.cy - b.cy).abs() > ext_a.1 + ext_b.1 + max_reach
            {
                continue;
            }
            let copper_gap = land_a.gap(land_b);
            if same_part && a.net.is_some() && a.net == b.net && copper_gap <= 0.5 {
                continue;
            }
            let mask_web_mm = (copper_gap - exp_a - exp_b) / 10.0;
            if mask_web_mm < rules.min_solder_mask_dam_mm {
                let pa = a.component_path.as_deref().unwrap_or(&a.refdes).to_string();
                let pb = b.component_path.as_deref().unwrap_or(&b.refdes).to_string();
                let key = if pa <= pb { (pa, pb) } else { (pb, pa) };
                let entry = mask_worst
                    .entry(key)
                    .or_insert((a, b, *back_a, mask_web_mm));
                if mask_web_mm < entry.3 {
                    *entry = (a, b, *back_a, mask_web_mm);
                }
            }
        }
    }
    for (_, (a, b, is_back, mask_web_mm)) in mask_worst {
        let layer = if is_back { "back_mask" } else { "front_mask" };
        issues.push(ValidationIssue {
            code: "PCBA_SOLDER_MASK_BRIDGE".into(),
            severity: ValidationSeverity::Warning,
            message: format!(
                "Solder mask web between {}.{} and {}.{} is {:.3} mm (< {:.2} mm minimum; bridge risk)",
                a.refdes, a.pin, b.refdes, b.pin, mask_web_mm, rules.min_solder_mask_dam_mm
            ),
            hint: Some("Reduce soldermask expansion for fine-pitch parts or widen pad spacing to preserve a solder mask dam".into()),
            location: Some(IssueLocation::default().with_point((a.cx + b.cx) / 2.0, (a.cy + b.cy) / 2.0)),
            detail: Some(IssueDetail {
                requirements: vec![],
                collision: Some(IssueCollision {
                    kind: "pcba_solder_mask_bridge".into(),
                    layer: Some(layer.into()),
                    subject: pad_issue_object(a),
                    other: pad_issue_object(b),
                    actual_gap_mm: mask_web_mm,
                    required_gap_mm: Some(rules.min_solder_mask_dam_mm),
                    rule: Some("pcba_solder_mask_dam".into()),
                    nearest_points: None,
                }),
            }),
        });
    }

    // 5. Mounting hole screw-head keepout check.
    let mounting_holes: Vec<&GerberFlash> = flashes
        .iter()
        .map(|(f, _)| f)
        .filter(|f| is_mounting_hole_flash(f))
        .collect();
    if !mounting_holes.is_empty() {
        for hole in &mounting_holes {
            let drill_mm = hole.hole_width.max(hole.hole_height) / 10.0;
            let head_radius_mm = (drill_mm * 1.75).max(drill_mm + 1.5) / 2.0;
            let keepout_radius_mm = head_radius_mm + rules.min_screw_head_margin_mm;
            for t in &targets {
                let Some(part) = t.part else { continue };
                let Some(geom) = resolve_part_geometry(&t.footprint_ref, library) else {
                    continue;
                };
                let (bcx, bcy) = transform_footprint_point(
                    geom.width,
                    geom.height,
                    part.rotation,
                    part.flipped,
                    geom.body.x + geom.body.width / 2.0,
                    geom.body.y + geom.body.height / 2.0,
                );
                let body_land = Land::new(
                    part.x + bcx,
                    part.y + bcy,
                    geom.body.width,
                    geom.body.height,
                    "rect",
                    0.0,
                    part.rotation,
                );
                let mut min_dist_mm = body_land.point_sdf(hole.cx, hole.cy) / 10.0;
                for pad in &geom.pads {
                    let (px, py) = transform_footprint_point(
                        geom.width,
                        geom.height,
                        part.rotation,
                        part.flipped,
                        pad.cx,
                        pad.cy,
                    );
                    let pad_land = Land::new(
                        part.x + px,
                        part.y + py,
                        pad.w,
                        pad.h,
                        &pad.shape,
                        pad.roundrect_rratio,
                        part.rotation + pad.hole_angle,
                    );
                    min_dist_mm = min_dist_mm.min(pad_land.point_sdf(hole.cx, hole.cy) / 10.0);
                }
                if min_dist_mm < keepout_radius_mm {
                    let severity = if min_dist_mm < head_radius_mm {
                        ValidationSeverity::Error
                    } else {
                        ValidationSeverity::Warning
                    };
                    issues.push(ValidationIssue {
                        code: "PCBA_MOUNTING_HOLE_INTERFERENCE".into(),
                        severity,
                        message: format!(
                            "Part {} is {:.2} mm from mounting hole {} center (est. screw head radius {:.2} mm, keepout {:.2} mm)",
                            t.refdes, min_dist_mm, hole.refdes, head_radius_mm, keepout_radius_mm
                        ),
                        hint: Some("Keep SMD components outside the fastener head and washer keepout zone to prevent mechanical cracking during assembly".into()),
                        location: Some(IssueLocation::default().with_part(&part.id).with_point(part.x, part.y)),
                        detail: Some(IssueDetail {
                            requirements: vec![],
                            collision: Some(IssueCollision {
                                kind: "pcba_mounting_hole_interference".into(),
                                layer: Some(part.layer.clone()),
                                subject: part_issue_object(part, &t.refdes),
                                other: pad_issue_object(hole),
                                actual_gap_mm: min_dist_mm - head_radius_mm,
                                required_gap_mm: Some(rules.min_screw_head_margin_mm),
                                rule: Some("pcba_screw_head_keepout".into()),
                                nearest_points: None,
                            }),
                        }),
                    });
                }
            }
        }
    }

    // 6. Tombstone thermal imbalance check on small 2-pad SMD passives.
    let mut smd_by_part: BTreeMap<String, Vec<(&GerberFlash, bool)>> = BTreeMap::new();
    for (f, is_back) in &smd_flashes {
        if let Some(path) = &f.component_path {
            smd_by_part.entry(path.clone()).or_default().push((f, *is_back));
        }
    }
    for (path_str, pads) in smd_by_part {
        if pads.len() != 2 {
            continue;
        }
        let (p1, back1) = pads[0];
        let (p2, back2) = pads[1];
        if back1 != back2 {
            continue;
        }
        if (p1.cx - p2.cx).hypot(p1.cy - p2.cy) > 22.0 {
            continue;
        }
        let copper_layer = if back1 { "back_copper" } else { "front_copper" };
        let pad_thermal = |pad: &GerberFlash| -> (bool, f64) {
            let solid_pour = project.board.zones.iter().any(|z| {
                z.layer == copper_layer
                    && !z.thermal_relief
                    && !project.board.has_part_relief(&z.id, pad.component_path.as_deref())
                    && pad.net.as_deref() == Some(z.net_name.as_str())
                    && point_in_polygon(pad.cx, pad.cy, &z.outline)
            });
            let reach = pad.w.max(pad.h) / 2.0 + 1.0;
            let max_trace_mm = project
                .board
                .traces
                .iter()
                .filter(|tr| {
                    tr.layer == copper_layer
                        && ((tr.x1 - pad.cx).hypot(tr.y1 - pad.cy) <= reach
                            || (tr.x2 - pad.cx).hypot(tr.y2 - pad.cy) <= reach)
                })
                .map(|tr| tr.width / 10.0)
                .fold(0.0_f64, f64::max);
            (solid_pour, max_trace_mm)
        };
        let (pour1, tr1) = pad_thermal(p1);
        let (pour2, tr2) = pad_thermal(p2);
        let pour_imbalance = pour1 != pour2;
        let (small_tr, big_tr) = (tr1.min(tr2), tr1.max(tr2));
        let trace_imbalance =
            !pour1 && !pour2 && big_tr >= 0.50 && small_tr > 0.0 && small_tr <= 0.25 && big_tr >= small_tr * 3.0;
        if pour_imbalance || trace_imbalance {
            let part = part_by_path.get(&path_str).copied();
            issues.push(ValidationIssue {
                code: "PCBA_TOMBSTONE_THERMAL_IMBALANCE".into(),
                severity: ValidationSeverity::Warning,
                message: format!(
                    "2-pin SMD part {} has asymmetric thermal mass between pads (solid pour: {}/{}, max trace: {:.2}/{:.2} mm; tombstone risk)",
                    p1.refdes, pour1, pour2, tr1, tr2
                ),
                hint: Some("Enable thermal relief spokes on copper pours connected to small SMD chip pads or balance trace widths".into()),
                location: part.map(|p| IssueLocation::default().with_part(&p.id).with_point(p.x, p.y)),
                detail: None,
            });
        }
    }

    // 7. Double-sided SMT, Extended parts count, height-aware clearance,
    // per-face fine-pitch fiducials (count, span, keepout), and stencil/paste checks.
    let double_sided = front_smt > 0 && back_smt > 0;
    let recommended_service = if double_sided { "standard" } else { "economic" };
    if double_sided {
        issues.push(ValidationIssue {
            code: "PCBA_DOUBLE_SIDED_ASSEMBLY".into(),
            severity: if rules.single_sided_preferred {
                ValidationSeverity::Warning
            } else {
                ValidationSeverity::Info
            },
            message: format!(
                "SMD parts are placed on both faces ({front_smt} front, {back_smt} back); requires Standard PCBA instead of single-sided Economic"
            ),
            hint: Some("Move back-side SMD components to the front face if single-sided Economic PCBA is intended".into()),
            location: None,
            detail: None,
        });
    }

    let extended_unique_parts = extended_ids.len();
    if let Some(limit) = rules.max_extended_unique_parts {
        if extended_unique_parts > limit {
            issues.push(ValidationIssue {
                code: "PCBA_EXTENDED_PARTS_COUNT".into(),
                severity: ValidationSeverity::Info,
                message: format!(
                    "BOM uses {extended_unique_parts} unique Extended-tier JLCPCB parts (exceeds {limit} advisory threshold)"
                ),
                hint: Some("Consider substituting Basic/preferred parts to reduce feeder loading fees".into()),
                location: None,
                detail: None,
            });
        }
    }

    // 7a. Tier 2: Height-aware component clearance (tall part shadow / nozzle interference).
    struct BodyWithHeight<'a> {
        refdes: &'a str,
        part: &'a BoardPart,
        bottom: bool,
        height_mm: f64,
        body: Land,
    }
    let mut height_bodies: Vec<BodyWithHeight<'_>> = Vec::new();
    for t in &targets {
        let Some(part) = t.part else { continue };
        let Some(geom) = resolve_part_geometry(&t.footprint_ref, library) else {
            continue;
        };
        let Some(height_mm) = estimate_part_height_mm(part, library) else {
            continue;
        };
        let (bcx, bcy) = transform_footprint_point(
            geom.width,
            geom.height,
            part.rotation,
            part.flipped,
            geom.body.x + geom.body.width / 2.0,
            geom.body.y + geom.body.height / 2.0,
        );
        height_bodies.push(BodyWithHeight {
            refdes: &t.refdes,
            part,
            bottom: part.layer == "back" || part.flipped,
            height_mm,
            body: Land::new(
                part.x + bcx,
                part.y + bcy,
                geom.body.width,
                geom.body.height,
                "rect",
                0.0,
                part.rotation,
            ),
        });
    }
    for i in 0..height_bodies.len() {
        for j in (i + 1)..height_bodies.len() {
            let a = &height_bodies[i];
            let b = &height_bodies[j];
            if a.bottom != b.bottom {
                continue;
            }
            let (tall, short) = if a.height_mm >= b.height_mm {
                (a, b)
            } else {
                (b, a)
            };
            let diff = tall.height_mm - short.height_mm;
            if diff < 2.5 || tall.height_mm < 3.0 || short.height_mm > 1.2 {
                continue;
            }
            let req_gap_mm = if diff >= 5.0 { 0.80 } else { 0.50 };
            let gap_mm = tall.body.gap(short.body) / 10.0;
            if gap_mm < req_gap_mm {
                issues.push(ValidationIssue {
                    code: "PCBA_TALL_PART_SHADOW".into(),
                    severity: ValidationSeverity::Warning,
                    message: format!(
                        "Low-profile part {} (h={:.2} mm) is {:.2} mm from tall part {} (h={:.2} mm; nozzle/shadow target >= {:.2} mm)",
                        short.refdes, short.height_mm, gap_mm, tall.refdes, tall.height_mm, req_gap_mm
                    ),
                    hint: Some("Increase spacing around tall connectors/capacitors to avoid pick-and-place nozzle collisions and reflow shadowing".into()),
                    location: Some(
                        IssueLocation::default()
                            .with_part(&short.part.id)
                            .with_point(short.part.x, short.part.y),
                    ),
                    detail: Some(IssueDetail {
                        requirements: vec![],
                        collision: Some(IssueCollision {
                            kind: "pcba_tall_part_shadow".into(),
                            layer: Some(short.part.layer.clone()),
                            subject: part_issue_object(short.part, short.refdes),
                            other: part_issue_object(tall.part, tall.refdes),
                            actual_gap_mm: gap_mm,
                            required_gap_mm: Some(req_gap_mm),
                            rule: Some("pcba_tall_part_clearance".into()),
                            nearest_points: None,
                        }),
                    }),
                });
            }
        }
    }

    // 7b. Tier 3: Per-face fine-pitch fiducial count, diagonal span, and keepout.
    let front_fine_pitch = targets.iter().any(|t| {
        t.part.is_some_and(|p| p.layer != "back" && !p.flipped)
            && is_fine_pitch_ic(&t.footprint_ref, library)
    });
    let back_fine_pitch = targets.iter().any(|t| {
        t.part.is_some_and(|p| p.layer == "back" || p.flipped)
            && is_fine_pitch_ic(&t.footprint_ref, library)
    });
    let board_diag_mm = board_outline_polygon(&project.board)
        .filter(|pts| !pts.is_empty())
        .map(|pts| {
            let (mut x0, mut y0, mut x1, mut y1) =
                (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
            for p in pts {
                x0 = x0.min(p[0]);
                y0 = y0.min(p[1]);
                x1 = x1.max(p[0]);
                y1 = y1.max(p[1]);
            }
            (x1 - x0).hypot(y1 - y0) / 10.0
        });
    struct FiducialPoint<'a> {
        part: &'a BoardPart,
        is_back: bool,
        cx: f64,
        cy: f64,
        copper_radius_mm: f64,
    }
    let fiducials: Vec<FiducialPoint<'_>> = project
        .board
        .parts
        .iter()
        .filter(|p| is_fiducial(&p.refdes, &p.footprint_ref))
        .map(|p| {
            let is_back = p.layer == "back" || p.flipped;
            let (cx, cy, r_mm) = resolve_part_geometry(&p.footprint_ref, library)
                .and_then(|geom| {
                    let pad = geom.pads.first()?;
                    let (px, py) = transform_footprint_point(
                        geom.width,
                        geom.height,
                        p.rotation,
                        p.flipped,
                        pad.cx,
                        pad.cy,
                    );
                    Some((p.x + px, p.y + py, pad.w.max(pad.h) / 20.0))
                })
                .unwrap_or((p.x, p.y, 0.5));
            FiducialPoint {
                part: p,
                is_back,
                cx,
                cy,
                copper_radius_mm: r_mm,
            }
        })
        .collect();

    for (face_label, is_back, needs_fiducial) in [
        ("front", false, front_fine_pitch),
        ("back", true, back_fine_pitch),
    ] {
        if !needs_fiducial {
            continue;
        }
        let face_fids: Vec<_> = fiducials.iter().filter(|f| f.is_back == is_back).collect();
        if face_fids.len() < 2 {
            issues.push(ValidationIssue {
                code: "PCBA_FINE_PITCH_FIDUCIAL".into(),
                severity: ValidationSeverity::Info,
                message: format!(
                    "{face_label} face has fine-pitch IC(s) (<= 0.55 mm pitch) with {} fiducial marker(s); >= 2 diagonal fiducials recommended",
                    face_fids.len()
                ),
                hint: Some("Add at least 2 diagonal fiducial markers (1 mm copper pad + 2 mm mask opening) on each fine-pitch assembly face".into()),
                location: None,
                detail: None,
            });
        } else if let Some(diag_mm) = board_diag_mm.filter(|&d| d >= 20.0) {
            let mut max_span_mm = 0.0_f64;
            for i in 0..face_fids.len() {
                for j in (i + 1)..face_fids.len() {
                    let d = (face_fids[i].cx - face_fids[j].cx)
                        .hypot(face_fids[i].cy - face_fids[j].cy)
                        / 10.0;
                    max_span_mm = max_span_mm.max(d);
                }
            }
            if max_span_mm < diag_mm * 0.25 {
                issues.push(ValidationIssue {
                    code: "PCBA_FIDUCIAL_SPAN".into(),
                    severity: ValidationSeverity::Warning,
                    message: format!(
                        "{face_label} fiducials are separated by only {max_span_mm:.1} mm (< 25% of {diag_mm:.1} mm board diagonal); place fiducials near opposite corners"
                    ),
                    hint: Some("Spread fiducial markers diagonally across the board for accurate pick-and-place angle calibration".into()),
                    location: None,
                    detail: None,
                });
            }
        }
    }

    for fid in &fiducials {
        let keepout_mm = (fid.copper_radius_mm + 1.0).max(1.5);
        let mut closest: Option<(&GerberFlash, f64)> = None;
        for (flash, is_back) in &flashes {
            if *is_back != fid.is_back || is_fiducial(&flash.refdes, "") {
                continue;
            }
            if flash.npth || flash.mechanical {
                continue;
            }
            let dist_mm = Land::from_pad(flash).point_sdf(fid.cx, fid.cy) / 10.0;
            if dist_mm < keepout_mm && closest.is_none_or(|(_, best)| dist_mm < best) {
                closest = Some((flash, dist_mm));
            }
        }
        if let Some((pad, dist_mm)) = closest {
            issues.push(ValidationIssue {
                code: "PCBA_FIDUCIAL_KEEPOUT".into(),
                severity: ValidationSeverity::Warning,
                message: format!(
                    "Pad {}.{} is {:.2} mm from fiducial {} center (keepout >= {:.2} mm)",
                    pad.refdes, pad.pin, dist_mm, fid.part.refdes, keepout_mm
                ),
                hint: Some("Keep copper, solder mask openings, and components clear of the fiducial optical keepout ring".into()),
                location: Some(
                    IssueLocation::default()
                        .with_part(&fid.part.id)
                        .with_point(fid.cx, fid.cy),
                ),
                detail: None,
            });
        }
    }

    // 7c. Tier 3: Solder paste & IPC-7525 stencil checks.
    struct EmittedPaste<'a> {
        flash: &'a GerberFlash,
        is_back: bool,
        ap: PasteAperture,
        land: Land,
        ext: (f64, f64),
    }
    let mut emitted_paste: Vec<EmittedPaste<'_>> = Vec::new();
    let mut worst_area_ratio_by_part: BTreeMap<String, (&GerberFlash, f64)> = BTreeMap::new();

    for (flash, is_back) in &smd_flashes {
        let panes = paste_apertures_for_pad(&project.board, flash);
        let w_mm = flash.w / 10.0;
        let h_mm = flash.h / 10.0;
        if w_mm >= 2.0 && h_mm >= 2.0 && w_mm * h_mm >= 4.0 && !panes.is_empty() {
            let coverage = panes.iter().map(|p| p.w * p.h).sum::<f64>() / (flash.w * flash.h);
            let severity = if coverage < 0.45 || coverage > 0.75 {
                ValidationSeverity::Warning
            } else {
                ValidationSeverity::Info
            };
            issues.push(ValidationIssue {
                code: "PCBA_THERMAL_PAD_PASTE".into(),
                severity,
                message: format!(
                    "Large exposed pad {}.{} ({w_mm:.2}x{h_mm:.2} mm) segmented into {} stencil windowpanes ({:.1}% paste coverage)",
                    flash.refdes,
                    flash.pin,
                    panes.len(),
                    coverage * 100.0
                ),
                hint: Some("IPC-7525 recommends 50–70% windowpane paste coverage on large thermal pads to prevent solder voiding and floating".into()),
                location: Some(IssueLocation::default().with_point(flash.cx, flash.cy)),
                detail: None,
            });
        }
        for ap in panes {
            let ap_w_mm = ap.w / 10.0;
            let ap_h_mm = ap.h / 10.0;
            let t = rules.stencil_thickness_mm;
            let area_ratio = if ap.shape == "circle" {
                ap_w_mm.min(ap_h_mm) / (4.0 * t)
            } else if ap_w_mm + ap_h_mm > 0.0 {
                (ap_w_mm * ap_h_mm) / (2.0 * (ap_w_mm + ap_h_mm) * t)
            } else {
                0.0
            };
            if area_ratio < rules.min_stencil_area_ratio {
                if let Some(path_str) = flash.component_path.as_deref() {
                    let entry = worst_area_ratio_by_part
                        .entry(path_str.to_string())
                        .or_insert((flash, area_ratio));
                    if area_ratio < entry.1 {
                        *entry = (flash, area_ratio);
                    }
                }
            }
            let land = Land::new(
                ap.cx,
                ap.cy,
                ap.w,
                ap.h,
                &ap.shape,
                ap.roundrect_rratio,
                ap.angle,
            );
            let ext = land.world_half_extents();
            emitted_paste.push(EmittedPaste {
                flash,
                is_back: *is_back,
                ap,
                land,
                ext,
            });
        }
    }
    for (path_str, (flash, ratio)) in worst_area_ratio_by_part {
        let part = part_by_path.get(&path_str).copied();
        issues.push(ValidationIssue {
            code: "PCBA_STENCIL_AREA_RATIO".into(),
            severity: ValidationSeverity::Warning,
            message: format!(
                "Paste aperture for {}.{} has IPC-7525 area ratio {:.2} (< {:.2} at {:.2} mm stencil; insufficient solder release risk)",
                flash.refdes, flash.pin, ratio, rules.min_stencil_area_ratio, rules.stencil_thickness_mm
            ),
            hint: Some("Enlarge fine-pitch pad aperture or specify a thinner/stepped stencil (e.g. 0.10 mm)".into()),
            location: part.map(|p| IssueLocation::default().with_part(&p.id).with_point(flash.cx, flash.cy)),
            detail: None,
        });
    }

    let mut stencil_bridge_worst: BTreeMap<(String, String), (&GerberFlash, &GerberFlash, bool, f64)> =
        BTreeMap::new();
    let max_stencil_reach = rules.min_stencil_web_mm * 10.0 + 0.5;
    for i in 0..emitted_paste.len() {
        let a = &emitted_paste[i];
        for j in (i + 1)..emitted_paste.len() {
            let b = &emitted_paste[j];
            if a.is_back != b.is_back {
                continue;
            }
            let same_pin = a.flash.component_path == b.flash.component_path
                && a.flash.refdes == b.flash.refdes
                && a.flash.pin == b.flash.pin;
            if same_pin {
                continue;
            }
            if (a.ap.cx - b.ap.cx).abs() > a.ext.0 + b.ext.0 + max_stencil_reach
                || (a.ap.cy - b.ap.cy).abs() > a.ext.1 + b.ext.1 + max_stencil_reach
            {
                continue;
            }
            let same_part = a.flash.component_path == b.flash.component_path
                && a.flash.refdes == b.flash.refdes;
            let web_mm = a.land.gap(b.land) / 10.0;
            if same_part && a.flash.net.is_some() && a.flash.net == b.flash.net && web_mm <= 0.05 {
                continue;
            }
            if web_mm < rules.min_stencil_web_mm {
                let pa = a
                    .flash
                    .component_path
                    .as_deref()
                    .unwrap_or(&a.flash.refdes)
                    .to_string();
                let pb = b
                    .flash
                    .component_path
                    .as_deref()
                    .unwrap_or(&b.flash.refdes)
                    .to_string();
                let key = if pa <= pb { (pa, pb) } else { (pb, pa) };
                let entry = stencil_bridge_worst
                    .entry(key)
                    .or_insert((a.flash, b.flash, a.is_back, web_mm));
                if web_mm < entry.3 {
                    *entry = (a.flash, b.flash, a.is_back, web_mm);
                }
            }
        }
    }
    for (_, (a, b, is_back, web_mm)) in stencil_bridge_worst {
        let layer = if is_back { "back_paste" } else { "front_paste" };
        issues.push(ValidationIssue {
            code: "PCBA_STENCIL_BRIDGE".into(),
            severity: ValidationSeverity::Warning,
            message: format!(
                "Stencil metal web between {}.{} and {}.{} is {:.3} mm (< {:.2} mm minimum; stencil tearing/bridge risk)",
                a.refdes, a.pin, b.refdes, b.pin, web_mm, rules.min_stencil_web_mm
            ),
            hint: Some("Narrow paste aperture width slightly on fine-pitch leads or increase pad pitch".into()),
            location: Some(IssueLocation::default().with_point((a.cx + b.cx) / 2.0, (a.cy + b.cy) / 2.0)),
            detail: Some(IssueDetail {
                requirements: vec![],
                collision: Some(IssueCollision {
                    kind: "pcba_stencil_bridge".into(),
                    layer: Some(layer.into()),
                    subject: pad_issue_object(a),
                    other: pad_issue_object(b),
                    actual_gap_mm: web_mm,
                    required_gap_mm: Some(rules.min_stencil_web_mm),
                    rule: Some("pcba_stencil_web".into()),
                    nearest_points: None,
                }),
            }),
        });
    }

    let errors = issues
        .iter()
        .filter(|i| matches!(i.severity, ValidationSeverity::Error))
        .count();
    let warnings = issues
        .iter()
        .filter(|i| matches!(i.severity, ValidationSeverity::Warning))
        .count();
    let info = issues
        .iter()
        .filter(|i| matches!(i.severity, ValidationSeverity::Info))
        .count();

    PcbaCheckReport {
        project_id: project.id.clone(),
        profile,
        applicable: true,
        summary: PcbaSummary {
            errors,
            warnings,
            info,
            assembled_count,
            front_smt,
            back_smt,
            unplaced_count,
            verified_orientation_count,
            unverified_orientation_count,
            polarized_unverified_count,
            non_polarized_unverified_count,
            extended_unique_parts,
            recommended_service,
        },
        issues,
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct PcbaCheckQuery {
    #[serde(default)]
    pub(crate) profile: PcbaProfile,
}

/// GET /api/v1/projects/:id/pcba-check
pub(crate) async fn get_pcba_check(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<PcbaCheckQuery>,
) -> Response {
    let project = {
        let projects = state.projects.read().await;
        let Some(p) = projects.get(&id).cloned() else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("project not found: {id}") })),
            )
                .into_response();
        };
        p
    };
    let library = state.project_footprints(&project).await;
    Json(run_pcba_check(&project, &library, query.profile)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FootprintBody, FootprintModel, FootprintPad};
    use core_rs::model::{AssemblyMethod, RotationReview, SourcingPlan, SourcingSelection};
    use core_rs::{BoardOutline, BoardTrace, BoardZone, Component};

    fn smd_pad(pin: &str, x: f64, y: f64, w: f64, h: f64) -> FootprintPad {
        FootprintPad {
            pin: pin.into(),
            x,
            y,
            width: w,
            height: h,
            round: Some(false),
            shape: Some("rect".into()),
            angle: None,
            roundrect_rratio: None,
            plated_through: Some(false),
            hole_diameter: None,
            hole_shape: None,
            hole_width: None,
            hole_height: None,
            opposite_side: None,
        }
    }

    fn pth_hole(pin: &str, x: f64, y: f64, pad_d: f64, drill_d: f64) -> FootprintPad {
        FootprintPad {
            pin: pin.into(),
            x,
            y,
            width: pad_d,
            height: pad_d,
            round: Some(true),
            shape: Some("circle".into()),
            angle: None,
            roundrect_rratio: None,
            plated_through: Some(true),
            hole_diameter: Some(drill_d),
            hole_shape: Some("circle".into()),
            hole_width: Some(drill_d),
            hole_height: Some(drill_d),
            opposite_side: None,
        }
    }

    fn fp_entry(id: &str, fp_ref: &str, w: f64, h: f64, pads: Vec<FootprintPad>) -> ComponentFootprint {
        ComponentFootprint {
            id: id.into(),
            footprint_ref: Some(fp_ref.into()),
            footprint_model: Some(FootprintModel {
                width: w,
                height: h,
                body: FootprintBody {
                    x: 0.0,
                    y: 0.0,
                    width: w,
                    height: h,
                    round: None,
                },
                pads,
                silk: vec![],
            }),
            ..Default::default()
        }
    }

    fn add_part(project: &mut Project, id: &str, refdes: &str, fp: &str, x: f64, y: f64, layer: &str) {
        project.schematic.components.push(Component {
            id: id.into(),
            refdes: refdes.into(),
            value: "10k".into(),
            footprint_ref: Some(fp.into()),
            symbol_ref: None,
        });
        project.board.parts.push(BoardPart {
            lock: None,
            id: format!("bp-{id}"),
            component_id: id.into(),
            component_path: Some(ComponentInstancePath::parse(&format!("/top/c/{id}")).unwrap()),
            source_key: None,
            refdes: refdes.into(),
            footprint_ref: fp.into(),
            x,
            y,
            layer: layer.into(),
            rotation: 0.0,
            flipped: layer == "back",
        });
    }

    #[test]
    fn smd_edge_clearance_catches_near_edge_chip_and_exempts_usb_connector() {
        let mut project = Project::new("edge");
        project.board.outline = Some(BoardOutline::rectangle(0.0, 0.0, 400.0, 300.0, Default::default()));
        // R1 pad at x=1.5..6.5 -> 0.15 mm from left edge (< 0.25 mm => Error).
        add_part(&mut project, "r1", "R1", "Resistor_SMD:R_0402_1005Metric", 1.5, 100.0, "front");
        // J1 USB-C overhanging edge -> exempted.
        add_part(&mut project, "j1", "J1", "Connector_USB:USB_C_Receptacle", 0.0, 200.0, "front");
        project.schematic.synchronize_top_module_from_legacy_view();

        let lib = HashMap::from([
            ("r0402".into(), fp_entry("r0402", "Resistor_SMD:R_0402_1005Metric", 16.0, 8.0, vec![
                smd_pad("1", 0.0, 1.0, 5.0, 6.0),
                smd_pad("2", 11.0, 1.0, 5.0, 6.0),
            ])),
            ("usbc".into(), fp_entry("usbc", "Connector_USB:USB_C_Receptacle", 40.0, 30.0, vec![
                smd_pad("1", -5.0, 5.0, 6.0, 4.0),
                smd_pad("2", 10.0, 5.0, 6.0, 4.0),
            ])),
        ]);
        let report = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        let edge_issues: Vec<_> = report
            .issues
            .iter()
            .filter(|i| i.code == "PCBA_SMD_EDGE_CLEARANCE")
            .collect();
        assert_eq!(edge_issues.len(), 1, "{edge_issues:?}");
        assert!(edge_issues[0].message.contains("R1."));
        assert!(matches!(edge_issues[0].severity, ValidationSeverity::Error));
    }

    #[test]
    fn solder_mask_bridge_catches_merged_fine_pitch_openings() {
        let mut project = Project::new("mask-dam");
        project.board.soldermask_expansion = Some(0.5); // 0.05 mm per side => 0.10 mm total
        // Two 0.28 mm wide pads on 0.45 mm pitch => copper gap 0.17 mm, mask web = 0.07 mm (< 0.08 mm).
        add_part(&mut project, "u1", "U1", "Package_SO:VSSOP-8", 50.0, 50.0, "front");
        project.schematic.synchronize_top_module_from_legacy_view();
        let lib = HashMap::from([("vssop".into(), fp_entry("vssop", "Package_SO:VSSOP-8", 30.0, 30.0, vec![
            smd_pad("1", 0.0, 0.0, 2.8, 8.0),
            smd_pad("2", 4.5, 0.0, 2.8, 8.0),
        ]))]);
        let report = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        assert!(report.issues.iter().any(|i| i.code == "PCBA_SOLDER_MASK_BRIDGE"), "{:?}", report.issues);
    }

    #[test]
    fn mounting_hole_keepout_catches_component_under_m2_screw_head() {
        let mut project = Project::new("screw");
        add_part(&mut project, "h1", "H1", "MountingHole:MountingHole_2.2mm_M2", 100.0, 100.0, "front");
        // R1 center ~116, 104 => ~1.4 mm from H1 center (M2 screw head radius ~1.925 mm).
        add_part(&mut project, "r1", "R1", "Resistor_SMD:R_0402_1005Metric", 112.0, 100.0, "front");
        project.schematic.synchronize_top_module_from_legacy_view();
        let lib = HashMap::from([
            ("mh".into(), fp_entry("mh", "MountingHole:MountingHole_2.2mm_M2", 38.0, 38.0, vec![
                pth_hole("1", 0.0, 0.0, 38.0, 22.0),
            ])),
            ("r0402".into(), fp_entry("r0402", "Resistor_SMD:R_0402_1005Metric", 16.0, 8.0, vec![
                smd_pad("1", 0.0, 1.0, 5.0, 6.0),
                smd_pad("2", 11.0, 1.0, 5.0, 6.0),
            ])),
        ]);
        let report = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        assert!(
            report.issues.iter().any(|i| i.code == "PCBA_MOUNTING_HOLE_INTERFERENCE" && matches!(i.severity, ValidationSeverity::Error)),
            "{:?}",
            report.issues
        );
    }

    #[test]
    fn tombstone_check_catches_one_sided_solid_pour_and_passes_with_thermal_relief() {
        let mut project = Project::new("tomb");
        add_part(&mut project, "c1", "C1", "Capacitor_SMD:C_0402_1005Metric", 100.0, 100.0, "front");
        project.schematic.synchronize_top_module_from_legacy_view();
        project.schematic.nets.push(core_rs::Net {
            name: "GND".into(),
            pins: vec!["c1:1".into()],
        });
        project.schematic.synchronize_top_module_from_legacy_view();
        project.board.zones.push(BoardZone {
            id: "z1".into(),
            layer: "front_copper".into(),
            net_name: "GND".into(),
            outline: vec![[90.0, 90.0], [107.0, 90.0], [107.0, 120.0], [90.0, 120.0]],
            clearance: 2.0,
            edge_clearance: 3.0,
            thermal_relief: false,
            spoke_width: 2.0,
        });
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "t1".into(),
            layer: "front_copper".into(),
            x1: 113.5,
            y1: 104.0,
            x2: 140.0,
            y2: 104.0,
            width: 1.5,
            net_name: Some("SIG".into()),
        });
        let lib = HashMap::from([("c0402".into(), fp_entry("c0402", "Capacitor_SMD:C_0402_1005Metric", 16.0, 8.0, vec![
            smd_pad("1", 0.0, 1.0, 5.0, 6.0),
            smd_pad("2", 11.0, 1.0, 5.0, 6.0),
        ]))]);
        let r_bad = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        assert!(r_bad.issues.iter().any(|i| i.code == "PCBA_TOMBSTONE_THERMAL_IMBALANCE"), "{:?}", r_bad.issues);

        let path = collect_part_pad_flashes(&project, &lib)[0].0.component_path.clone().unwrap();
        project.board.thermal_relief_parts.insert("z1".into(), [path].into());
        let selected = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        assert!(!selected.issues.iter().any(|i| i.code == "PCBA_TOMBSTONE_THERMAL_IMBALANCE"));
        project.board.thermal_relief_parts.clear();
        project.board.zones[0].thermal_relief = true;
        let r_ok = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        assert!(!r_ok.issues.iter().any(|i| i.code == "PCBA_TOMBSTONE_THERMAL_IMBALANCE"));
    }

    #[test]
    fn polarized_orientation_and_double_sided_and_fiducial_checks_behave_as_expected() {
        let mut project = Project::new("pol");
        let cat = catalog();
        let res = cat.items.iter().find(|i| i.footprint_refs[0].contains("R_0402")).unwrap();
        add_part(&mut project, "u1", "U1", "Package_TO_SOT_SMD:SOT-23-5", 100.0, 100.0, "front");
        add_part(&mut project, "r1", "R1", &res.footprint_refs[0], 160.0, 100.0, "back");
        project.schematic.components[1].value = res.values[0].clone();
        project.schematic.synchronize_top_module_from_legacy_view();

        project.sourcing = Some(SourcingPlan {
            board_quantity: 5,
            selections: BTreeMap::from([
                (ComponentInstancePath::parse("/top/c/u1").unwrap(), SourcingSelection {
                    expected_value: "10k".into(),
                    expected_footprint: "Package_TO_SOT_SMD:SOT-23-5".into(),
                    method: AssemblyMethod::Jlcpcb,
                    candidate_id: Some("C51118".into()),
                    catalog_revision: cat.revision.clone(),
                    candidate_fingerprint: None,
                    exclusion_reason: None,
                }),
                (ComponentInstancePath::parse("/top/c/r1").unwrap(), SourcingSelection {
                    expected_value: res.values[0].clone(),
                    expected_footprint: res.footprint_refs[0].clone(),
                    method: AssemblyMethod::Jlcpcb,
                    candidate_id: Some(res.id.clone()),
                    catalog_revision: cat.revision.clone(),
                    candidate_fingerprint: None,
                    exclusion_reason: None,
                }),
            ]),
            rotation_reviews: vec![],
        });

        let lib = HashMap::from([
            ("sot".into(), fp_entry("sot", "Package_TO_SOT_SMD:SOT-23-5", 30.0, 30.0, (1..=8).map(|i| smd_pad(&i.to_string(), i as f64 * 4.5, 0.0, 2.5, 6.0)).collect())),
            ("r0402".into(), fp_entry("r0402", &res.footprint_refs[0], 16.0, 8.0, vec![
                smd_pad("1", 0.0, 1.0, 5.0, 6.0),
                smd_pad("2", 11.0, 1.0, 5.0, 6.0),
            ])),
        ]);

        let econ = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        assert_eq!(econ.summary.polarized_unverified_count, 1);
        assert_eq!(econ.summary.non_polarized_unverified_count, 1);
        assert!(econ.issues.iter().any(|i| i.code == "PCBA_POLARIZED_ORIENTATION_UNVERIFIED"));
        assert!(econ.issues.iter().any(|i| i.code == "PCBA_DOUBLE_SIDED_ASSEMBLY" && matches!(i.severity, ValidationSeverity::Warning)));
        assert!(econ.issues.iter().any(|i| i.code == "PCBA_FINE_PITCH_FIDUCIAL"));

        let std_rep = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbStandard);
        assert!(std_rep.issues.iter().any(|i| i.code == "PCBA_DOUBLE_SIDED_ASSEMBLY" && matches!(i.severity, ValidationSeverity::Info)));

        // Verify U1 orientation and add 2 fiducials.
        project.sourcing.as_mut().unwrap().rotation_reviews.push(RotationReview {
            candidate_id: "C51118".into(),
            footprint_ref: "Package_TO_SOT_SMD:SOT-23-5".into(),
            rotation_offset_deg: 270,
            status: "verified".into(),
            reviewer: Some("tester".into()),
            note: None,
        });
        add_part(&mut project, "fid1", "FID1", "Fiducial:Fiducial_1mm_Mask2mm", 20.0, 20.0, "front");
        add_part(&mut project, "fid2", "FID2", "Fiducial:Fiducial_1mm_Mask2mm", 200.0, 200.0, "front");
        let after = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbStandard);
        assert_eq!(after.summary.polarized_unverified_count, 0);
        assert!(!after.issues.iter().any(|i| i.code == "PCBA_POLARIZED_ORIENTATION_UNVERIFIED"));
        assert!(!after.issues.iter().any(|i| i.code == "PCBA_FINE_PITCH_FIDUCIAL"));
    }

    #[test]
    fn tall_part_shadow_catches_close_chip_and_clears_when_spaced() {
        let mut project = Project::new("tall");
        // PinHeader (8.5 mm tall) body x=100..130, y=100..130; R1 (0.45 mm tall) at x=133..149 -> 0.3 mm gap.
        add_part(&mut project, "j1", "J1", "Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical", 100.0, 100.0, "front");
        add_part(&mut project, "r1", "R1", "Resistor_SMD:R_0402_1005Metric", 133.0, 100.0, "front");
        project.schematic.synchronize_top_module_from_legacy_view();
        let lib = HashMap::from([
            ("hdr".into(), fp_entry("hdr", "Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical", 30.0, 30.0, vec![
                pth_hole("1", 5.0, 5.0, 17.0, 10.0),
                pth_hole("2", 5.0, 25.0, 17.0, 10.0),
            ])),
            ("r0402".into(), fp_entry("r0402", "Resistor_SMD:R_0402_1005Metric", 16.0, 8.0, vec![
                smd_pad("1", 0.0, 1.0, 5.0, 6.0),
                smd_pad("2", 11.0, 1.0, 5.0, 6.0),
            ])),
        ]);
        let r_close = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        assert!(r_close.issues.iter().any(|i| i.code == "PCBA_TALL_PART_SHADOW"), "{:?}", r_close.issues);

        project.board.parts[1].x = 142.0; // 1.2 mm gap >= 0.80 mm
        let r_far = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        assert!(!r_far.issues.iter().any(|i| i.code == "PCBA_TALL_PART_SHADOW"));
    }

    #[test]
    fn fiducial_face_span_and_keepout_checks_trigger_appropriately() {
        let mut project = Project::new("fid");
        project.board.outline = Some(BoardOutline::rectangle(0.0, 0.0, 600.0, 400.0, Default::default()));
        // Front fine-pitch IC, plus two clustered front fiducials (5 mm apart << 25% of 72 mm diagonal)
        // and an SMD resistor overlapping FID1 keepout (0.6 mm from FID1 center).
        add_part(&mut project, "u1", "U1", "Package_DFN_QFN:QFN-16", 300.0, 200.0, "front");
        add_part(&mut project, "fid1", "FID1", "Fiducial:Fiducial_1mm_Mask2mm", 50.0, 50.0, "front");
        add_part(&mut project, "fid2", "FID2", "Fiducial:Fiducial_1mm_Mask2mm", 100.0, 50.0, "front");
        add_part(&mut project, "r1", "R1", "Resistor_SMD:R_0402_1005Metric", 56.0, 50.0, "front");
        project.schematic.synchronize_top_module_from_legacy_view();
        let lib = HashMap::from([
            ("qfn".into(), fp_entry("qfn", "Package_DFN_QFN:QFN-16", 40.0, 40.0, (1..=8).map(|i| smd_pad(&i.to_string(), i as f64 * 4.5, 0.0, 2.5, 6.0)).collect())),
            ("fid".into(), fp_entry("fid", "Fiducial:Fiducial_1mm_Mask2mm", 10.0, 10.0, vec![smd_pad("1", 0.0, 0.0, 10.0, 10.0)])),
            ("r0402".into(), fp_entry("r0402", "Resistor_SMD:R_0402_1005Metric", 16.0, 8.0, vec![
                smd_pad("1", 0.0, 1.0, 5.0, 6.0),
                smd_pad("2", 11.0, 1.0, 5.0, 6.0),
            ])),
        ]);
        let report = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        assert!(report.issues.iter().any(|i| i.code == "PCBA_FIDUCIAL_SPAN"), "{:?}", report.issues);
        assert!(report.issues.iter().any(|i| i.code == "PCBA_FIDUCIAL_KEEPOUT"), "{:?}", report.issues);
    }

    #[test]
    fn stencil_area_ratio_bridge_and_thermal_pad_paste_checks_trigger() {
        let mut project = Project::new("stencil");
        add_part(&mut project, "u1", "U1", "Package_DFN_QFN:QFN-8", 100.0, 100.0, "front");
        project.schematic.synchronize_top_module_from_legacy_view();
        let lib = HashMap::from([("qfn".into(), fp_entry("qfn", "Package_DFN_QFN:QFN-8", 60.0, 60.0, vec![
            // Tiny 0.25 x 0.25 mm pads on 0.39 mm pitch => area ratio 0.52 < 0.66, web 0.14 mm < 0.15 mm.
            smd_pad("1", 0.0, 0.0, 2.5, 2.5),
            smd_pad("2", 3.9, 0.0, 2.5, 2.5),
            // Large 4.0 x 4.0 mm exposed pad => segmented into windowpanes.
            smd_pad("9", 10.0, 10.0, 40.0, 40.0),
        ]))]);
        let report = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        assert!(report.issues.iter().any(|i| i.code == "PCBA_STENCIL_AREA_RATIO"), "{:?}", report.issues);
        assert!(report.issues.iter().any(|i| i.code == "PCBA_STENCIL_BRIDGE"), "{:?}", report.issues);
        assert!(
            report.issues.iter().any(|i| i.code == "PCBA_THERMAL_PAD_PASTE" && matches!(i.severity, ValidationSeverity::Info)),
            "{:?}",
            report.issues
        );
        project.board.stencil_thickness_um = std::num::NonZeroU16::new(80);
        let thin = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        assert!(!thin.issues.iter().any(|i| i.code == "PCBA_STENCIL_AREA_RATIO"));
        assert!(thin.issues.iter().any(|i| i.code == "PCBA_STENCIL_BRIDGE"));
        let path = collect_part_pad_flashes(&project, &lib)[0].0.component_path.clone().unwrap();
        project.board.paste_inset_um.insert(path, 10);
        let adjusted = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        assert!(!adjusted.issues.iter().any(|i| i.code == "PCBA_STENCIL_BRIDGE"));
    }

    #[test]
    fn abutting_same_net_pads_do_not_trigger_mask_or_stencil_bridge() {
        let mut project = Project::new("abut");
        add_part(&mut project, "j1", "J1", "Connector_USB:USB_C", 100.0, 100.0, "front");
        project.schematic.nets.push(core_rs::Net {
            name: "GND".into(),
            pins: vec!["j1:A1".into(), "j1:B12".into()],
        });
        project.schematic.nets.push(core_rs::Net {
            name: "VBUS".into(),
            pins: vec!["j1:A4".into()],
        });
        project.schematic.synchronize_top_module_from_legacy_view();
        project.board.soldermask_expansion = Some(0.5);
        let lib = HashMap::from([("usb".into(), fp_entry("usb", "Connector_USB:USB_C", 60.0, 40.0, vec![
            // A1 and B12 abutting on the same net GND (gap = 0).
            smd_pad("A1", 0.0, 0.0, 6.0, 10.0),
            smd_pad("B12", 6.0, 0.0, 6.0, 10.0),
            // A4 on VBUS close to B12 (gap = 1.0 canvas = 0.10 mm, mask web = 0.00 mm < 0.08 mm).
            smd_pad("A4", 13.0, 0.0, 6.0, 10.0),
        ]))]);
        let report = run_pcba_check(&project, &lib, PcbaProfile::JlcpcbEconomic);
        let mask_msgs: Vec<_> = report
            .issues
            .iter()
            .filter(|i| i.code == "PCBA_SOLDER_MASK_BRIDGE")
            .map(|i| i.message.as_str())
            .collect();
        assert_eq!(mask_msgs.len(), 1, "{mask_msgs:?}");
        assert!(mask_msgs[0].contains("J1.A4"), "{mask_msgs:?}");
        let stencil_msgs: Vec<_> = report
            .issues
            .iter()
            .filter(|i| i.code == "PCBA_STENCIL_BRIDGE")
            .map(|i| i.message.as_str())
            .collect();
        assert_eq!(stencil_msgs.len(), 1, "{stencil_msgs:?}");
        assert!(stencil_msgs[0].contains("J1.A4"), "{stencil_msgs:?}");
    }
}
