//! Structured primary-source evidence for a critical part.
//!
//! A pin table, a package outline and a land pattern are three different
//! documents, and finding one does not establish the others: a manufacturer
//! page that maps an MPN to a package code proves the package's identity, not
//! its land pattern. Each piece of evidence is recorded on its own, with where
//! it came from (URL, revision, page, retrieval date, document hash), who
//! reviewed it and what it covers. A land pattern additionally says whether it
//! is the manufacturer's own recommendation, derived from the manufacturer's
//! formula (inputs, formula, units, and whether tolerances were evaluated), or
//! only compared against an existing library footprint.
//!
//! Land-pattern and package-drawing evidence is pinned to the footprint
//! geometry it was reviewed against. Change the footprint and that evidence no
//! longer counts — the review must be redone, not carried over.
use crate::auth::State;
use crate::AppState;
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::IssueRequirement;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) const KINDS: [&str; 4] = [
    "pin_table",
    "package_drawing",
    "land_pattern",
    "package_identity",
];
pub(crate) const LAND_SOURCES: [&str; 3] = [
    "manufacturer_recommended",
    "derived_from_manufacturer_formula",
    "compared_with_library",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartEvidence {
    pub id: String,
    /// "pin_table" | "package_drawing" | "land_pattern" | "package_identity".
    pub kind: String,
    pub url: String,
    pub document_revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    pub retrieved_at: String,
    /// Hash of the document as retrieved, so a silently revised PDF shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    /// What this document was checked for, in words.
    pub scope: String,
    /// "manual" (a person read the document) or "automatic" (extracted by a
    /// tool and not yet confirmed). Automatic evidence never verifies anything.
    #[serde(default = "manual")]
    pub extraction: String,
    /// For land_pattern evidence: where the land dimensions come from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub land_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derivation: Option<LandDerivation>,
    /// Footprint geometry the evidence was reviewed against; set by the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_fingerprint: Option<String>,
}

fn manual() -> String {
    "manual".to_string()
}

/// How a land pattern was derived from the manufacturer's dimensions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LandDerivation {
    /// Named inputs with units, e.g. {"Lp": "0.60 mm", "b": "0.22 mm"}.
    pub inputs: BTreeMap<String, String>,
    pub formula: String,
    pub units: String,
    /// The nominal lands are computed. Whether the result also holds across
    /// the package tolerances is a separate claim.
    #[serde(default)]
    pub tolerance_evaluated: bool,
    /// Conditions not yet evaluated (e.g. "max lead length", "solder fillet at LMC").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unevaluated_conditions: Vec<String>,
}

/// Fingerprint of a part record's footprint geometry. Any change to pads,
/// body or outline yields a different value.
pub(crate) fn footprint_fingerprint(record: &Value) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(&record["footprint"])
        .unwrap_or_default()
        .hash(&mut hasher);
    format!("fp-{:016x}", hasher.finish())
}

fn pinned_to_footprint(kind: &str) -> bool {
    matches!(kind, "land_pattern" | "package_drawing")
}

pub(crate) fn validate(evidence: &PartEvidence) -> Result<(), String> {
    let blank = |value: &str| value.trim().is_empty();
    if blank(&evidence.id) || !KINDS.contains(&evidence.kind.as_str()) {
        return Err(format!("evidence needs an id and a kind in {KINDS:?}"));
    }
    if blank(&evidence.url)
        || blank(&evidence.document_revision)
        || blank(&evidence.retrieved_at)
        || blank(&evidence.scope)
    {
        return Err("evidence needs url, document_revision, retrieved_at and scope".into());
    }
    if !matches!(evidence.extraction.as_str(), "manual" | "automatic") {
        return Err("extraction must be manual or automatic".into());
    }
    if evidence.extraction == "manual" && evidence.reviewer.as_deref().is_none_or(blank) {
        return Err("manual evidence names its reviewer".into());
    }
    if evidence.kind == "land_pattern" {
        match evidence.land_source.as_deref() {
            Some(source) if LAND_SOURCES.contains(&source) => {}
            _ => {
                return Err(format!(
                    "land_pattern evidence needs land_source in {LAND_SOURCES:?}"
                ))
            }
        }
        if evidence.land_source.as_deref() == Some("derived_from_manufacturer_formula") {
            let Some(derivation) = &evidence.derivation else {
                return Err("a derived land pattern records its derivation".into());
            };
            if derivation.inputs.is_empty()
                || blank(&derivation.formula)
                || blank(&derivation.units)
            {
                return Err("derivation needs inputs, formula and units".into());
            }
        }
    } else if evidence.land_source.is_some() || evidence.derivation.is_some() {
        return Err("land_source and derivation belong to land_pattern evidence only".into());
    }
    Ok(())
}

/// What one piece of evidence currently establishes.
#[derive(Debug, Serialize)]
struct EvidenceState {
    id: String,
    kind: String,
    /// Counts toward verification right now.
    counts: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    why_not: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tolerance: Option<Value>,
}

fn state_of(evidence: &PartEvidence, fingerprint: &str) -> EvidenceState {
    let mut why_not = Vec::new();
    if evidence.extraction != "manual" {
        why_not.push("automatically extracted; a reviewer has not confirmed it".to_string());
    }
    if pinned_to_footprint(&evidence.kind)
        && evidence.footprint_fingerprint.as_deref() != Some(fingerprint)
    {
        why_not.push("reviewed against a different footprint geometry".to_string());
    }
    EvidenceState {
        id: evidence.id.clone(),
        kind: evidence.kind.clone(),
        counts: why_not.is_empty(),
        why_not,
        tolerance: evidence.derivation.as_ref().map(|derivation| {
            json!({
                "nominal_derived": true,
                "tolerance_evaluated": derivation.tolerance_evaluated,
                "unevaluated_conditions": derivation.unevaluated_conditions,
            })
        }),
    }
}

/// Requirements structured evidence still leaves unmet for the verification
/// the provenance claims. None when the part has no structured evidence.
pub(crate) fn requirements(
    evidence: &[PartEvidence],
    pin_verified: bool,
    footprint_verified: bool,
    record: &Value,
) -> Option<Vec<IssueRequirement>> {
    if evidence.is_empty() {
        return None;
    }
    let fingerprint = footprint_fingerprint(record);
    let counting: Vec<&PartEvidence> = evidence
        .iter()
        .filter(|item| state_of(item, &fingerprint).counts)
        .collect();
    let has = |kind: &str| counting.iter().any(|item| item.kind == kind);
    let actual = |kind: &str| -> Option<String> {
        let stale = evidence
            .iter()
            .any(|item| item.kind == kind && !state_of(item, &fingerprint).counts);
        stale.then(|| "recorded but not counted (automatic or for another footprint)".to_string())
    };
    let mut unmet = Vec::new();
    let mut need = |kind: &str, required: &str| {
        if !has(kind) {
            unmet.push(IssueRequirement {
                field: format!("{kind}_evidence"),
                actual_value: actual(kind),
                required_value: required.to_string(),
            });
        }
    };
    if pin_verified {
        need("pin_table", "reviewed pin table");
    }
    if footprint_verified {
        need(
            "package_drawing",
            "reviewed package outline for this footprint",
        );
        // A package-code match is identity only; it never stands in for lands.
        need("land_pattern", "reviewed land pattern for this footprint");
    }
    Some(unmet)
}

fn component_record(
    state: &AppState,
    id: &str,
) -> Result<(std::path::PathBuf, Value), super::ApiError> {
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        || id.contains("..")
    {
        return Err(super::ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid component id",
        ));
    }
    let path = state
        .paths
        .root
        .join("components")
        .join(format!("{id}.json"));
    let text = std::fs::read_to_string(&path).map_err(|_| {
        super::ApiError::new(StatusCode::NOT_FOUND, format!("component not found: {id}"))
    })?;
    let record = serde_json::from_str(&text).map_err(|_| {
        super::ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "component record is invalid JSON",
        )
    })?;
    Ok((path, record))
}

fn evidence_of(record: &Value) -> Vec<PartEvidence> {
    serde_json::from_value(record["provenance"]["evidence"].clone()).unwrap_or_default()
}

fn report(record: &Value) -> Value {
    let fingerprint = footprint_fingerprint(record);
    let evidence = evidence_of(record);
    let provenance = &record["provenance"];
    let pin = provenance["pin_verification"] == "verified";
    let footprint = provenance["footprint_verification"] == "verified";
    json!({
        "footprint_fingerprint": fingerprint,
        "pin_verification": provenance["pin_verification"],
        "footprint_verification": provenance["footprint_verification"],
        "evidence": evidence,
        "states": evidence.iter().map(|item| state_of(item, &fingerprint)).collect::<Vec<_>>(),
        "unmet": requirements(&evidence, pin, footprint, record),
        "structured": !evidence.is_empty(),
    })
}

/// GET /api/v1/components/:id/evidence
pub async fn get_part_evidence(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match component_record(&state, &id) {
        Ok((_, record)) => Json(report(&record)).into_response(),
        Err(response) => response.into_response(),
    }
}

/// PUT /api/v1/components/:id/evidence — add or replace one piece by its id.
/// Footprint-bound evidence is pinned to the current footprint geometry here.
pub async fn put_part_evidence(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(mut evidence): Json<PartEvidence>,
) -> Response {
    if let Err(error) = validate(&evidence) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "error": error })),
        )
            .into_response();
    }
    let _guard = state.library_write.lock().await;
    let (_path, mut record) = match component_record(&state, &id) {
        Ok(found) => found,
        Err(response) => return response.into_response(),
    };
    evidence.footprint_fingerprint =
        pinned_to_footprint(&evidence.kind).then(|| footprint_fingerprint(&record));
    let mut all = evidence_of(&record);
    match all.iter_mut().find(|item| item.id == evidence.id) {
        Some(existing) => *existing = evidence,
        None => all.push(evidence),
    }
    if !record["provenance"].is_object() {
        record["provenance"] = json!({});
    }
    record["provenance"]["evidence"] = serde_json::to_value(&all).unwrap_or_default();
    match super::components::store_component_locked(&state, &id, &record, false) {
        Ok(stored) => Json(report(&stored)).into_response(),
        Err(error) => error.into_response(),
    }
}

/// DELETE /api/v1/components/:id/evidence/:evidence_id
pub async fn delete_part_evidence(
    State(state): State<AppState>,
    Path((id, evidence_id)): Path<(String, String)>,
) -> Response {
    let _guard = state.library_write.lock().await;
    let (_path, mut record) = match component_record(&state, &id) {
        Ok(found) => found,
        Err(response) => return response.into_response(),
    };
    let mut all = evidence_of(&record);
    let before = all.len();
    all.retain(|item| item.id != evidence_id);
    if all.len() == before {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("evidence not found: {evidence_id}") })),
        )
            .into_response();
    }
    record["provenance"]["evidence"] = serde_json::to_value(&all).unwrap_or_default();
    match super::components::store_component_locked(&state, &id, &record, false) {
        Ok(stored) => Json(report(&stored)).into_response(),
        Err(error) => error.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence(kind: &str) -> PartEvidence {
        PartEvidence {
            id: format!("ev-{kind}"),
            kind: kind.into(),
            url: "https://example.com/datasheet.pdf".into(),
            document_revision: "Rev.1.50".into(),
            page: Some("30".into()),
            retrieved_at: "2026-10-05".into(),
            sha256: None,
            reviewer: Some("reviewer".into()),
            scope: "pins 1-48".into(),
            extraction: "manual".into(),
            land_source: (kind == "land_pattern")
                .then(|| "derived_from_manufacturer_formula".into()),
            derivation: (kind == "land_pattern").then(|| LandDerivation {
                inputs: BTreeMap::from([("Lp".into(), "0.60 mm".into())]),
                formula: "Zmax = Lmin + 2 JT + sqrt(CL^2 + F^2 + P^2)".into(),
                units: "mm".into(),
                tolerance_evaluated: false,
                unevaluated_conditions: vec!["lead length at LMC".into()],
            }),
            footprint_fingerprint: None,
        }
    }

    fn record() -> Value {
        json!({ "footprint": { "pads": [{ "pin": "1", "x": 0.0 }] }, "provenance": {} })
    }

    fn pinned(mut item: PartEvidence, record: &Value) -> PartEvidence {
        if pinned_to_footprint(&item.kind) {
            item.footprint_fingerprint = Some(footprint_fingerprint(record));
        }
        item
    }

    #[test]
    fn a_package_identity_alone_never_verifies_the_lands() {
        let record = record();
        let only_identity = vec![
            pinned(evidence("package_identity"), &record),
            pinned(evidence("package_drawing"), &record),
        ];
        let unmet = requirements(&only_identity, false, true, &record).unwrap();
        assert_eq!(
            unmet.iter().map(|r| r.field.as_str()).collect::<Vec<_>>(),
            vec!["land_pattern_evidence"]
        );
    }

    #[test]
    fn changing_the_footprint_retires_land_evidence() {
        let mut record = record();
        let all: Vec<_> = ["pin_table", "package_drawing", "land_pattern"]
            .into_iter()
            .map(|kind| pinned(evidence(kind), &record))
            .collect();
        assert!(requirements(&all, true, true, &record).unwrap().is_empty());
        record["footprint"]["pads"][0]["x"] = json!(0.05);
        let unmet = requirements(&all, true, true, &record).unwrap();
        let fields: Vec<_> = unmet.iter().map(|r| r.field.as_str()).collect();
        assert_eq!(
            fields,
            vec!["package_drawing_evidence", "land_pattern_evidence"]
        );
        assert!(unmet[1]
            .actual_value
            .as_deref()
            .unwrap()
            .contains("another footprint"));
        // The pin table is not tied to the footprint geometry.
        assert!(!fields.contains(&"pin_table_evidence"));
    }

    #[test]
    fn automatic_extraction_is_shown_but_does_not_count() {
        let record = record();
        let mut pin = evidence("pin_table");
        pin.extraction = "automatic".into();
        pin.reviewer = None;
        assert!(validate(&pin).is_ok());
        let unmet = requirements(&[pin], true, false, &record).unwrap();
        assert_eq!(unmet[0].field, "pin_table_evidence");
    }

    #[test]
    fn a_derived_land_needs_its_derivation_and_keeps_tolerance_separate() {
        let mut land = evidence("land_pattern");
        assert!(validate(&land).is_ok());
        let state = state_of(
            &pinned(land.clone(), &record()),
            &footprint_fingerprint(&record()),
        );
        assert_eq!(state.tolerance.unwrap()["tolerance_evaluated"], false);
        land.derivation = None;
        assert!(validate(&land).unwrap_err().contains("derivation"));
        let mut drawing = evidence("package_drawing");
        drawing.land_source = Some("manufacturer_recommended".into());
        assert!(validate(&drawing).is_err());
    }
}
