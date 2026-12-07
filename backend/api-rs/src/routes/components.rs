use super::ApiError;
use crate::auth::State;
use crate::{AppState, ErrorResponse};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::Path as FsPath;

#[derive(Debug, Deserialize)]
pub struct ComponentListQuery {
    /// Filter by category (resistor, capacitor, mcu, etc.)
    pub category: Option<String>,
    /// Full-text search across id, name, tags
    pub q: Option<String>,
    /// Limit results
    pub limit: Option<usize>,
    /// Offset for pagination
    pub offset: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct ComponentListResponse {
    pub components: Vec<ComponentIndexEntry>,
    pub total: usize,
    pub category: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ComponentIndexEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub manufacturer: Option<String>,
    #[serde(default)]
    pub mpn: Option<String>,
    #[serde(default)]
    pub pin_count: usize,
    #[serde(default)]
    pub designator_prefix: String,
    #[serde(default)]
    pub footprint: String,
    #[serde(default)]
    pub version: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing: Option<serde_json::Value>,
    /// Kept out of listing, search and category counts — the component's
    /// file carries `hidden_from_search` — but still served by id, so a
    /// project that already uses it is unaffected.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    // `null` here used to make the whole index fail to parse, which
    // `unwrap_or_default()` then turned into an empty catalogue — 16,000 parts
    // gone, HTTP 200, nothing logged. Only `id` and `name` are required now.
    #[serde(default, deserialize_with = "string_or_empty")]
    pub updated_at: String,
}

/// Evidence required before a critical library part is allowed onto
/// manufacturing output. Fields stay optional for backwards compatibility.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartProvenance {
    #[serde(default)]
    pub critical: bool,
    #[serde(default)]
    pub datasheet_url: Option<String>,
    #[serde(default)]
    pub document_revision: Option<String>,
    #[serde(default)]
    pub retrieved_at: Option<String>,
    #[serde(default)]
    pub pin_verification: Option<String>,
    #[serde(default)]
    pub footprint_verification: Option<String>,
    #[serde(default)]
    pub reviewer: Option<String>,
    /// Structured evidence, one record per document; see `part_evidence`.
    /// Edited through its own endpoint, so a provenance update that omits it
    /// keeps what is stored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<super::part_evidence::PartEvidence>,
}

impl PartProvenance {
    /// Each evidence field still short of release, with what it holds now.
    pub(crate) fn unmet_requirements(&self) -> Vec<core_rs::IssueRequirement> {
        let present = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let mut unmet = Vec::new();
        for (field, value) in [
            ("datasheet_url", &self.datasheet_url),
            ("document_revision", &self.document_revision),
            ("retrieved_at", &self.retrieved_at),
        ] {
            if present(value).is_none() {
                unmet.push(core_rs::IssueRequirement {
                    field: field.to_string(),
                    actual_value: None,
                    required_value: "recorded".to_string(),
                });
            }
        }
        for (field, value) in [
            ("pin_verification", &self.pin_verification),
            ("footprint_verification", &self.footprint_verification),
        ] {
            if value.as_deref() != Some("verified") {
                unmet.push(core_rs::IssueRequirement {
                    field: field.to_string(),
                    actual_value: present(value),
                    required_value: "verified".to_string(),
                });
            }
        }
        if present(&self.reviewer).is_none() {
            unmet.push(core_rs::IssueRequirement {
                field: "reviewer".to_string(),
                actual_value: None,
                required_value: "recorded".to_string(),
            });
        }
        unmet
    }
}

/// "field is <actual>, requires <required>" — never just "field=required",
/// which reads as though the field already holds the required value.
pub(crate) fn describe_requirement(requirement: &core_rs::IssueRequirement) -> String {
    match &requirement.actual_value {
        Some(actual) => format!(
            "{} is {actual} (requires {})",
            requirement.field, requirement.required_value
        ),
        None => format!(
            "{} is missing (requires {})",
            requirement.field, requirement.required_value
        ),
    }
}

/// Shared manufacturing gate. Parts without an explicit critical provenance
/// record remain legacy/non-critical and do not change existing designs.
pub(crate) fn critical_part_verification_issues(
    project: &core_rs::Project,
    library_root: &std::path::Path,
) -> Vec<core_rs::ValidationIssue> {
    critical_part_review(project, library_root).1
}

/// How many placed occurrences are marked critical, and the issue for each
/// one whose evidence is incomplete. The count lets a status report tell
/// "every critical part is reviewed" apart from "no part is marked critical".
pub(crate) fn critical_part_review(
    project: &core_rs::Project,
    library_root: &std::path::Path,
) -> (usize, Vec<core_rs::ValidationIssue>) {
    let mut critical_count = 0usize;
    let expansion = core_rs::expand_components(&project.schematic);
    let occurrences = expansion
        .components
        .iter()
        .filter_map(|occurrence| {
            let component = project
                .schematic
                .modules
                .get(&occurrence.definition_module_id)?
                .components
                .iter()
                .find(|component| component.id == occurrence.component_id)?;
            Some((component, occurrence.component_path.to_string()))
        })
        .collect::<Vec<_>>();
    // Some legacy tests and pre-hierarchy projects only populate the flat view.
    let legacy = project
        .schematic
        .components
        .iter()
        .map(|component| (component, component.id.clone()))
        .collect::<Vec<_>>();
    let candidates = if occurrences.is_empty() {
        legacy
    } else {
        occurrences
    };

    let issues = candidates
        .into_iter()
        .filter_map(|(component, location_id)| {
            let id = component.symbol_ref.as_deref()?.trim();
            if id.is_empty() {
                return None;
            }
            let id = id.split('#').next()?;
            let record = crate::project_archive::component_record(project, library_root, id)?;
            let provenance: PartProvenance =
                serde_json::from_value(record["provenance"].clone()).unwrap_or_default();
            if !provenance.critical {
                return None;
            }
            critical_count += 1;
            let mut unmet = provenance.unmet_requirements();
            let structured = super::part_evidence::requirements(
                &provenance.evidence,
                provenance.pin_verification.as_deref() == Some("verified"),
                provenance.footprint_verification.as_deref() == Some("verified"),
                &record,
            );
            match structured {
                Some(more) => unmet.extend(more),
                // Verified by flat fields alone: it passes the export gate as it
                // always has, but the review is prose, not per-document evidence.
                None if unmet.is_empty() => {
                    return Some(core_rs::ValidationIssue {
                        code: "MFG_CRITICAL_PART_EVIDENCE_UNSTRUCTURED".to_string(),
                        severity: core_rs::ValidationSeverity::Warning,
                        message: format!(
                            "{} ({id}) is verified without per-document evidence (pin table, package drawing, land pattern)",
                            component.refdes
                        ),
                        hint: Some("Record each primary document with record_part_evidence so a footprint change retires the land review".to_string()),
                        location: Some(core_rs::IssueLocation::component(&location_id)),
                        detail: None,
                    });
                }
                None => {}
            }
            if unmet.is_empty() {
                return None;
            }
            Some(core_rs::ValidationIssue {
                code: "MFG_CRITICAL_PART_UNVERIFIED".to_string(),
                severity: core_rs::ValidationSeverity::Error,
                message: format!(
                    "{} ({id}) is critical but is not verified: {}",
                    component.refdes,
                    unmet.iter().map(describe_requirement).collect::<Vec<_>>().join("; ")
                ),
                hint: Some("Record primary datasheet provenance and have a reviewer verify both pin mapping and footprint before fabrication.".to_string()),
                location: Some(core_rs::IssueLocation::component(&location_id)),
                detail: Some(core_rs::IssueDetail {
                    collision: None,
                    requirements: unmet,
                }),
            })
        })
        .collect();
    (critical_count, issues)
}

/// Accept a missing or null timestamp as an empty one.
fn string_or_empty<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

/// Read the catalogue, skipping entries that will not parse.
///
/// One malformed component must cost that component, not the library. This used
/// to be `from_str::<Vec<_>>(..).unwrap_or_default()`, so a single bad entry
/// emptied the whole thing silently.
fn read_index(index_path: &std::path::Path) -> Option<Vec<ComponentIndexEntry>> {
    let contents = fs::read_to_string(index_path).ok()?;
    let raw: Vec<serde_json::Value> = serde_json::from_str(&contents).ok()?;
    let total = raw.len();
    let entries: Vec<ComponentIndexEntry> = raw
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect();
    if entries.len() < total {
        tracing::warn!(
            "{} of {total} component index entries are malformed and were skipped; \
             re-run `api-rs build-library` to rebuild the index",
            total - entries.len()
        );
    }
    Some(entries)
}

/// List components from the index, with optional filtering.
pub async fn list_components(
    State(state): State<AppState>,
    Query(params): Query<ComponentListQuery>,
) -> impl IntoResponse {
    let index_path = state.paths.root.join("components/index.json");
    let Some(index) = read_index(&index_path) else {
        return (
            StatusCode::OK,
            Json(ComponentListResponse {
                components: vec![],
                total: 0,
                category: params.category.clone(),
            }),
        )
            .into_response();
    };

    let mut results: Vec<ComponentIndexEntry> = index;
    results.retain(|c| !c.hidden);

    // Filter by category
    if let Some(ref cat) = params.category {
        let cat_lower = cat.to_lowercase();
        results.retain(|c| c.category.to_lowercase() == cat_lower);
    }

    // Full-text search
    if let Some(ref q) = params.q {
        let q_lower = q.to_lowercase();
        results.retain(|c| {
            c.id.to_lowercase().contains(&q_lower)
                || c.name.to_lowercase().contains(&q_lower)
                || c.tags.iter().any(|t| t.to_lowercase().contains(&q_lower))
                || c.manufacturer
                    .as_ref()
                    .map(|m| m.to_lowercase().contains(&q_lower))
                    .unwrap_or(false)
                || c.mpn
                    .as_ref()
                    .map(|m| m.to_lowercase().contains(&q_lower))
                    .unwrap_or(false)
        });
    }

    let total = results.len();
    let offset = params.offset.unwrap_or(0);
    let limit = params.limit.unwrap_or(100);

    results = results.into_iter().skip(offset).take(limit).collect();

    (
        StatusCode::OK,
        Json(ComponentListResponse {
            components: results,
            total,
            category: params.category.clone(),
        }),
    )
        .into_response()
}

/// Get a single component with full geometry.
pub async fn get_component(
    State(state): State<AppState>,
    Path(component_id): Path<String>,
) -> impl IntoResponse {
    // Sanitize: only allow safe characters in component ID
    if component_id.contains("..") || component_id.contains('/') || component_id.contains('\\') {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "invalid component id".to_string(),
            }),
        )
            .into_response();
    }

    let comp_path = state
        .paths
        .root
        .join("components")
        .join(format!("{}.json", component_id));

    match fs::read_to_string(&comp_path) {
        Ok(contents) => {
            let value: serde_json::Value =
                serde_json::from_str(&contents).unwrap_or(serde_json::Value::Null);
            (StatusCode::OK, Json(value)).into_response()
        }
        Err(_) => (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("component not found: {}", component_id),
            }),
        )
            .into_response(),
    }
}

/// Get component categories with counts.
pub async fn get_component_categories(State(state): State<AppState>) -> impl IntoResponse {
    let index_path = state.paths.root.join("components/index.json");
    let Some(index) = read_index(&index_path) else {
        return (StatusCode::OK, Json(serde_json::json!({"categories": []}))).into_response();
    };

    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for entry in index.iter().filter(|entry| !entry.hidden) {
        *counts.entry(entry.category.clone()).or_default() += 1;
    }

    let mut categories: Vec<serde_json::Value> = counts
        .into_iter()
        .map(|(name, count)| {
            serde_json::json!({
                "name": name,
                "count": count,
            })
        })
        .collect();
    categories.sort_by(|a, b| b["count"].as_u64().cmp(&a["count"].as_u64()));

    (
        StatusCode::OK,
        Json(serde_json::json!({"categories": categories})),
    )
        .into_response()
}

// ── Footprints ──────────────────────────────────────────────────────
//
// Served from the component library, not from a KiCad install. `build-library`
// resolved this geometry offline; the server has held it since startup.

#[derive(Debug, Deserialize)]
pub struct FootprintListQuery {
    #[serde(default)]
    #[serde(alias = "q")]
    query: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    offset: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct FootprintGeometryQuery {
    /// Footprint ref in "Library:Name" form, e.g. "Resistor_SMD:R_0603_1608Metric".
    #[serde(rename = "ref")]
    footprint_ref: String,
    #[serde(default)]
    official_model_only: bool,
}

/// Footprint refs the library knows, filtered by substring.
///
/// Reads the component library, not a KiCad install: `build-library` resolved
/// these offline and the server has held the geometry since startup.
pub async fn list_footprints(
    State(state): State<AppState>,
    Query(params): Query<FootprintListQuery>,
) -> impl IntoResponse {
    // Keep the historical 5,000-result ceiling when callers do not request a
    // smaller page, while allowing MCP search callers to choose their result
    // size explicitly.
    let limit = params.limit.unwrap_or(5000).min(50_000);
    let geometry = state.footprint_geometry.read().await;
    let results = filter_footprint_refs(
        &geometry, params.query.as_deref().unwrap_or(""), limit, params.offset.unwrap_or(0),
    );
    Json(results).into_response()
}

fn filter_footprint_refs(
    geometry: &std::collections::BTreeMap<String, serde_json::Value>,
    query: &str,
    limit: usize,
    offset: usize,
) -> Vec<String> {
    let query = query.to_lowercase();
    geometry
        .keys()
        .filter(|name| query.is_empty() || name.to_lowercase().contains(&query))
        .skip(offset)
        .take(limit)
        .cloned()
        .collect()
}

/// The pads, body and silkscreen of one footprint, as the library stores them
/// (canvas units). Same answer the router, the DRC and the Gerber export work
/// from, so the editor cannot draw a different footprint than they check.
pub async fn get_footprint_geometry(
    State(state): State<AppState>,
    Query(params): Query<FootprintGeometryQuery>,
) -> impl IntoResponse {
    let footprint_ref = params.footprint_ref.trim();
    let geometry = state.footprint_geometry.read().await;
    match geometry.get(footprint_ref) {
        Some(value) if params.official_model_only => {
            Json(crate::design_routes::official_3d::reference(footprint_ref, value)).into_response()
        }
        Some(value) => (StatusCode::OK, Json(value.clone())).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": format!("footprint not in the component library: {footprint_ref}")
            })),
        )
            .into_response(),
    }
}


// ── Writing parts ───────────────────────────────────────────────────
//
// Adding a part meant hand-writing `components/<id>.json` and re-running the
// generator to rebuild the index. These endpoints do both, and refuse the
// shapes that caused trouble before: a part with no pins (12,982 of those were
// just cleared out of the catalogue) and a footprint the library does not have
// (a board cannot place what it has no geometry for).

/// A part as a client submits it. The stored file's shape is derived from this
/// rather than accepted verbatim, so a caller cannot write a field the rest of
/// the system does not expect.
#[derive(Debug, Deserialize)]
pub struct ComponentWriteRequest {
    /// Slug identity, e.g. "acme_sensor_x1". This becomes the part's
    /// `symbol_ref`. Ignored on PUT, which takes it from the path.
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub manufacturer: Option<String>,
    #[serde(default)]
    pub mpn: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// The footprint this part defaults to, as "Library:Name". Must be one the
    /// footprint library has; empty means "not decided yet", which the schematic
    /// allows and the board reports as missing.
    #[serde(default)]
    pub footprint_ref: Option<String>,
    #[serde(default)]
    pub provenance: PartProvenance,
    pub symbol: ComponentSymbolRequest,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ComponentSymbolRequest {
    /// Reference designator prefix: "R", "C", "U", ... or "#PWR" for a power
    /// port, which is what makes a part one.
    pub designator_prefix: String,
    /// The name the symbol carries in its own library ("VM", "+3V3"). For a
    /// power port this is the rail it drives, and it is required: the id is a
    /// slug and cannot stand in for it, since "+3V3" slugs to "3v3".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// "Library:Name" this symbol was taken from, when it was taken from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub pins: Vec<serde_json::Value>,
    #[serde(default)]
    pub primitives: Vec<serde_json::Value>,
    #[serde(default)]
    pub units: Vec<serde_json::Value>,
}

/// A part whose designator prefix starts with '#' — "#PWR", "#FLG" — is not a
/// physical part. It is a rail glyph: one pin, no footprint, connected by the
/// name it carries rather than by wires.
fn is_virtual_part(designator_prefix: &str) -> bool {
    designator_prefix.trim().starts_with('#')
}

/// The rail a power port drives, from whichever field the caller filled in.
fn rail_name(symbol: &ComponentSymbolRequest) -> Option<String> {
    let named = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty() && *value != "~")
            .map(str::to_string)
    };
    named(symbol.name.as_deref())
        .or_else(|| {
            symbol
                .source
                .as_deref()
                .and_then(|source| source.split_once(':'))
                .and_then(|(_, name)| named(Some(name)))
        })
        .or_else(|| named(symbol.pins.first().and_then(|pin| pin["name"].as_str())))
}

/// Give a power port the shape its rail implies: the supply arrow, or the
/// ground triangle for a ground.
///
/// A caller that supplies its own primitives keeps them. A caller that does
/// not would otherwise get a port with no glyph at all, and the one pin it has
/// is at the origin pointing into a shape that is not there — so the pin is
/// placed to match the glyph rather than left wherever it was sent.
fn power_port_symbol(symbol: &mut ComponentSymbolRequest, rail: &str) {
    let ground = crate::sheet::arrange::is_ground_rail(rail);

    if symbol.primitives.is_empty() {
        symbol.primitives = if ground {
            vec![serde_json::json!({
                "kind": "polyline",
                "points": [[0.0, 0.0], [0.0, -1.27], [1.27, -1.27],
                           [0.0, -2.54], [-1.27, -1.27], [0.0, -1.27]],
            })]
        } else {
            vec![
                serde_json::json!({"kind": "polyline", "points": [[-0.762, 1.27], [0.0, 2.54]]}),
                serde_json::json!({"kind": "polyline", "points": [[0.0, 2.54], [0.762, 1.27]]}),
                serde_json::json!({"kind": "polyline", "points": [[0.0, 0.0], [0.0, 2.54]]}),
            ]
        };

        let number = symbol.pins[0]["number"].as_str().unwrap_or("1").to_string();
        symbol.pins = vec![serde_json::json!({
            "number": number,
            "name": rail,
            "type": "power_in",
            "x": 0.0,
            "y": 0.0,
            "angle": if ground { 270.0 } else { 90.0 },
            "length": 0.0,
        })];
    }

    if symbol.name.is_none() {
        symbol.name = Some(rail.to_string());
    }
}

fn invalid(reason: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, reason)
}

/// The schema's identity rule: lower-case slug, so it is safe as a file name
/// and stable as a `symbol_ref`.
pub(crate) fn valid_component_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 180
        && !matches!(id, "index" | "manifest")
        && id
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// Build the stored component from a request, or say what is wrong with it.
async fn component_from_request(
    state: &AppState,
    id: &str,
    request: ComponentWriteRequest,
) -> Result<serde_json::Value, ApiError> {
    if !valid_component_id(id) {
        return Err(invalid(format!(
            "component id must be a lower-case slug ([a-z0-9][a-z0-9_-]*), got {id:?}"
        )));
    }
    if request.name.trim().is_empty() {
        return Err(invalid("name must not be empty"));
    }
    if request.symbol.designator_prefix.trim().is_empty() {
        return Err(invalid("symbol.designator_prefix must not be empty"));
    }

    // A part with no pins cannot be wired, so it is not a part. The catalogue
    // was full of these; nothing should be able to put one back.
    let unit_pins: usize = request
        .symbol
        .units
        .iter()
        .filter_map(|unit| unit["pins"].as_array().map(Vec::len))
        .sum();
    if request.symbol.pins.is_empty() && unit_pins == 0 {
        return Err(invalid(
            "symbol must have pins: a part with nothing to wire cannot be placed on a schematic",
        ));
    }

    let mut symbol = request.symbol;
    if is_virtual_part(&symbol.designator_prefix) {
        // A power port connects by name, so an unnamed one connects to nothing
        // a reader can follow — and every part of the system that has to guess
        // guesses differently.
        let Some(rail) = rail_name(&symbol) else {
            return Err(invalid(
                "a power port needs the rail it drives: set symbol.name (\"VM\", \"+3V3\"). \
                 The id is a slug and cannot stand in for it — \"+3V3\" slugs to \"3v3\".",
            ));
        };
        if symbol.pins.len() != 1 {
            return Err(invalid(format!(
                "a power port has exactly one pin, got {}. It is a rail glyph, not a part.",
                symbol.pins.len()
            )));
        }
        power_port_symbol(&mut symbol, &rail);
    }

    let footprint_ref = request.footprint_ref.unwrap_or_default().trim().to_string();
    if !footprint_ref.is_empty() {
        if is_virtual_part(&symbol.designator_prefix) {
            return Err(invalid(
                "a power port has no footprint: it is a rail glyph on the schematic, and \
                 giving it one puts a part on the board that is not there",
            ));
        }
        let known = state
            .footprint_geometry
            .read()
            .await
            .contains_key(&footprint_ref);
        if !known {
            return Err(invalid(format!(
                "footprint not in the library: {footprint_ref}. Search /api/v1/footprints, \
                 or leave footprint_ref out and assign one later."
            )));
        }
    }

    Ok(serde_json::json!({
        "$schema": "component-v1.schema.json",
        "id": id,
        "version": 1,
        "name": request.name,
        "description": request.description.unwrap_or_default(),
        "category": request.category.unwrap_or_else(|| "other".to_string()),
        "tags": request.tags,
        "manufacturer": request.manufacturer,
        "mpn": request.mpn,
        "provenance": request.provenance,
        "symbol": symbol,
        "footprint": { "name": footprint_ref },
        "updated_at": now_stamp(),
    }))
}

fn now_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("epoch-{secs}")
}

fn component_path(state: &AppState, id: &str) -> std::path::PathBuf {
    state
        .paths
        .root
        .join("components")
        .join(format!("{id}.json"))
}

/// Write the part and put it in the index.
///
/// The index is what `/api/v1/components` searches, so a part written without
/// it is invisible — the failure mode the first symbol import hit.
pub(crate) async fn store_component(
    state: &AppState,
    id: &str,
    component: &serde_json::Value,
) -> Result<(), ApiError> {
    store_component_with_mode(state, id, component, false)
        .await
        .map(|_| ())
}

pub(crate) async fn store_component_with_mode(
    state: &AppState,
    id: &str,
    component: &serde_json::Value,
    create_only: bool,
) -> Result<serde_json::Value, ApiError> {
    let _guard = state.library_write.lock().await;
    store_component_locked(state, id, component, create_only)
}

pub(crate) fn store_component_locked(
    state: &AppState,
    id: &str,
    component: &serde_json::Value,
    create_only: bool,
) -> Result<serde_json::Value, ApiError> {
    if !valid_component_id(id) {
        return Err(invalid("invalid or reserved component id"));
    }
    let components_dir = state.paths.root.join("components");
    fs::create_dir_all(&components_dir).map_err(|e| server_error(e.to_string()))?;
    let path = component_path(state, id);
    let component = super::shared_library::prepare(state, &path, component, create_only)?;
    let serialized =
        serde_json::to_vec_pretty(&component).map_err(|e| server_error(e.to_string()))?;
    atomic_write(&path, &serialized).map_err(|e| server_error(e.to_string()))?;
    rewrite_index(&components_dir)?;
    Ok(component)
}

fn server_error(message: String) -> ApiError {
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, message)
}

/// Replace a library record without exposing a partially-written JSON file.
/// The caller serializes library writes, while the unique temporary name also
/// keeps cleanup safe if a previous process crashed before its rename.
pub(crate) fn atomic_write(path: &FsPath, bytes: &[u8]) -> std::io::Result<()> {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("record");
    let temporary = path.with_file_name(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Rebuild `index.json` from the component files on disk.
// The error *is* the HTTP response — the natural currency of a handler — so it
// is returned rather than boxed, which would add an allocation and a layer of
// unwrapping at every call site to satisfy a size lint.
#[allow(clippy::result_large_err)]
pub(crate) fn rewrite_index(components_dir: &std::path::Path) -> Result<(), ApiError> {
    let Ok(entries) = fs::read_dir(components_dir) else {
        return Err(server_error("cannot read component library".to_string()));
    };
    let mut index = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if matches!(
            path.file_stem().and_then(|s| s.to_str()),
            Some("index") | Some("manifest")
        ) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(component) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let symbol = &component["symbol"];
        let pin_count = symbol["pins"]
            .as_array()
            .map(Vec::len)
            .filter(|n| *n > 0)
            .or_else(|| {
                symbol["units"]
                    .as_array()
                    .and_then(|units| units.first())
                    .and_then(|unit| unit["pins"].as_array())
                    .map(Vec::len)
            })
            .unwrap_or(0);
        let mut entry = serde_json::json!({
            "id": component["id"],
            "name": component["name"],
            "category": component["category"].as_str().unwrap_or("other"),
            "tags": component["tags"].as_array().cloned().unwrap_or_default(),
            "manufacturer": component["manufacturer"],
            "mpn": component["mpn"],
            "pin_count": pin_count,
            "designator_prefix": symbol["designator_prefix"].as_str().unwrap_or(""),
            "footprint": component["footprint"]["name"].as_str().unwrap_or(""),
            "version": component["version"].as_u64().unwrap_or(1),
            "updated_at": component["updated_at"].as_str().unwrap_or(""),
            "sharing": component.get("sharing"),
        });
        // Still indexed, so it resolves by id; listing and search leave it out.
        if component.get("hidden_from_search").is_some() {
            entry["hidden"] = serde_json::json!(true);
        }
        index.push(entry);
    }
    let serialized = serde_json::to_string_pretty(&index)
        .map_err(|error| server_error(format!("index serialize failed: {error}")))?;
    atomic_write(&components_dir.join("index.json"), serialized.as_bytes())
        .map_err(|error| server_error(format!("index write failed: {error}")))
}

/// Add a part to the library. Fails if the id is taken — use PUT to replace.
pub async fn create_component(
    State(state): State<AppState>,
    Json(request): Json<ComponentWriteRequest>,
) -> impl IntoResponse {
    let Some(id) = request.id.clone().map(|id| id.trim().to_string()) else {
        return invalid("id is required").into_response();
    };
    if !valid_component_id(&id) {
        return invalid("invalid or reserved component id").into_response();
    }
    if component_path(&state, &id).exists() {
        return (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: format!("component already exists: {id}. Use PUT to replace it."),
            }),
        )
            .into_response();
    }
    let component = match component_from_request(&state, &id, request).await {
        Ok(value) => value,
        Err(response) => return response.into_response(),
    };
    match store_component_with_mode(&state, &id, &component, true).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(error) => error.into_response(),
    }
}

/// Create or replace a part.
pub async fn put_component(
    State(state): State<AppState>,
    Path(component_id): Path<String>,
    Json(request): Json<ComponentWriteRequest>,
) -> impl IntoResponse {
    let component = match component_from_request(&state, &component_id, request).await {
        Ok(value) => value,
        Err(response) => return response.into_response(),
    };
    match store_component_with_mode(&state, &component_id, &component, false).await {
        Ok(record) => (StatusCode::OK, Json(record)).into_response(),
        Err(error) => error.into_response(),
    }
}

/// Update review evidence without requiring a caller to re-submit the symbol.
pub async fn put_component_provenance(
    State(state): State<AppState>,
    Path(component_id): Path<String>,
    Json(provenance): Json<PartProvenance>,
) -> impl IntoResponse {
    if !valid_component_id(&component_id) {
        return invalid("invalid component id").into_response();
    }
    let path = component_path(&state, &component_id);
    let Ok(text) = fs::read_to_string(&path) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("component not found: {component_id}"),
            }),
        )
            .into_response();
    };
    let Ok(mut component) = serde_json::from_str::<serde_json::Value>(&text) else {
        return server_error("component record is invalid JSON".to_string()).into_response();
    };
    let mut provenance = provenance;
    if provenance.evidence.is_empty() {
        provenance.evidence =
            serde_json::from_value(component["provenance"]["evidence"].clone()).unwrap_or_default();
    }
    component["provenance"] = serde_json::to_value(&provenance).unwrap_or_default();
    component["updated_at"] = serde_json::json!(now_stamp());
    match store_component_with_mode(&state, &component_id, &component, false).await {
        Ok(record) => (StatusCode::OK, Json(record)).into_response(),
        Err(error) => error.into_response(),
    }
}

/// Remove a part from the library.
///
/// Says nothing about designs already using it: a project keeps its own copy of
/// what it placed, and its `symbol_ref` will simply stop resolving, which the
/// sheet reports as an unresolved symbol rather than silently redrawing.
pub async fn delete_component(
    State(state): State<AppState>,
    Path(component_id): Path<String>,
) -> impl IntoResponse {
    if !valid_component_id(&component_id) {
        return invalid("invalid component id").into_response();
    }
    let path = component_path(&state, &component_id);
    if !path.exists() {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("component not found: {component_id}"),
            }),
        )
            .into_response();
    }

    let components_dir = state.paths.root.join("components");
    let _guard = state.library_write.lock().await;
    if let Err(error) = fs::remove_file(&path) {
        return server_error(format!("delete failed: {error}")).into_response();
    }
    if let Err(response) = rewrite_index(&components_dir) {
        return response.into_response();
    }
    StatusCode::NO_CONTENT.into_response()
}

// ── Writing footprints ──────────────────────────────────────────────
//
// Unlike parts, footprint geometry is held in memory: it is read once at
// startup because the router, the DRC and the Gerber export ask for it
// constantly. So a write has to update the maps as well as the file, or the new
// footprint exists on disk and resolves to nothing until the next restart.

/// A footprint as a client submits it, in canvas units (10 units = 1 mm) with
/// pad positions as the top-left corner — the same convention `build-library`
/// writes and `footprint_model_to_resolved` reads.
#[derive(Debug, Deserialize)]
pub struct FootprintWriteRequest {
    /// "Library:Name". The identity a part's `footprint_ref` matches on.
    /// Ignored on PUT, which takes it from the path.
    pub r#ref: Option<String>,
    pub width: f64,
    pub height: f64,
    /// Where the source origin sits inside the geometry box; the 3D viewer
    /// lines a model up with it. Defaults to the centre.
    #[serde(default)]
    pub origin: Option<[f64; 2]>,
    pub body: FootprintBodyRequest,
    pub pads: Vec<serde_json::Value>,
    #[serde(default)]
    pub silk: Vec<serde_json::Value>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct FootprintBodyRequest {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub(crate) fn footprint_file_slug(footprint_ref: &str) -> String {
    let mut out = String::new();
    let mut last_underscore = true;
    for ch in footprint_ref.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_underscore = false;
        } else if !last_underscore {
            out.push('_');
            last_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

/// Build the stored footprint from a request, or say what is wrong with it.
// See `rewrite_index`: the error is the response, and boxing it would only add
// noise to satisfy a size lint.
#[allow(clippy::result_large_err)]
fn footprint_from_request(
    footprint_ref: &str,
    request: FootprintWriteRequest,
) -> Result<serde_json::Value, ApiError> {
    let footprint_ref = footprint_ref.trim();
    match footprint_ref.split_once(':') {
        Some((library, name)) if !library.is_empty() && !name.is_empty() => {}
        _ => {
            return Err(invalid(format!(
                "ref must be \"Library:Name\", got {footprint_ref:?}"
            )))
        }
    }
    if request.width <= 0.0 || request.height <= 0.0 {
        return Err(invalid("width and height must be positive (canvas units)"));
    }
    // No pads means no copper: nothing to route to and nothing to check.
    if request.pads.is_empty() {
        return Err(invalid(
            "pads must not be empty: a footprint with no copper cannot be placed",
        ));
    }
    for (index, pad) in request.pads.iter().enumerate() {
        // KiCad and stored projects use an empty number for mechanical NPTHs.
        // Keep that representation without accepting an unnumbered copper pad.
        let unnamed_npth = pad["pin"].as_str() == Some("")
            && pad["plated_through"].as_bool() == Some(false)
            && matches!(pad["hole_shape"].as_str(), Some("circle" | "oval"))
            && ["hole_width", "hole_height"].iter().all(|field| {
                pad[field]
                    .as_f64()
                    .is_some_and(|n| n.is_finite() && n > 0.0)
            });
        if pad["pin"].as_str().unwrap_or("").trim().is_empty() && !unnamed_npth {
            return Err(invalid(format!(
                "pads[{index}].pin must name the pad, e.g. \"1\" — it is what a schematic \
                 pin number matches on"
            )));
        }
        for field in ["x", "y", "width", "height"] {
            if !pad[field].is_number() {
                return Err(invalid(format!("pads[{index}].{field} must be a number")));
            }
        }
        if pad["width"].as_f64().unwrap_or(0.0) <= 0.0
            || pad["height"].as_f64().unwrap_or(0.0) <= 0.0
        {
            return Err(invalid(format!(
                "pads[{index}] must have a positive width and height"
            )));
        }
    }

    let origin = request
        .origin
        .unwrap_or([request.width / 2.0, request.height / 2.0]);

    Ok(serde_json::json!({
        "ref": footprint_ref,
        "name": footprint_ref,
        // Written by us, never taken from the request: the units are what the
        // geometry means, and a client getting them wrong is how every pad
        // ended up stacked on the origin before.
        "units": "canvas",
        "width": request.width,
        "height": request.height,
        "origin": origin,
        "body": request.body,
        "pads": request.pads,
        "silk": request.silk,
    }))
}

/// Write the footprint, refresh the in-memory geometry, rebuild the index.
pub(crate) async fn store_footprint(
    state: &AppState,
    footprint_ref: &str,
    footprint: &serde_json::Value,
) -> Result<(), ApiError> {
    store_footprint_with_mode(state, footprint_ref, footprint, false)
        .await
        .map(|_| ())
}

pub(crate) async fn store_footprint_with_mode(
    state: &AppState,
    footprint_ref: &str,
    footprint: &serde_json::Value,
    create_only: bool,
) -> Result<serde_json::Value, ApiError> {
    let slug = footprint_file_slug(footprint_ref);
    if slug.is_empty() || slug.len() > 180 || matches!(slug.as_str(), "index" | "manifest") {
        return Err(invalid("invalid or reserved footprint ref"));
    }
    let footprints_dir = state.paths.root.join("footprints");
    fs::create_dir_all(&footprints_dir).map_err(|e| server_error(e.to_string()))?;
    let _guard = state.library_write.lock().await;
    // A catalog entry can originate outside the writable files. Never replace it
    // through POST, or claim a bundled footprint as a new contribution.
    if create_only
        && state
            .footprint_geometry
            .read()
            .await
            .contains_key(footprint_ref)
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "Footprint already exists",
        ));
    }
    let path = footprints_dir.join(format!("{slug}.json"));
    if !path.exists()
        && state
            .footprint_geometry
            .read()
            .await
            .contains_key(footprint_ref)
        && !crate::auth::is_administrator(state)
    {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Bundled footprints can only be updated by an administrator",
        ));
    }
    let footprint = super::shared_library::prepare(state, &path, footprint, create_only)?;
    let serialized =
        serde_json::to_vec_pretty(&footprint).map_err(|e| server_error(e.to_string()))?;
    atomic_write(&path, &serialized).map_err(|e| server_error(e.to_string()))?;
    refresh_footprint_in_memory(state, footprint_ref, Some(&footprint)).await;
    let pad_count = footprint["pads"].as_array().map(Vec::len).unwrap_or(0);
    update_footprint_index(&footprints_dir, footprint_ref, Some(pad_count))?;
    Ok(footprint)
}

/// Put one footprint into (or take it out of) the in-memory geometry.
pub(crate) async fn refresh_footprint_in_memory(
    state: &AppState,
    footprint_ref: &str,
    footprint: Option<&serde_json::Value>,
) {
    let mut geometry = state.footprint_geometry.write().await;
    let mut library = state.footprints.write().await;
    match footprint {
        Some(value) => {
            geometry.insert(footprint_ref.to_string(), value.clone());
            if let Some(entry) = crate::ComponentFootprint::from_record(footprint_ref, value) {
                library.insert(footprint_ref.to_string(), entry);
            }
        }
        None => {
            geometry.remove(footprint_ref);
            library.remove(footprint_ref);
        }
    }
}

#[allow(clippy::result_large_err)]
/// Put one footprint's row into the index (or take it out, with `None`).
///
/// Saving used to rebuild the index by reading every footprint file — about
/// 15 000 of them, roughly 0.7 s per save, which made each edit in the
/// footprint editor visibly lag. Only when the index is missing or unreadable
/// is it rebuilt from the files.
fn update_footprint_index(
    footprints_dir: &std::path::Path,
    footprint_ref: &str,
    pad_count: Option<usize>,
) -> Result<(), ApiError> {
    let index_path = footprints_dir.join("index.json");
    let Some(mut index) = fs::read_to_string(&index_path)
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<serde_json::Value>>(&text).ok())
    else {
        return rewrite_footprint_index(footprints_dir);
    };
    let position = index
        .iter()
        .position(|entry| entry["ref"].as_str() == Some(footprint_ref));
    match (position, pad_count) {
        (Some(at), Some(pads)) => {
            index[at] = serde_json::json!({ "ref": footprint_ref, "pad_count": pads })
        }
        (None, Some(pads)) => {
            index.push(serde_json::json!({ "ref": footprint_ref, "pad_count": pads }))
        }
        (Some(at), None) => {
            index.remove(at);
        }
        (None, None) => return Ok(()),
    }
    let serialized = serde_json::to_string_pretty(&index)
        .map_err(|error| server_error(format!("index serialize failed: {error}")))?;
    atomic_write(&index_path, serialized.as_bytes())
        .map_err(|error| server_error(format!("index write failed: {error}")))
}

pub(crate) fn rewrite_footprint_index(footprints_dir: &std::path::Path) -> Result<(), ApiError> {
    let Ok(entries) = fs::read_dir(footprints_dir) else {
        return Err(server_error("cannot read footprint library".to_string()));
    };
    let mut index = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if path.file_stem().and_then(|s| s.to_str()) == Some("index") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(record) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let Some(footprint_ref) = record["ref"].as_str() else {
            continue;
        };
        index.push(serde_json::json!({
            "ref": footprint_ref,
            "pad_count": record["pads"].as_array().map(Vec::len).unwrap_or(0),
        }));
    }
    let serialized = serde_json::to_string_pretty(&index)
        .map_err(|error| server_error(format!("index serialize failed: {error}")))?;
    atomic_write(&footprints_dir.join("index.json"), serialized.as_bytes())
        .map_err(|error| server_error(format!("index write failed: {error}")))
}

/// Add a footprint. Fails if the ref is taken — use PUT to replace.
pub async fn create_footprint(
    State(state): State<AppState>,
    Json(request): Json<FootprintWriteRequest>,
) -> impl IntoResponse {
    let Some(footprint_ref) = request.r#ref.clone().map(|r| r.trim().to_string()) else {
        return invalid("ref is required").into_response();
    };
    if state
        .footprint_geometry
        .read()
        .await
        .contains_key(&footprint_ref)
    {
        return (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: format!("footprint already exists: {footprint_ref}. Use PUT to replace it."),
            }),
        )
            .into_response();
    }
    let footprint = match footprint_from_request(&footprint_ref, request) {
        Ok(value) => value,
        Err(response) => return response.into_response(),
    };
    match store_footprint_with_mode(&state, &footprint_ref, &footprint, true).await {
        Ok(record) => (StatusCode::CREATED, Json(record)).into_response(),
        Err(error) => error.into_response(),
    }
}

/// Create or replace a footprint. The ref is the URL-encoded "Library:Name".
pub async fn put_footprint(
    State(state): State<AppState>,
    Path(footprint_ref): Path<String>,
    Json(request): Json<FootprintWriteRequest>,
) -> impl IntoResponse {
    let footprint = match footprint_from_request(&footprint_ref, request) {
        Ok(value) => value,
        Err(response) => return response.into_response(),
    };
    match store_footprint_with_mode(&state, &footprint_ref, &footprint, false).await {
        Ok(record) => (StatusCode::OK, Json(record)).into_response(),
        Err(error) => error.into_response(),
    }
}

/// Remove a footprint.
///
/// Parts naming it keep the name and lose their geometry, which the board
/// reports as a part it cannot place — the honest outcome, and the reason the
/// response says how many parts that is.
pub async fn delete_footprint(
    State(state): State<AppState>,
    Path(footprint_ref): Path<String>,
) -> impl IntoResponse {
    let footprints_dir = state.paths.root.join("footprints");
    let path = footprints_dir.join(format!("{}.json", footprint_file_slug(&footprint_ref)));
    if !path.exists() {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("footprint not found: {footprint_ref}"),
            }),
        )
            .into_response();
    }

    let orphaned = read_index(&state.paths.root.join("components/index.json"))
        .map(|index| {
            index
                .iter()
                .filter(|entry| entry.footprint == footprint_ref)
                .count()
        })
        .unwrap_or(0);

    {
        let _guard = state.library_write.lock().await;
        if let Err(error) = fs::remove_file(&path) {
            return server_error(format!("delete failed: {error}")).into_response();
        }
        if let Err(response) = update_footprint_index(&footprints_dir, &footprint_ref, None) {
            return response.into_response();
        }
    }
    refresh_footprint_in_memory(&state, &footprint_ref, None).await;

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "deleted": footprint_ref,
            "parts_left_without_geometry": orphaned,
        })),
    )
        .into_response()
}
