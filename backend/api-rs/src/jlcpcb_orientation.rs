//! Deterministic JLCPCB/EasyEDA component zero-angle resolution.
//!
//! Combines three layers without performing network I/O during export:
//! 1. Human-reviewed `rotation_reviews` stored in the project's sourcing plan.
//! 2. Cached EasyEDA/JLCPCB component pad-cloud + Pin-1 geometric matching
//!    populated on demand by `resolve_jlcpcb_orientations`.
//! 3. Built-in 2-tier fallback table: `(lcsc_id, footprint_ref)` overrides
//!    followed by package-family heuristics.
use crate::auth::State;
use crate::common::footprint::{resolve_part_geometry, ResolvedGeom};
use crate::{project_revision, AppState};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::model::RotationReview;
use core_rs::{expand_components, ChangeSet, ChangeSetOperation};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OrientationSource {
    HumanVerified,
    EasyedaPin1Verified,
    LcscOverride,
    PackageHeuristic,
    ReviewPending,
    Unverified,
}

impl OrientationSource {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::HumanVerified => "verified",
            Self::EasyedaPin1Verified => "easyeda_pin1_verified",
            Self::LcscOverride => "lcsc_override",
            Self::PackageHeuristic => "package_heuristic",
            Self::ReviewPending => "review_pending",
            Self::Unverified => "unverified",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedOrientation {
    pub(crate) offset_deg: i32,
    pub(crate) source: OrientationSource,
    pub(crate) verified: bool,
    pub(crate) note: Option<String>,
    pub(crate) evidence_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct EasyedaPad {
    pub(crate) pin: String,
    /// X in mm relative to EasyEDA footprint origin (Y-up frame).
    pub(crate) x_mm: f64,
    /// Y in mm relative to EasyEDA footprint origin (Y-up frame).
    pub(crate) y_mm: f64,
    pub(crate) w_mm: f64,
    pub(crate) h_mm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct EasyedaFootprintCache {
    pub(crate) lcsc_id: String,
    pub(crate) source_url: String,
    pub(crate) raw_sha256: String,
    pub(crate) pads: Vec<EasyedaPad>,
    /// Optional schematic symbol `pin_number -> pin_name` map extracted from
    /// `result.dataStr` (e.g. `"1" -> "A"`, `"2" -> "K"` on polarized 2-pin LEDs/diodes).
    #[serde(default)]
    pub(crate) symbol_pin_names: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PadMatchResult {
    pub(crate) offset_deg: i32,
    pub(crate) pin1_error_mm: f64,
    pub(crate) pad_rms_error_mm: f64,
    pub(crate) pad_max_error_mm: f64,
    pub(crate) matched_pad_count: usize,
}

pub(crate) fn easyeda_api_url(lcsc_id: &str) -> String {
    format!(
        "https://easyeda.com/api/products/{}/components?version=6.4.19.5",
        lcsc_id.trim()
    )
}

fn cache_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("AIR_EDA_EASYEDA_CACHE_DIR") {
        return Some(PathBuf::from(dir));
    }
    if cfg!(test) {
        return None;
    }
    Some(crate::data_dir().join("cache").join("easyeda"))
}

fn sanitize_lcsc_id(lcsc_id: &str) -> Option<String> {
    let trimmed = lcsc_id.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    Some(trimmed.to_ascii_uppercase())
}

pub(crate) fn load_cached_easyeda_footprint(lcsc_id: &str) -> Option<EasyedaFootprintCache> {
    let dir = cache_dir()?;
    let id = sanitize_lcsc_id(lcsc_id)?;
    let path = dir.join(format!("{id}.json"));
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<EasyedaFootprintCache>(&text).ok()
}

pub(crate) fn save_cached_easyeda_footprint(cache: &EasyedaFootprintCache) -> Result<(), String> {
    let Some(dir) = cache_dir() else {
        return Ok(());
    };
    let id = sanitize_lcsc_id(&cache.lcsc_id)
        .ok_or_else(|| format!("invalid LCSC part id: {}", cache.lcsc_id))?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("failed to create EasyEDA cache dir: {e}"))?;
    let path = dir.join(format!("{id}.json"));
    let tmp = dir.join(format!("{id}.json.tmp"));
    let text = serde_json::to_string_pretty(cache).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text + "\n")
        .and_then(|_| std::fs::rename(&tmp, &path))
        .map_err(|e| format!("failed to write EasyEDA cache: {e}"))
}

fn value_as_f64(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
}

/// Parse an EasyEDA `api/products/{lcsc_id}/components` JSON payload into
/// Y-up millimetre pad geometry with a SHA-256 digest of the raw payload.
pub(crate) fn parse_easyeda_component_json(
    lcsc_id: &str,
    raw_json: &str,
) -> Result<EasyedaFootprintCache, String> {
    let mut hasher = Sha256::new();
    hasher.update(raw_json.as_bytes());
    let raw_sha256 = format!("{:x}", hasher.finalize());

    let root: Value =
        serde_json::from_str(raw_json).map_err(|e| format!("invalid EasyEDA JSON: {e}"))?;
    let package_detail = root
        .pointer("/result/packageDetail")
        .or_else(|| root.get("packageDetail"))
        .ok_or_else(|| "EasyEDA response missing packageDetail".to_string())?;
    let data_val = package_detail
        .get("dataStr")
        .ok_or_else(|| "EasyEDA packageDetail missing dataStr".to_string())?;
    let owned_data;
    let data_str = if let Some(s) = data_val.as_str() {
        owned_data = serde_json::from_str::<Value>(s)
            .map_err(|e| format!("invalid EasyEDA dataStr string: {e}"))?;
        &owned_data
    } else {
        data_val
    };

    let head_x = data_str
        .pointer("/head/x")
        .and_then(value_as_f64)
        .unwrap_or(0.0);
    let head_y = data_str
        .pointer("/head/y")
        .and_then(value_as_f64)
        .unwrap_or(0.0);
    let shapes = data_str
        .get("shape")
        .and_then(Value::as_array)
        .ok_or_else(|| "EasyEDA dataStr missing shape array".to_string())?;

    // EasyEDA coordinates use 10-mil units (1 unit = 0.254 mm) in a Y-down frame.
    const TEN_MIL_MM: f64 = 0.254;
    let mut pads = Vec::new();
    for entry in shapes {
        let Some(raw) = entry.as_str() else {
            continue;
        };
        if !raw.starts_with("PAD~") {
            continue;
        }
        let fields: Vec<&str> = raw.split('~').collect();
        if fields.len() < 9 {
            continue;
        }
        let layer = fields[6].trim();
        if !matches!(layer, "1" | "2" | "11") {
            continue;
        }
        let Ok(cx) = fields[2].trim().parse::<f64>() else {
            continue;
        };
        let Ok(cy) = fields[3].trim().parse::<f64>() else {
            continue;
        };
        let w = fields[4].trim().parse::<f64>().unwrap_or(0.0) * TEN_MIL_MM;
        let h = fields[5].trim().parse::<f64>().unwrap_or(0.0) * TEN_MIL_MM;
        let pin = fields[8].trim().to_string();
        pads.push(EasyedaPad {
            pin,
            x_mm: (cx - head_x) * TEN_MIL_MM,
            y_mm: -(cy - head_y) * TEN_MIL_MM,
            w_mm: w,
            h_mm: h,
        });
    }

    if pads.is_empty() {
        return Err(format!("no copper PAD shapes found for {lcsc_id}"));
    }

    let symbol_pin_names = extract_easyeda_symbol_pin_names(&root);

    Ok(EasyedaFootprintCache {
        lcsc_id: lcsc_id.trim().to_ascii_uppercase(),
        source_url: easyeda_api_url(lcsc_id),
        raw_sha256,
        pads,
        symbol_pin_names,
    })
}

/// Extract schematic symbol `pin_number -> pin_name` from `result.dataStr.shape` `P~...` entries.
fn extract_easyeda_symbol_pin_names(root: &Value) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some(data_val) = root
        .pointer("/result/dataStr")
        .or_else(|| root.get("dataStr"))
    else {
        return map;
    };
    let owned_data;
    let data_str = if let Some(s) = data_val.as_str() {
        let Ok(parsed) = serde_json::from_str::<Value>(s) else {
            return map;
        };
        owned_data = parsed;
        &owned_data
    } else {
        data_val
    };
    let Some(shapes) = data_str.get("shape").and_then(Value::as_array) else {
        return map;
    };
    for entry in shapes {
        let Some(raw) = entry.as_str() else {
            continue;
        };
        if !raw.starts_with("P~") {
            continue;
        }
        let segments: Vec<&str> = raw.split("^^").collect();
        let header: Vec<&str> = segments[0].split('~').collect();
        let Some(pin_num) = header.get(3).map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            continue;
        };
        // EasyEDA symbol pin labels live in `segments[3]` (`0~x~y~rot~NAME~...`)
        // while `segments[4]` holds the visible pin number text.
        if let Some(name_seg) = segments.get(3) {
            let fields: Vec<&str> = name_seg.split('~').collect();
            if let Some(pin_name) = fields.get(4).map(|s| s.trim()).filter(|s| !s.is_empty()) {
                map.insert(pin_num.to_string(), pin_name.to_string());
            }
        }
    }
    map
}

#[derive(Clone)]
struct PointPad {
    pin: String,
    x: f64,
    y: f64,
}

fn rotate_ccw(x: f64, y: f64, deg: i32) -> (f64, f64) {
    match deg.rem_euclid(360) {
        0 => (x, y),
        90 => (-y, x),
        180 => (-x, -y),
        270 => (y, -x),
        _ => (x, y),
    }
}

fn pin1_centroid(pads: &[PointPad]) -> Option<(f64, f64)> {
    for target in ["1", "A1", "K"] {
        let matching: Vec<_> = pads
            .iter()
            .filter(|p| p.pin.trim().eq_ignore_ascii_case(target))
            .collect();
        if !matching.is_empty() {
            let n = matching.len() as f64;
            let sx: f64 = matching.iter().map(|p| p.x).sum();
            let sy: f64 = matching.iter().map(|p| p.y).sum();
            return Some((sx / n, sy / n));
        }
    }
    None
}

fn center_cloud(pads: &mut [PointPad]) {
    if pads.is_empty() {
        return;
    }
    let n = pads.len() as f64;
    let mx: f64 = pads.iter().map(|p| p.x).sum::<f64>() / n;
    let my: f64 = pads.iter().map(|p| p.y).sum::<f64>() / n;
    for pad in pads {
        pad.x -= mx;
        pad.y -= my;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TwoPinPolarity {
    /// Diode / LED footprints: KiCad Pin 1 = Cathode (`K`/`-`), Pin 2 = Anode (`A`/`+`).
    Diode,
    /// Polarized capacitors: KiCad Pin 1 = Anode (`+`/`A`), Pin 2 = Cathode (`-`/`K`).
    PolarizedCap,
}

fn two_pin_polarity_kind(footprint_ref: &str) -> Option<TwoPinPolarity> {
    let fp = local_footprint_name(footprint_ref);
    if fp.starts_with("LED_")
        || fp.starts_with("LED-")
        || fp.starts_with("D_")
        || fp.starts_with("D-")
        || fp.starts_with("DIODE")
        || fp.contains("SOD-")
        || fp.contains("SMA_")
        || fp.contains("SMB_")
        || fp.contains("SMC_")
    {
        return Some(TwoPinPolarity::Diode);
    }
    if fp.starts_with("CP_")
        || fp.starts_with("CP-")
        || fp.starts_with("C_POL")
        || fp.starts_with("CAP_POL")
    {
        return Some(TwoPinPolarity::PolarizedCap);
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PolarityRole {
    Cathode,
    Anode,
}

fn classify_polarity_token(token: &str) -> Option<PolarityRole> {
    let up = token.trim().to_ascii_uppercase();
    match up.as_str() {
        "K" | "-" | "CATHODE" | "CAT" | "N" | "NEG" => Some(PolarityRole::Cathode),
        "A" | "+" | "ANODE" | "AN" | "P" | "POS" => Some(PolarityRole::Anode),
        _ => None,
    }
}

fn pad_polarity_role(pad_pin: &str, symbol_pin_names: &BTreeMap<String, String>) -> Option<PolarityRole> {
    if let Some(sym_name) = symbol_pin_names.get(pad_pin.trim()) {
        if let Some(role) = classify_polarity_token(sym_name) {
            return Some(role);
        }
    }
    // Some symbol definitions store Case-insensitive keys
    for (k, v) in symbol_pin_names {
        if k.trim().eq_ignore_ascii_case(pad_pin.trim()) {
            if let Some(role) = classify_polarity_token(v) {
                return Some(role);
            }
        }
    }
    classify_polarity_token(pad_pin)
}

fn dedup_colocated_pads(pads: Vec<PointPad>, tol_mm: f64) -> (Vec<PointPad>, bool) {
    let before = pads.len();
    let mut out: Vec<PointPad> = Vec::new();
    for pad in pads {
        if !out
            .iter()
            .any(|existing| (existing.x - pad.x).hypot(existing.y - pad.y) <= tol_mm)
        {
            out.push(pad);
        }
    }
    let changed = out.len() != before;
    (out, changed)
}

/// Deterministically match AIR-EDA footprint pads (converted to Y-up mm)
/// against EasyEDA 0-degree pads by checking all 4 cardinal CCW offsets.
pub(crate) fn match_pad_clouds(
    footprint_ref: &str,
    aired_geom: &ResolvedGeom,
    easyeda: &EasyedaFootprintCache,
) -> Option<PadMatchResult> {
    let all_aired: Vec<PointPad> = aired_geom
        .pads
        .iter()
        .map(|p| PointPad {
            pin: p.pin.trim().to_string(),
            x: p.cx / 10.0,
            y: -p.cy / 10.0,
        })
        .collect();
    let all_easy: Vec<PointPad> = easyeda
        .pads
        .iter()
        .map(|p| PointPad {
            pin: p.pin.trim().to_string(),
            x: p.x_mm,
            y: p.y_mm,
        })
        .collect();

    let mut deduped = false;
    let (mut aired_pads, mut easy_pads) = if all_aired.len() == all_easy.len() {
        (all_aired, all_easy)
    } else {
        let filtered_aired: Vec<PointPad> = aired_geom
            .pads
            .iter()
            .filter(|p| !p.npth && !p.pin.trim().is_empty())
            .map(|p| PointPad {
                pin: p.pin.trim().to_string(),
                x: p.cx / 10.0,
                y: -p.cy / 10.0,
            })
            .collect();
        let filtered_easy: Vec<PointPad> = all_easy
            .into_iter()
            .filter(|p| !p.pin.is_empty())
            .collect();
        if filtered_aired.len() == filtered_easy.len() {
            (filtered_aired, filtered_easy)
        } else {
            // Merge colocated split pads (e.g. KiCad USB-C A1/B12 sharing one coordinate vs EasyEDA merged A1B12).
            let (dedup_aired, changed_a) = dedup_colocated_pads(filtered_aired, 0.15);
            let (dedup_easy, changed_e) = dedup_colocated_pads(filtered_easy, 0.15);
            if dedup_aired.len() != dedup_easy.len() {
                return None;
            }
            deduped = changed_a || changed_e;
            (dedup_aired, dedup_easy)
        }
    };

    if aired_pads.len() < 2 {
        return None;
    }

    // For 2-pin polarized packages (diodes, LEDs, polarized caps), EasyEDA pin numbering is not
    // standardized (e.g. C2286 numbers Anode=1, Cathode=2). Require explicit polarity identity
    // from `symbol_pin_names` or PAD labels rather than trusting raw pin "1"=="1".
    let polarity_kind = if aired_pads.len() == 2 {
        two_pin_polarity_kind(footprint_ref)
    } else {
        None
    };
    if let Some(kind) = polarity_kind {
        let roles: Vec<Option<PolarityRole>> = easy_pads
            .iter()
            .map(|p| pad_polarity_role(&p.pin, &easyeda.symbol_pin_names))
            .collect();
        let cathode_count = roles.iter().filter(|r| **r == Some(PolarityRole::Cathode)).count();
        let anode_count = roles.iter().filter(|r| **r == Some(PolarityRole::Anode)).count();
        if cathode_count != 1 || anode_count != 1 {
            return None;
        }
        for (pad, role) in easy_pads.iter_mut().zip(roles.into_iter()) {
            let role = role?;
            pad.pin = match (kind, role) {
                (TwoPinPolarity::Diode, PolarityRole::Cathode) => "1".to_string(),
                (TwoPinPolarity::Diode, PolarityRole::Anode) => "2".to_string(),
                (TwoPinPolarity::PolarizedCap, PolarityRole::Anode) => "1".to_string(),
                (TwoPinPolarity::PolarizedCap, PolarityRole::Cathode) => "2".to_string(),
            };
        }
        // Normalize KiCad pad names too if the footprint explicitly used A/K/+/-.
        for pad in &mut aired_pads {
            if let Some(role) = classify_polarity_token(&pad.pin) {
                pad.pin = match (kind, role) {
                    (TwoPinPolarity::Diode, PolarityRole::Cathode) => "1".to_string(),
                    (TwoPinPolarity::Diode, PolarityRole::Anode) => "2".to_string(),
                    (TwoPinPolarity::PolarizedCap, PolarityRole::Anode) => "1".to_string(),
                    (TwoPinPolarity::PolarizedCap, PolarityRole::Cathode) => "2".to_string(),
                };
            }
        }
    }

    center_cloud(&mut aired_pads);
    center_cloud(&mut easy_pads);

    let (mut min_x, mut max_x, mut min_y, mut max_y) =
        (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    for p in &aired_pads {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    let span = (max_x - min_x).max(max_y - min_y).max(0.5);
    let pin1_tol = (0.35_f64).max(0.20 * span);
    let pad_tol = (0.45_f64).max(0.25 * span);

    // Path 1: Pin-1 centroid anchored + greedy 1-to-1 pad-cloud matching.
    if let (Some((aired_p1x, aired_p1y)), Some((easy_p1x, easy_p1y))) =
        (pin1_centroid(&aired_pads), pin1_centroid(&easy_pads))
    {
        struct CandidateScore {
            offset_deg: i32,
            pin1_error_mm: f64,
            pad_rms_error_mm: f64,
            pad_max_error_mm: f64,
            score: f64,
        }

        let mut scores = Vec::with_capacity(4);
        for offset in [0, 90, 180, 270] {
            let (rp1x, rp1y) = rotate_ccw(easy_p1x, easy_p1y, offset);
            let pin1_err = (rp1x - aired_p1x).hypot(rp1y - aired_p1y);

            let rotated_easy: Vec<(String, f64, f64)> = easy_pads
                .iter()
                .map(|p| {
                    let (rx, ry) = rotate_ccw(p.x, p.y, offset);
                    (p.pin.clone(), rx, ry)
                })
                .collect();

            let mut used = vec![false; rotated_easy.len()];
            let mut sum_sq = 0.0;
            let mut max_err = 0.0_f64;
            for ap in &aired_pads {
                let named_match = if !ap.pin.is_empty() {
                    rotated_easy
                        .iter()
                        .enumerate()
                        .filter(|(idx, (pin, _, _))| {
                            !used[*idx] && pin.eq_ignore_ascii_case(&ap.pin)
                        })
                        .min_by(|(_, a), (_, b)| {
                            let da = (a.1 - ap.x).hypot(a.2 - ap.y);
                            let db = (b.1 - ap.x).hypot(b.2 - ap.y);
                            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .map(|(idx, (_, rx, ry))| (idx, (*rx - ap.x).hypot(*ry - ap.y)))
                } else {
                    None
                };
                let (chosen_idx, dist) = named_match.unwrap_or_else(|| {
                    rotated_easy
                        .iter()
                        .enumerate()
                        .filter(|(idx, _)| !used[*idx])
                        .map(|(idx, (_, rx, ry))| (idx, (*rx - ap.x).hypot(*ry - ap.y)))
                        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                        .unwrap()
                });
                used[chosen_idx] = true;
                sum_sq += dist * dist;
                max_err = max_err.max(dist);
            }
            let rms = (sum_sq / aired_pads.len() as f64).sqrt();
            scores.push(CandidateScore {
                offset_deg: offset,
                pin1_error_mm: pin1_err,
                pad_rms_error_mm: rms,
                pad_max_error_mm: max_err,
                score: pin1_err + rms,
            });
        }

        scores.sort_by(|a, b| {
            a.score
                .partial_cmp(&b.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let best = &scores[0];
        let runner_up = &scores[1];
        let unambiguous = runner_up.pin1_error_mm > best.pin1_error_mm + 0.25
            || runner_up.score > best.score * 1.5 + 0.15;

        if best.pin1_error_mm <= pin1_tol && best.pad_max_error_mm <= pad_tol && unambiguous {
            return Some(PadMatchResult {
                offset_deg: best.offset_deg,
                pin1_error_mm: best.pin1_error_mm,
                pad_rms_error_mm: best.pad_rms_error_mm,
                pad_max_error_mm: best.pad_max_error_mm,
                matched_pad_count: aired_pads.len(),
            });
        }
    }

    // Path 2: Pure asymmetric pad-cloud geometry fallback when Path 1 cannot align pin names
    // (e.g. merged USB-C connectors where KiCad uses A1..B12+S1 vs EasyEDA 1..4+A1B12).
    // Never accept 2-pin polarized components or non-deduped same-scheme Pin 1 disagreements.
    if polarity_kind.is_some() || aired_pads.len() < 4 {
        return None;
    }
    let common_named_pins = aired_pads
        .iter()
        .filter(|ap| {
            !ap.pin.is_empty()
                && easy_pads
                    .iter()
                    .any(|ep| !ep.pin.is_empty() && ep.pin.eq_ignore_ascii_case(&ap.pin))
        })
        .count();
    let both_exact_pin1 = aired_pads.iter().any(|p| p.pin == "1")
        && easy_pads.iter().any(|p| p.pin == "1");
    if !deduped && both_exact_pin1 && common_named_pins * 2 >= aired_pads.len() {
        return None;
    }

    struct GeomScore {
        offset_deg: i32,
        pad_rms_error_mm: f64,
        pad_max_error_mm: f64,
    }
    let mut geom_scores = Vec::with_capacity(4);
    for offset in [0, 90, 180, 270] {
        let rotated_easy: Vec<(f64, f64)> = easy_pads
            .iter()
            .map(|p| rotate_ccw(p.x, p.y, offset))
            .collect();
        let mut used = vec![false; rotated_easy.len()];
        let mut sum_sq = 0.0;
        let mut max_err = 0.0_f64;
        for ap in &aired_pads {
            let (chosen_idx, dist) = rotated_easy
                .iter()
                .enumerate()
                .filter(|(idx, _)| !used[*idx])
                .map(|(idx, (rx, ry))| (idx, (*rx - ap.x).hypot(*ry - ap.y)))
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap();
            used[chosen_idx] = true;
            sum_sq += dist * dist;
            max_err = max_err.max(dist);
        }
        geom_scores.push(GeomScore {
            offset_deg: offset,
            pad_rms_error_mm: (sum_sq / aired_pads.len() as f64).sqrt(),
            pad_max_error_mm: max_err,
        });
    }
    geom_scores.sort_by(|a, b| {
        a.pad_rms_error_mm
            .partial_cmp(&b.pad_rms_error_mm)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let best = &geom_scores[0];
    let runner_up = &geom_scores[1];
    let strict_max_tol = (0.45_f64).min(0.25 * span);
    if best.pad_rms_error_mm <= 0.20
        && best.pad_max_error_mm <= strict_max_tol
        && runner_up.pad_rms_error_mm > best.pad_rms_error_mm * 3.0 + 0.50
    {
        Some(PadMatchResult {
            offset_deg: best.offset_deg,
            pin1_error_mm: 0.0,
            pad_rms_error_mm: best.pad_rms_error_mm,
            pad_max_error_mm: best.pad_max_error_mm,
            matched_pad_count: aired_pads.len(),
        })
    } else {
        None
    }
}

fn local_footprint_name(footprint_ref: &str) -> String {
    footprint_ref
        .rsplit(':')
        .next()
        .unwrap_or(footprint_ref)
        .trim()
        .to_ascii_uppercase()
}

fn lcsc_footprint_override(lcsc_id: &str, footprint_ref: &str) -> Option<(i32, &'static str)> {
    let id = lcsc_id.trim().to_ascii_uppercase();
    let fp = local_footprint_name(footprint_ref);
    match id.as_str() {
        "C129581" if fp.contains("SOT-23-5") => Some((180, "verified JLCPCB C129581 SOT-23-5 zero-angle override")),
        "C7843" if fp.contains("SOT-23-6") => Some((180, "verified JLCPCB C7843 SOT-23-6 zero-angle override")),
        "C15741" if fp.contains("VSSOP-8") => Some((180, "verified JLCPCB C15741 VSSOP-8 zero-angle override")),
        "C7519" if fp.contains("SOT-23-6") => Some((270, "verified JLCPCB C7519 SOT-23-6 zero-angle override")),
        "C51118" if fp.contains("SOT-23-5") => Some((270, "verified JLCPCB C51118 SOT-23-5 zero-angle override")),
        "C415177" if fp.contains("SOT-23-6") => Some((270, "verified JLCPCB C415177 SOT-23-6 zero-angle override")),
        "C131025" if fp.contains("SOIC-8") => Some((270, "verified JLCPCB C131025 SOIC-8 zero-angle override")),
        "C2040" if fp.contains("QFN-56") => Some((0, "verified JLCPCB C2040 QFN-56 zero-angle override")),
        "C963349" if fp.contains("B3U-3000P") => Some((0, "verified JLCPCB C963349 B3U-3000P zero-angle override")),
        "C9002" if fp.contains("3225") => Some((0, "verified JLCPCB C9002 3225 crystal zero-angle override")),
        "C165948" if fp.contains("TYPE-C-31-M-12") => Some((0, "verified JLCPCB C165948 USB-C zero-angle override")),
        "C2286" if fp.contains("LED_0603") => Some((0, "verified JLCPCB C2286 LED_0603 zero-angle override")),
        "C965804" if fp.contains("LED_0603") => Some((0, "verified JLCPCB C965804 LED_0603 zero-angle override")),
        "C965807" if fp.contains("LED_0603") => Some((0, "verified JLCPCB C965807 LED_0603 zero-angle override")),
        "C965802" if fp.contains("LED_0603") => Some((0, "verified JLCPCB C965802 LED_0603 zero-angle override")),
        _ => None,
    }
}

fn package_heuristic_offset(footprint_ref: &str) -> Option<(i32, &'static str)> {
    let fp = local_footprint_name(footprint_ref);
    if fp.starts_with("SOT-23")
        || fp.starts_with("SOT23")
        || fp.starts_with("SOT-353")
        || fp.starts_with("SOT-363")
        || fp.starts_with("SC-70")
    {
        return Some((270, "KiCad-to-JLCPCB SOT-23/SC-70 heuristic"));
    }
    if fp.starts_with("SOIC-")
        || fp.starts_with("SOP-")
        || fp.starts_with("SSOP-")
        || fp.starts_with("TSSOP-")
        || fp.starts_with("VSSOP-")
        || fp.starts_with("MSOP-")
        || fp.starts_with("HTSSOP-")
    {
        return Some((270, "KiCad-to-JLCPCB gull-wing IC heuristic"));
    }
    if fp.starts_with("LQFP-") || fp.starts_with("TQFP-") || fp.starts_with("QFP-") {
        return Some((270, "KiCad-to-JLCPCB QFP heuristic"));
    }
    None
}

/// Resolve the JLCPCB CCW rotation offset for one `(candidate_id, footprint_ref)` pair.
pub(crate) fn resolve_orientation(
    candidate_id: Option<&str>,
    footprint_ref: &str,
    geom: Option<&ResolvedGeom>,
    reviews: &[RotationReview],
) -> ResolvedOrientation {
    if let Some(id) = candidate_id {
        if let Some(review) = reviews
            .iter()
            .find(|r| r.candidate_id == id && r.footprint_ref == footprint_ref)
        {
            if review.status == "verified" {
                return ResolvedOrientation {
                    offset_deg: review.rotation_offset_deg.rem_euclid(360),
                    source: OrientationSource::HumanVerified,
                    verified: true,
                    note: review.note.clone(),
                    evidence_sha256: None,
                };
            }
            return ResolvedOrientation {
                offset_deg: review.rotation_offset_deg.rem_euclid(360),
                source: OrientationSource::ReviewPending,
                verified: false,
                note: review.note.clone(),
                evidence_sha256: None,
            };
        }

        if let Some(geom) = geom {
            if let Some(cache) = load_cached_easyeda_footprint(id) {
                if let Some(matched) = match_pad_clouds(footprint_ref, geom, &cache) {
                    return ResolvedOrientation {
                        offset_deg: matched.offset_deg,
                        source: OrientationSource::EasyedaPin1Verified,
                        verified: true,
                        note: Some(format!(
                            "EasyEDA pad-cloud match ({} pads, pin1 err {:.3} mm)",
                            matched.matched_pad_count, matched.pin1_error_mm
                        )),
                        evidence_sha256: Some(cache.raw_sha256),
                    };
                }
            }
        }

        if let Some((offset, note)) = lcsc_footprint_override(id, footprint_ref) {
            return ResolvedOrientation {
                offset_deg: offset,
                source: OrientationSource::LcscOverride,
                verified: false,
                note: Some(note.to_string()),
                evidence_sha256: None,
            };
        }
    }

    if let Some((offset, note)) = package_heuristic_offset(footprint_ref) {
        return ResolvedOrientation {
            offset_deg: offset,
            source: OrientationSource::PackageHeuristic,
            verified: false,
            note: Some(note.to_string()),
            evidence_sha256: None,
        };
    }

    ResolvedOrientation {
        offset_deg: 0,
        source: OrientationSource::Unverified,
        verified: false,
        note: None,
        evidence_sha256: None,
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ResolveOrientationsRequest {
    #[serde(default)]
    pub(crate) refresh: bool,
    #[serde(default)]
    pub(crate) apply_to_reviews: bool,
    #[serde(default)]
    pub(crate) lcsc_ids: Vec<String>,
}

fn fetch_easyeda_component_json(lcsc_id: &str) -> Result<String, String> {
    let url = easyeda_api_url(lcsc_id);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();
    let resp = agent
        .get(&url)
        .set("Accept", "application/json")
        .set("User-Agent", "AIR-eda/0.1")
        .call()
        .map_err(|e| format!("EasyEDA fetch failed for {lcsc_id}: {e}"))?;
    resp.into_string()
        .map_err(|e| format!("EasyEDA read failed for {lcsc_id}: {e}"))
}

/// POST /api/v1/projects/:id/sourcing/resolve-orientations
/// Fetches EasyEDA 0-degree footprint geometry on demand, caches it with SHA-256,
/// computes deterministic Pin-1 rotation offsets, and optionally saves them as
/// verified `rotation_reviews` in the project's sourcing plan.
pub(crate) async fn resolve_project_orientations(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<ResolveOrientationsRequest>,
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
    let Some(sourcing) = project.sourcing.as_ref() else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "error": "project has no saved sourcing plan" })),
        )
            .into_response();
    };

    let library = state.project_footprints(&project).await;
    let expanded = expand_components(&project.schematic);
    let by_path: BTreeMap<_, _> = expanded
        .components
        .iter()
        .map(|c| (c.component_path.clone(), c))
        .collect();

    let filter: BTreeSet<String> = request
        .lcsc_ids
        .iter()
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();

    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for (path, sel) in &sourcing.selections {
        let Some(cand_id) = sel.candidate_id.as_ref() else {
            continue;
        };
        if !filter.is_empty() && !filter.contains(&cand_id.trim().to_ascii_uppercase()) {
            continue;
        }
        let fp = by_path
            .get(path)
            .and_then(|c| c.footprint_ref.clone())
            .unwrap_or_else(|| sel.expected_footprint.clone());
        pairs.insert((cand_id.clone(), fp));
    }

    let mut results = Vec::new();
    let mut matched_reviews: Vec<RotationReview> = Vec::new();
    for (cand_id, fp) in pairs {
        let Some(geom) = resolve_part_geometry(&fp, &library) else {
            results.push(json!({
                "candidate_id": cand_id,
                "footprint_ref": fp,
                "status": "error",
                "error": "footprint geometry unresolved in AIR-eda library",
            }));
            continue;
        };

        let cached = if request.refresh {
            None
        } else {
            load_cached_easyeda_footprint(&cand_id)
        };
        let cache_res = match cached {
            Some(c) => Ok(c),
            None => {
                let id_clone = cand_id.clone();
                let fetched = tokio::task::spawn_blocking(move || {
                    let raw = fetch_easyeda_component_json(&id_clone)?;
                    parse_easyeda_component_json(&id_clone, &raw)
                })
                .await;
                match fetched {
                    Ok(Ok(parsed)) => {
                        if let Err(err) = save_cached_easyeda_footprint(&parsed) {
                            results.push(json!({
                                "candidate_id": cand_id,
                                "footprint_ref": fp,
                                "status": "cache_warning",
                                "warning": err,
                            }));
                        }
                        Ok(parsed)
                    }
                    Ok(Err(err)) => Err(err),
                    Err(err) => Err(format!("worker join error: {err}")),
                }
            }
        };

        match cache_res {
            Ok(cache) => {
                if let Some(matched) = match_pad_clouds(&fp, &geom, &cache) {
                    matched_reviews.push(RotationReview {
                        candidate_id: cand_id.clone(),
                        footprint_ref: fp.clone(),
                        rotation_offset_deg: matched.offset_deg,
                        status: "verified".into(),
                        reviewer: Some("easyeda_pin1_verified".into()),
                        note: Some(format!(
                            "EasyEDA sha256={} ({} pads, pin1_err={:.3}mm, pad_rms={:.3}mm)",
                            &cache.raw_sha256[..12.min(cache.raw_sha256.len())],
                            matched.matched_pad_count,
                            matched.pin1_error_mm,
                            matched.pad_rms_error_mm
                        )),
                    });
                    results.push(json!({
                        "candidate_id": cand_id,
                        "footprint_ref": fp,
                        "status": "matched",
                        "source": OrientationSource::EasyedaPin1Verified,
                        "offset_deg": matched.offset_deg,
                        "pin1_error_mm": matched.pin1_error_mm,
                        "pad_rms_error_mm": matched.pad_rms_error_mm,
                        "pad_max_error_mm": matched.pad_max_error_mm,
                        "matched_pad_count": matched.matched_pad_count,
                        "raw_sha256": cache.raw_sha256,
                    }));
                } else {
                    let fallback = resolve_orientation(
                        Some(&cand_id),
                        &fp,
                        Some(&geom),
                        &sourcing.rotation_reviews,
                    );
                    results.push(json!({
                        "candidate_id": cand_id,
                        "footprint_ref": fp,
                        "status": "ambiguous_or_mismatch",
                        "fallback_source": fallback.source,
                        "fallback_offset_deg": fallback.offset_deg,
                        "raw_sha256": cache.raw_sha256,
                    }));
                }
            }
            Err(err) => {
                let fallback = resolve_orientation(
                    Some(&cand_id),
                    &fp,
                    Some(&geom),
                    &sourcing.rotation_reviews,
                );
                results.push(json!({
                    "candidate_id": cand_id,
                    "footprint_ref": fp,
                    "status": "fetch_failed",
                    "error": err,
                    "fallback_source": fallback.source,
                    "fallback_offset_deg": fallback.offset_deg,
                }));
            }
        }
    }

    let mut applied = false;
    let mut revision = project_revision(&project).to_string();
    if request.apply_to_reviews && !matched_reviews.is_empty() {
        let mut projects = state.projects.write().await;
        if let Some(live) = projects.get_mut(&id) {
            if let Some(mut next_plan) = live.sourcing.clone() {
                for incoming in &matched_reviews {
                    if let Some(existing) = next_plan.rotation_reviews.iter_mut().find(|r| {
                        r.candidate_id == incoming.candidate_id
                            && r.footprint_ref == incoming.footprint_ref
                    }) {
                        *existing = incoming.clone();
                    } else {
                        next_plan.rotation_reviews.push(incoming.clone());
                    }
                }
                let before = live.clone();
                let mut after = before.clone();
                let cs = ChangeSet {
                    id: format!("orientations-{revision}"),
                    author: "jlcpcb_orientation".into(),
                    created_at: String::new(),
                    rationale: Some(
                        "Apply EasyEDA Pin-1 verified JLCPCB rotation offsets".into(),
                    ),
                    operations: vec![ChangeSetOperation::SetSourcingPlan {
                        plan: Some(next_plan),
                    }],
                };
                if let Err(err) = core_rs::apply_changeset(&mut after, &cs) {
                    return (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(json!({ "error": err.to_string() })),
                    )
                        .into_response();
                }
                if let Err(err) = state.project_db.upsert(&after) {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "error": err.to_string() })),
                    )
                        .into_response();
                }
                *live = after;
                state
                    .project_history
                    .write()
                    .await
                    .entry(id.clone())
                    .or_default()
                    .record(before, live.clone(), cs);
                state.announce_revision(live);
                revision = project_revision(live).to_string();
                applied = true;
            }
        }
    }

    Json(json!({
        "project_id": id,
        "revision": revision,
        "applied_to_reviews": applied,
        "matched_count": matched_reviews.len(),
        "results": results,
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::footprint::PadCenter;
    use crate::FootprintBody;

    fn sot23_6_geom() -> ResolvedGeom {
        // KiCad SOT-23-6 in Y-down canvas units (10 units = 1 mm):
        // Pin 1 top-left (-0.95, -0.95 canvas => (-0.95, +0.95) Y-up mm)
        // Pin 3 bottom-left (-0.95, +0.95 canvas => (-0.95, -0.95) Y-up mm)
        // Pin 4 bottom-right (+0.95, +0.95 canvas), Pin 6 top-right (+0.95, -0.95 canvas)
        let pad = |pin: &str, x_mm: f64, y_down_mm: f64| PadCenter {
            pin: pin.into(),
            cx: x_mm * 10.0,
            cy: y_down_mm * 10.0,
            w: 11.0,
            h: 6.0,
            plated: false,
            npth: false,
            round: false,
            shape: "roundrect".into(),
            roundrect_rratio: 0.25,
            hole_width: 0.0,
            hole_height: 0.0,
            hole_angle: 0.0,
            opposite_side: false,
        };
        ResolvedGeom {
            body: FootprintBody {
                x: -15.0,
                y: -15.0,
                width: 30.0,
                height: 30.0,
                round: None,
            },
            width: 30.0,
            height: 30.0,
            pads: vec![
                pad("1", -0.95, -0.95),
                pad("2", -0.95, 0.0),
                pad("3", -0.95, 0.95),
                pad("4", 0.95, 0.95),
                pad("5", 0.95, 0.0),
                pad("6", 0.95, -0.95),
            ],
            silk: vec![],
        }
    }

    #[test]
    fn easyeda_parser_and_pad_cloud_matcher_distinguish_90_and_180_inversions() {
        // Construct EasyEDA SOT-23-6 with Pin 1 at top-right (+0.95, +0.95 Y-up mm -> y_down = -0.95)
        // in 10-mil units relative to head (0,0): 0.95mm / 0.254 = 3.74016
        let u = 0.95 / 0.254;
        // Case A: Pin 1 bottom-left in Y-up ((-0.95, -0.95) -> y_down = +u), horizontal pin rows
        // wait: if EasyEDA has Pin 1 at (-0.95, -0.95) Y-up, Pin 2 at (0, -0.95), Pin 3 at (+0.95, -0.95),
        // Pin 4 at (+0.95, +0.95), Pin 5 at (0, +0.95), Pin 6 at (-0.95, +0.95),
        // rotating +270° CCW maps (-0.95, -0.95) -> (-0.95, +0.95) [KiCad Pin 1!].
        let payload_270 = serde_json::json!({
            "result": {
                "packageDetail": {
                    "dataStr": {
                        "head": { "x": 0.0, "y": 0.0 },
                        "shape": [
                            format!("PAD~RECT~{:.4}~{:.4}~4~2~1~~1~", -u, u),
                            format!("PAD~RECT~0.0000~{:.4}~4~2~1~~2~", u),
                            format!("PAD~RECT~{:.4}~{:.4}~4~2~1~~3~", u, u),
                            format!("PAD~RECT~{:.4}~{:.4}~4~2~1~~4~", u, -u),
                            format!("PAD~RECT~0.0000~{:.4}~4~2~1~~5~", -u),
                            format!("PAD~RECT~{:.4}~{:.4}~4~2~1~~6~", -u, -u),
                        ]
                    }
                }
            }
        });
        let cache_270 =
            parse_easyeda_component_json("C7519", &payload_270.to_string()).unwrap();
        assert_eq!(cache_270.raw_sha256.len(), 64);
        let geom = sot23_6_geom();
        let m270 = match_pad_clouds("Package_TO_SOT_SMD:SOT-23-6", &geom, &cache_270)
            .expect("should match at 270 deg");
        assert_eq!(m270.offset_deg, 270);
        assert!(m270.pin1_error_mm < 1e-3);

        // Case B: Symmetric SOT-23-6 with Pin 1 on opposite side (bottom-right: (+0.95, -0.95) Y-up -> (+u, +u) Y-down)
        // Rotating +180° CCW maps (+0.95, -0.95) -> (-0.95, +0.95) [KiCad Pin 1!].
        let payload_180 = serde_json::json!({
            "result": {
                "packageDetail": {
                    "dataStr": {
                        "head": { "x": 0.0, "y": 0.0 },
                        "shape": [
                            format!("PAD~RECT~{:.4}~{:.4}~4~2~1~~1~", u, u),
                            format!("PAD~RECT~{:.4}~0.0000~4~2~1~~2~", u),
                            format!("PAD~RECT~{:.4}~{:.4}~4~2~1~~3~", u, -u),
                            format!("PAD~RECT~{:.4}~{:.4}~4~2~1~~4~", -u, -u),
                            format!("PAD~RECT~{:.4}~0.0000~4~2~1~~5~", -u),
                            format!("PAD~RECT~{:.4}~{:.4}~4~2~1~~6~", -u, u),
                        ]
                    }
                }
            }
        });
        let cache_180 =
            parse_easyeda_component_json("C7843", &payload_180.to_string()).unwrap();
        let m180 = match_pad_clouds("Package_TO_SOT_SMD:SOT-23-6", &geom, &cache_180)
            .expect("should match at 180 deg");
        assert_eq!(m180.offset_deg, 180);
        assert!(m180.pin1_error_mm < 1e-3);
    }

    #[test]
    fn two_pin_polarized_led_uses_symbol_cathode_and_rejects_ambiguous() {
        let pad = |pin: &str, x_mm: f64, y_down_mm: f64| PadCenter {
            pin: pin.into(),
            cx: x_mm * 10.0,
            cy: y_down_mm * 10.0,
            w: 8.0,
            h: 8.0,
            plated: false,
            npth: false,
            round: false,
            shape: "rect".into(),
            roundrect_rratio: 0.0,
            hole_width: 0.0,
            hole_height: 0.0,
            hole_angle: 0.0,
            opposite_side: false,
        };
        let kicad_led = ResolvedGeom {
            body: FootprintBody {
                x: -10.0,
                y: -5.0,
                width: 20.0,
                height: 10.0,
                round: None,
            },
            width: 20.0,
            height: 10.0,
            // KiCad LED_0603: pin 1 = Cathode at -0.75mm (left), pin 2 = Anode at +0.75mm (right)
            pads: vec![pad("1", -0.75, 0.0), pad("2", 0.75, 0.0)],
            silk: vec![],
        };
        let u = 0.75 / 0.254;
        // Case 1: C2286 style — pad 2 is Cathode (left) and pad 1 is Anode (right) -> offset 0 deg
        let payload_c2286 = serde_json::json!({
            "result": {
                "dataStr": {
                    "shape": [
                        "P~show~0~2~-20~-5~180~gge28~0^^-20~-5^^M -20 -5 h 15~#800^^0~-1~-5~0~K~start~~~#800^^0~-9~-9~0~2~end~~~#800",
                        "P~show~0~1~20~-5~0~gge37~0^^20~-5^^M 20 -5 h -15~#800^^0~1~-5~0~A~end~~~#800^^0~9~-9~0~1~start~~~#800"
                    ]
                },
                "packageDetail": {
                    "dataStr": {
                        "head": { "x": 0.0, "y": 0.0 },
                        "shape": [
                            format!("PAD~RECT~{:.4}~0.0~3~3~1~~2~", -u),
                            format!("PAD~RECT~{:.4}~0.0~3~3~1~~1~", u),
                        ]
                    }
                }
            }
        });
        let cache_c2286 =
            parse_easyeda_component_json("C2286", &payload_c2286.to_string()).unwrap();
        assert_eq!(cache_c2286.symbol_pin_names.get("2").map(String::as_str), Some("K"));
        assert_eq!(cache_c2286.symbol_pin_names.get("1").map(String::as_str), Some("A"));
        let matched = match_pad_clouds("LED_SMD:LED_0603_1608Metric", &kicad_led, &cache_c2286)
            .expect("C2286 cathode=pin2 should match at 0 deg");
        assert_eq!(matched.offset_deg, 0);

        // Case 2: Polarized 2-pin LED without A/K symbol labels must return None rather than guess
        let payload_ambiguous = serde_json::json!({
            "result": {
                "packageDetail": {
                    "dataStr": {
                        "head": { "x": 0.0, "y": 0.0 },
                        "shape": [
                            format!("PAD~RECT~{:.4}~0.0~3~3~1~~1~", -u),
                            format!("PAD~RECT~{:.4}~0.0~3~3~1~~2~", u),
                        ]
                    }
                }
            }
        });
        let cache_ambiguous =
            parse_easyeda_component_json("C000001", &payload_ambiguous.to_string()).unwrap();
        assert!(
            match_pad_clouds("LED_SMD:LED_0603_1608Metric", &kicad_led, &cache_ambiguous).is_none()
        );
    }

    #[test]
    fn colocated_asymmetric_connector_matches_without_pin1_and_symmetric_fails() {
        let pad = |pin: &str, x_mm: f64, y_down_mm: f64, npth: bool| PadCenter {
            pin: pin.into(),
            cx: x_mm * 10.0,
            cy: y_down_mm * 10.0,
            w: 6.0,
            h: 6.0,
            plated: !npth,
            npth,
            round: false,
            shape: "rect".into(),
            roundrect_rratio: 0.0,
            hole_width: 0.0,
            hole_height: 0.0,
            hole_angle: 0.0,
            opposite_side: false,
        };
        // Asymmetric USB-C-like footprint: 2 colocated power pairs + 2 signal pads + 4 shield tabs + 2 NPTH
        let kicad_usbc = ResolvedGeom {
            body: FootprintBody {
                x: -50.0,
                y: -40.0,
                width: 100.0,
                height: 80.0,
                round: None,
            },
            width: 100.0,
            height: 80.0,
            pads: vec![
                pad("A1", -3.0, -2.5, false),
                pad("B12", -3.0, -2.5, false), // colocated with A1
                pad("A4", 3.0, -2.5, false),
                pad("B9", 3.0, -2.5, false), // colocated with A4
                pad("A6", -0.5, -2.5, false),
                pad("B6", 0.5, -2.5, false),
                pad("S1", -4.3, 1.5, false),
                pad("S1", 4.3, 1.5, false),
                pad("", -2.89, -1.8, true),
                pad("", 2.89, -1.8, true),
            ],
            silk: vec![],
        };
        let easy_pads: Vec<String> = vec![
            (-3.0_f64, 2.5_f64, "A1B12"),
            (3.0, 2.5, "A4B9"),
            (-0.5, 2.5, "B6"),
            (0.5, 2.5, "A6"),
            (-4.3, -1.5, "1"), // shield pad called "1" in EasyEDA!
            (4.3, -1.5, "2"),
        ]
        .into_iter()
        .map(|(x_mm, y_up_mm, pin)| {
            format!(
                "PAD~RECT~{:.4}~{:.4}~4~4~1~~{}~",
                x_mm / 0.254,
                -y_up_mm / 0.254,
                pin
            )
        })
        .collect();
        let payload_usbc = serde_json::json!({
            "result": {
                "packageDetail": {
                    "dataStr": {
                        "head": { "x": 0.0, "y": 0.0 },
                        "shape": easy_pads
                    }
                }
            }
        });
        let cache_usbc =
            parse_easyeda_component_json("C165948", &payload_usbc.to_string()).unwrap();
        let matched = match_pad_clouds(
            "Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12",
            &kicad_usbc,
            &cache_usbc,
        )
        .expect("asymmetric colocated USB-C should match at 0 deg via Path 2");
        assert_eq!(matched.offset_deg, 0);
        assert_eq!(matched.matched_pad_count, 6);

        // Symmetric 6-pin pad cloud without Pin 1 must NOT match via Path 2
        let geom = sot23_6_geom();
        let u = 0.95 / 0.254;
        let payload_pinless = serde_json::json!({
            "result": {
                "packageDetail": {
                    "dataStr": {
                        "head": { "x": 0.0, "y": 0.0 },
                        "shape": [
                            format!("PAD~RECT~{:.4}~{:.4}~4~2~1~~A~", -u, -u),
                            format!("PAD~RECT~{:.4}~0.0~4~2~1~~B~", -u),
                            format!("PAD~RECT~{:.4}~{:.4}~4~2~1~~C~", -u, u),
                            format!("PAD~RECT~{:.4}~{:.4}~4~2~1~~D~", u, u),
                            format!("PAD~RECT~{:.4}~0.0~4~2~1~~E~", u),
                            format!("PAD~RECT~{:.4}~{:.4}~4~2~1~~F~", u, -u),
                        ]
                    }
                }
            }
        });
        let cache_pinless =
            parse_easyeda_component_json("C000002", &payload_pinless.to_string()).unwrap();
        assert!(match_pad_clouds("Package_TO_SOT_SMD:SOT-23-6", &geom, &cache_pinless).is_none());
    }

    #[test]
    fn fallback_layers_distinguish_same_footprint_lcsc_overrides_and_heuristics() {
        let c129581 = resolve_orientation(Some("C129581"), "Package_TO_SOT_SMD:SOT-23-5", None, &[]);
        assert_eq!(c129581.offset_deg, 180);
        assert_eq!(c129581.source, OrientationSource::LcscOverride);
        assert!(!c129581.verified);

        let c51118 = resolve_orientation(Some("C51118"), "Package_TO_SOT_SMD:SOT-23-5", None, &[]);
        assert_eq!(c51118.offset_deg, 270);
        assert_eq!(c51118.source, OrientationSource::LcscOverride);

        let generic_soic =
            resolve_orientation(Some("C999999"), "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm", None, &[]);
        assert_eq!(generic_soic.offset_deg, 270);
        assert_eq!(generic_soic.source, OrientationSource::PackageHeuristic);
        assert!(!generic_soic.verified);

        let unknown = resolve_orientation(Some("C999999"), "Resistor_SMD:R_0402_1005Metric", None, &[]);
        assert_eq!(unknown.offset_deg, 0);
        assert_eq!(unknown.source, OrientationSource::Unverified);
    }
}
