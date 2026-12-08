//! Reviewed supplier candidates, kept separate from symbol/footprint identity.
//! No credentials, scraping, order placement or invented live inventory.
use crate::auth::State;
use crate::{project_revision, AppState};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::model::{AssemblyMethod, RotationReview, SourcingPlan, SourcingSelection};
use core_rs::{
    board_part_component_path, expand_components, ChangeSet, ChangeSetOperation,
    ComponentInstancePath, ExpandedComponent, Project,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Deserialize, Serialize)]
pub struct Candidate {
    pub id: String,
    pub mpn: String,
    pub manufacturer: String,
    pub package: String,
    pub tier: String,
    pub values: Vec<String>,
    pub footprint_refs: Vec<String>,
    pub specification: String,
    pub source_url: String,
    pub reviewed_on: String,
    pub stock: Option<u64>,
    pub unit_price_usd: Option<f64>,
    pub note: String,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct Catalog {
    pub revision: String,
    pub mode: String,
    pub inventory_status: String,
    pub api_status: String,
    pub api_info_url: String,
    pub items: Vec<Candidate>,
}
fn builtin_catalog() -> Catalog {
    serde_json::from_str(include_str!("../../data/jlcpcb-catalog.json"))
        .expect("reviewed catalog must parse")
}

/// Where the reviewed catalog lives at run time. Defaults to the file the
/// binary was built from, so a reviewed edit is picked up without a rebuild.
fn catalog_path() -> std::path::PathBuf {
    std::env::var_os("AIR_EDA_CATALOG_PATH")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/jlcpcb-catalog.json")
        })
}

static CATALOG: std::sync::OnceLock<std::sync::RwLock<Catalog>> = std::sync::OnceLock::new();

fn catalog_cell() -> &'static std::sync::RwLock<Catalog> {
    CATALOG.get_or_init(|| {
        // Tests always see the catalog compiled in, never a file edited since.
        let loaded = if cfg!(test) {
            None
        } else {
            std::fs::read_to_string(catalog_path())
                .ok()
                .and_then(|text| serde_json::from_str::<Catalog>(&text).ok())
                .filter(|catalog| validate_catalog(catalog).is_ok())
        };
        std::sync::RwLock::new(loaded.unwrap_or_else(builtin_catalog))
    })
}

/// The reviewed catalog currently in force.
pub fn catalog() -> Catalog {
    catalog_cell()
        .read()
        .map(|catalog| catalog.clone())
        .unwrap_or_else(|_| builtin_catalog())
}

fn hash_hex(text: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// One catalog entry's content, so a selection can tell whether *its* part
/// changed rather than whether anything in the catalog did.
pub fn item_fingerprint(item: &Candidate) -> String {
    hash_hex(&serde_json::to_string(item).unwrap_or_default())
}

/// Everything but the revision label: two catalogs with the same content hash
/// say the same thing.
pub fn catalog_content_hash(catalog: &Catalog) -> String {
    let mut value = serde_json::to_value(catalog).unwrap_or_default();
    if let Some(fields) = value.as_object_mut() {
        fields.remove("revision");
    }
    hash_hex(&value.to_string())
}

fn validate_catalog(catalog: &Catalog) -> Result<(), String> {
    if catalog.revision.trim().is_empty() {
        return Err("catalog needs a revision".into());
    }
    let mut ids = BTreeSet::new();
    for item in &catalog.items {
        if item.id.trim().is_empty() || !ids.insert(&item.id) {
            return Err(format!(
                "catalog item ids must be unique and non-empty: {:?}",
                item.id
            ));
        }
        if item.values.is_empty() || item.footprint_refs.is_empty() {
            return Err(format!(
                "{}: values and footprint_refs are required",
                item.id
            ));
        }
        if item.stock.is_some() || item.unit_price_usd.is_some() {
            return Err(format!(
                "{}: the reviewed catalog never claims stock or price; record those with their source and time elsewhere",
                item.id
            ));
        }
    }
    Ok(())
}

/// What replacing `current` with `next` changes, or why it must not.
pub fn plan_catalog_update(current: &Catalog, next: &Catalog) -> Result<Value, String> {
    validate_catalog(next)?;
    let (old_hash, new_hash) = (catalog_content_hash(current), catalog_content_hash(next));
    if old_hash != new_hash && next.revision == current.revision {
        return Err(format!(
            "catalog content changed but revision is still {}; give the reviewed catalog a new revision",
            current.revision
        ));
    }
    let old: BTreeMap<_, _> = current
        .items
        .iter()
        .map(|item| (&item.id, item_fingerprint(item)))
        .collect();
    let new: BTreeMap<_, _> = next
        .items
        .iter()
        .map(|item| (&item.id, item_fingerprint(item)))
        .collect();
    let added: Vec<_> = new.keys().filter(|id| !old.contains_key(*id)).collect();
    let removed: Vec<_> = old.keys().filter(|id| !new.contains_key(*id)).collect();
    let changed: Vec<_> = new
        .iter()
        .filter(|(id, fingerprint)| old.get(*id).is_some_and(|before| before != *fingerprint))
        .map(|(id, _)| id)
        .collect();
    Ok(json!({
        "from_revision": current.revision, "to_revision": next.revision,
        "from_content_hash": old_hash, "to_content_hash": new_hash,
        "added": added, "removed": removed, "changed": changed,
    }))
}

#[derive(Deserialize)]
pub struct CatalogUpdateRequest {
    pub catalog: Catalog,
    #[serde(default)]
    pub apply: bool,
}

/// PUT /api/v1/sourcing/catalog — preview, then apply, a reviewed catalog.
/// The impact lists only the saved selections whose own part was removed or
/// changed; a selection of an untouched part stays valid.
pub async fn put_sourcing_catalog(
    State(state): State<AppState>,
    Json(request): Json<CatalogUpdateRequest>,
) -> Response {
    let current = catalog();
    let mut plan = match plan_catalog_update(&current, &request.catalog) {
        Ok(plan) => plan,
        Err(message) => return error(StatusCode::UNPROCESSABLE_ENTITY, message),
    };
    let touched: BTreeSet<String> = ["removed", "changed"]
        .iter()
        .flat_map(|key| plan[*key].as_array().cloned().unwrap_or_default())
        .filter_map(|id| id.as_str().map(str::to_string))
        .collect();
    let mut impact = Vec::new();
    for project in state.projects.read().await.values() {
        let Some(sourcing) = &project.sourcing else {
            continue;
        };
        let paths: Vec<String> = sourcing
            .selections
            .iter()
            .filter(|(_, selection)| {
                selection
                    .candidate_id
                    .as_ref()
                    .is_some_and(|id| touched.contains(id))
            })
            .map(|(path, _)| path.to_string())
            .collect();
        if !paths.is_empty() {
            impact.push(json!({ "project_id": project.id, "component_paths": paths }));
        }
    }
    plan["selections_to_review"] = json!(impact);
    if request.apply {
        let text = match serde_json::to_string_pretty(&request.catalog) {
            Ok(text) => text,
            Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        };
        let path = catalog_path();
        let staging = path.with_extension("json.tmp");
        if let Err(e) =
            std::fs::write(&staging, text + "\n").and_then(|_| std::fs::rename(&staging, &path))
        {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to write catalog: {e}"),
            );
        }
        if let Ok(mut cell) = catalog_cell().write() {
            *cell = request.catalog;
        }
    }
    plan["applied"] = json!(request.apply);
    Json(plan).into_response()
}
pub(crate) fn fits(c: &Candidate, value: &str, footprint: &str) -> bool {
    // Deliberately exact: no SOIC/WSON substitution, unit guessing or lost C0G suffix.
    c.values.iter().any(|v| v == value) && c.footprint_refs.iter().any(|f| f == footprint)
}
#[derive(Default, Deserialize)]
pub struct CatalogQuery {
    pub q: Option<String>,
    pub footprint_ref: Option<String>,
    pub value: Option<String>,
    pub limit: Option<usize>,
}
pub async fn search_sourcing_catalog(Query(q): Query<CatalogQuery>) -> Json<Value> {
    let mut c = catalog();
    let words = q.q.unwrap_or_default().to_lowercase();
    c.items.retain(|p| {
        words.split_whitespace().all(|word| {
            format!(
                "{} {} {} {} {} {}",
                p.id, p.mpn, p.manufacturer, p.package, p.specification, p.tier
            )
            .to_lowercase()
            .contains(word)
        }) && q
            .footprint_ref
            .as_ref()
            .is_none_or(|f| p.footprint_refs.contains(f))
            && q.value.as_ref().is_none_or(|v| p.values.contains(v))
    });
    let total = c.items.len();
    let content_hash = catalog_content_hash(&catalog());
    c.items.truncate(q.limit.unwrap_or(20).clamp(1, 100));
    let mut result = serde_json::to_value(c).unwrap();
    result["total"] = json!(total);
    result["content_hash"] = json!(content_hash);
    Json(result)
}
pub(crate) fn physical_components(project: &Project) -> Result<Vec<ExpandedComponent>, String> {
    let expanded = expand_components(&project.schematic);
    if !expanded.issues.is_empty() {
        return Err(format!("hierarchy expansion failed: {:?}", expanded.issues));
    }
    // Match board-part expansion's explicit schematic-only convention. A real
    // part with a missing footprint must never disappear from a supplier BOM.
    let physical: Vec<_> = expanded
        .components
        .into_iter()
        .filter(|c| !c.refdes.starts_with('#'))
        .collect();
    if let Some(c) = physical.iter().find(|c| {
        c.footprint_ref
            .as_deref()
            .is_none_or(|f| f.trim().is_empty() || f == "UNKNOWN_FOOTPRINT")
    }) {
        return Err(format!(
            "{}: assign a footprint before supplier selection",
            c.component_path
        ));
    }
    Ok(physical)
}
fn selection_error(s: &SourcingSelection, c: &ExpandedComponent, cat: &Catalog) -> Option<String> {
    if s.expected_value != c.value || Some(&s.expected_footprint) != c.footprint_ref.as_ref() {
        return Some("value_or_footprint_changed".into());
    }
    if s.method == AssemblyMethod::Hand {
        return s
            .candidate_id
            .as_ref()
            .map(|_| "hand_assembly_has_supplier_candidate".into());
    }
    if s.method == AssemblyMethod::NotAssembled {
        if s.candidate_id.is_some() {
            return Some("not_assembled_has_supplier_candidate".into());
        }
        if s.exclusion_reason
            .as_deref()
            .is_none_or(|reason| reason.trim().is_empty())
        {
            return Some("not_assembled_requires_exclusion_reason".into());
        }
        return None;
    }
    let id = s.candidate_id.as_ref()?;
    let item = cat.items.iter().find(|p| &p.id == id);
    match (&s.candidate_fingerprint, item) {
        // Recorded per part: only a change to this part invalidates it.
        (Some(fingerprint), Some(p)) if item_fingerprint(p) != *fingerprint => {
            return Some("candidate_changed_in_catalog".into());
        }
        (Some(_), None) => return Some("candidate_removed_from_catalog".into()),
        (Some(_), Some(_)) => {}
        // Older selections only know the catalog revision they were made on.
        (None, _) if s.catalog_revision != cat.revision => {
            return Some("catalog_revision_changed".into());
        }
        (None, _) => {}
    }
    match item {
        Some(p) if fits(p, &c.value, c.footprint_ref.as_deref().unwrap_or_default()) => None,
        _ => Some("candidate_value_or_footprint_mismatch".into()),
    }
}
pub(crate) fn refdes(c: &ExpandedComponent) -> String {
    c.instance_chain
        .iter()
        .map(|i| i.refdes.clone())
        .chain(std::iter::once(c.refdes.clone()))
        .collect::<Vec<_>>()
        .join("/")
}

pub fn sourcing_view(project: &Project, cat: &Catalog) -> Result<Value, String> {
    let components = physical_components(project)?;
    let quantity = project
        .sourcing
        .as_ref()
        .map(|p| p.board_quantity)
        .unwrap_or(5);
    let selections = project.sourcing.as_ref().map(|p| &p.selections);
    let live: BTreeSet<_> = components
        .iter()
        .map(|c| c.component_path.clone())
        .collect();
    let orphaned: Vec<_> = selections
        .into_iter()
        .flat_map(|s| s.keys())
        .filter(|p| !live.contains(*p))
        .map(ToString::to_string)
        .collect();
    let mut groups: BTreeMap<String, Value> = BTreeMap::new();
    let (mut selected, mut hand, mut pending, mut stale, mut front, mut back, mut unplaced) =
        (0, 0, 0, 0, 0, 0, 0);
    let mut not_assembled = 0;
    for c in &components {
        let fp = c.footprint_ref.as_deref().unwrap();
        let s = selections.and_then(|s| s.get(&c.component_path));
        let error = s.and_then(|s| selection_error(s, c, cat));
        let method = s
            .map(|s| s.method.clone())
            .unwrap_or(AssemblyMethod::Jlcpcb);
        let id = s.and_then(|s| s.candidate_id.clone());
        let status = if error.is_some() {
            stale += 1;
            "stale"
        } else if method == AssemblyMethod::Hand {
            hand += 1;
            "hand"
        } else if method == AssemblyMethod::NotAssembled {
            not_assembled += 1;
            "not_assembled"
        } else if id.is_some() {
            selected += 1;
            "selected"
        } else {
            pending += 1;
            "pending"
        };
        // Even pending supplier selections need a placement/side manufacturing check.
        let placements: Vec<_> = project
            .board
            .parts
            .iter()
            .filter(|p| board_part_component_path(p).ok().as_ref() == Some(&c.component_path))
            .collect();
        let side = if placements.len() != 1 || placements[0].footprint_ref != fp {
            "unplaced"
        } else if placements[0].layer == "back" || placements[0].flipped {
            "back"
        } else if placements[0].layer == "front" {
            "front"
        } else {
            "unplaced"
        };
        if method == AssemblyMethod::Jlcpcb {
            match side {
                "front" => front += 1,
                "back" => back += 1,
                _ => unplaced += 1,
            }
        }
        let reason = s.and_then(|s| s.exclusion_reason.clone());
        let key =
            serde_json::to_string(&(&c.value, fp, &method, &id, status, &error, &reason)).unwrap();
        let group = groups.entry(key).or_insert_with(|| json!({
            "value":c.value, "footprint_ref":fp, "method":method, "candidate_id":id,
            "exclusion_reason":reason,
            "status":status, "issue":error, "members":[], "quantity_per_board":0, "quantity_total":0,
            "candidate_ids":cat.items.iter().filter(|p| fits(p,&c.value,fp)).map(|p| &p.id).collect::<Vec<_>>()
        }));
        group["members"]
            .as_array_mut()
            .unwrap()
            .push(json!({"component_path":c.component_path,"refdes":refdes(c),"side":side}));
        let n = group["members"].as_array().unwrap().len();
        group["quantity_per_board"] = json!(n);
        group["quantity_total"] = json!(n as u64 * quantity as u64);
    }
    Ok(
        json!({"project_id":project.id,"revision":project_revision(project).to_string(),"catalog_revision":cat.revision,
        "board_quantity":quantity,"has_saved_plan":project.sourcing.is_some(),"groups":groups.into_values().collect::<Vec<_>>(),
        "summary":{"selected":selected,"pending":pending,"hand":hand,"not_assembled":not_assembled,"stale":stale,"orphaned":orphaned.len(),
            "front_assembly":front,"back_assembly":back,"unplaced":unplaced,
            "assembly_service":if front>0 && back>0 {"standard_required"} else {"review_required"},
            "bom_mapping_complete":pending==0 && stale==0 && orphaned.is_empty() && selected>0,
            "manufacturing_release":false},"orphaned_paths":orphaned,
        "inventory_status":"not_verified","price_status":"not_verified","quantity_excludes_attrition":true,
        "capabilities_source":"https://jlcpcb.com/capabilities/pcb-assembly-capabilities"}),
    )
}
fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({"error":message.into()}))).into_response()
}
pub async fn get_project_sourcing(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(p) = projects.get(&id) else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    match sourcing_view(p, &catalog()) {
        Ok(v) => Json(v).into_response(),
        Err(e) => error(StatusCode::UNPROCESSABLE_ENTITY, e),
    }
}

#[derive(Deserialize)]
pub struct SelectionBatch {
    pub component_paths: Vec<ComponentInstancePath>,
    pub expected_value: String,
    pub expected_footprint: String,
    pub method: AssemblyMethod,
    pub candidate_id: Option<String>,
    #[serde(default)]
    pub exclusion_reason: Option<String>,
}
#[derive(Deserialize)]
pub struct SaveSourcingRequest {
    pub expected_revision: String,
    pub catalog_revision: String,
    pub board_quantity: u32,
    /// A complete replacement plan, in compact groups. Missing paths remain pending.
    pub selections: Vec<SelectionBatch>,
    /// Replaces the rotation reviews when present; omitted keeps the saved ones.
    #[serde(default)]
    pub rotation_reviews: Option<Vec<RotationReview>>,
    #[serde(default)]
    pub apply: bool,
}
pub(crate) fn build_plan(
    project: &Project,
    request: &SaveSourcingRequest,
    cat: &Catalog,
) -> Result<SourcingPlan, String> {
    if request.catalog_revision != cat.revision {
        return Err("catalog revision changed; reload candidates".into());
    }
    if !(1..=100000).contains(&request.board_quantity) {
        return Err("board quantity must be between 1 and 100000".into());
    }
    let live: BTreeMap<_, _> = physical_components(project)?
        .into_iter()
        .map(|c| (c.component_path.clone(), c))
        .collect();
    let mut selections = BTreeMap::new();
    for b in &request.selections {
        if b.component_paths.is_empty() {
            return Err("selection group has no component paths".into());
        }
        for path in &b.component_paths {
            let c = live
                .get(path)
                .ok_or_else(|| format!("component not found: {path}"))?;
            let s = SourcingSelection {
                expected_value: b.expected_value.clone(),
                expected_footprint: b.expected_footprint.clone(),
                method: b.method.clone(),
                candidate_id: b.candidate_id.clone(),
                catalog_revision: cat.revision.clone(),
                candidate_fingerprint: b
                    .candidate_id
                    .as_ref()
                    .and_then(|id| cat.items.iter().find(|item| &item.id == id))
                    .map(item_fingerprint),
                exclusion_reason: b
                    .exclusion_reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|reason| !reason.is_empty())
                    .map(str::to_string),
            };
            if let Some(e) = selection_error(&s, c, cat) {
                return Err(format!("{path}: {e}"));
            }
            if selections.insert(path.clone(), s).is_some() {
                return Err(format!("duplicate selection: {path}"));
            }
        }
    }
    let rotation_reviews = match &request.rotation_reviews {
        Some(reviews) => {
            let mut seen = BTreeSet::new();
            for review in reviews {
                if review.candidate_id.trim().is_empty() || review.footprint_ref.trim().is_empty() {
                    return Err("rotation review needs candidate_id and footprint_ref".into());
                }
                if !seen.insert((&review.candidate_id, &review.footprint_ref)) {
                    return Err(format!(
                        "duplicate rotation review: {} / {}",
                        review.candidate_id, review.footprint_ref
                    ));
                }
                if review.status == "verified"
                    && review
                        .reviewer
                        .as_deref()
                        .is_none_or(|r| r.trim().is_empty())
                {
                    return Err(format!(
                        "verified rotation review {} / {} needs a reviewer",
                        review.candidate_id, review.footprint_ref
                    ));
                }
            }
            reviews.clone()
        }
        None => project
            .sourcing
            .as_ref()
            .map(|plan| plan.rotation_reviews.clone())
            .unwrap_or_default(),
    };
    Ok(SourcingPlan {
        board_quantity: request.board_quantity,
        selections,
        rotation_reviews,
    })
}
pub async fn save_project_sourcing(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<SaveSourcingRequest>,
) -> Response {
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    if request.expected_revision != project_revision(project).to_string() {
        return error(
            StatusCode::CONFLICT,
            "project changed; reload sourcing before saving",
        );
    }
    let cat = catalog();
    let plan = match build_plan(project, &request, &cat) {
        Ok(p) => p,
        Err(e) => return error(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    let changeset = ChangeSet {
        id: format!("sourcing-{}", request.expected_revision),
        author: "sourcing".into(),
        created_at: "".into(),
        rationale: Some("Update procurement intent only".into()),
        operations: vec![ChangeSetOperation::SetSourcingPlan { plan: Some(plan) }],
    };
    let before = project.clone();
    let mut after = before.clone();
    if let Err(e) = core_rs::apply_changeset(&mut after, &changeset) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, e.to_string());
    }
    let view = match sourcing_view(&after, &cat) {
        Ok(v) => v,
        Err(e) => return error(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    if request.apply {
        // Unlike the general edit handler, metadata updates need no schematic migration.
        // Persist before publishing so a storage failure cannot masquerade as a save.
        if let Err(e) = state.project_db.upsert(&after) {
            return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
        *project = after;
        state
            .project_history
            .write()
            .await
            .entry(id)
            .or_default()
            .record(before, project.clone(), changeset);
        state.announce_revision(project);
    }
    Json(json!({"applied":request.apply,"safe_to_apply":true,"revision":project_revision(project).to_string(),
        "board_quantity":request.board_quantity,"summary":view["summary"]})).into_response()
}

#[derive(Default, Deserialize)]
pub struct BomQuery {
    #[serde(default)]
    pub draft: bool,
}
fn csv_cell(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
pub fn jlc_bom(project: &Project, cat: &Catalog, draft: bool) -> Result<Value, String> {
    let view = sourcing_view(project, cat)?;
    let complete = view["summary"]["bom_mapping_complete"] == true;
    if !complete && !draft {
        return Err("supplier mapping incomplete or stale; resolve selections, or explicitly request draft=true".into());
    }
    // Reject repeated hierarchy designators: a vendor cannot identify two R1s.
    let mut refs = BTreeSet::new();
    let mut csv = String::from("Comment,Designator,Footprint,JLCPCB Part #\r\n");
    for g in view["groups"].as_array().unwrap() {
        if g["status"] == "hand" || g["status"] == "not_assembled" {
            continue;
        }
        let designators: Vec<_> = g["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["refdes"].as_str().unwrap())
            .collect();
        for r in &designators {
            if r.contains('/') || !refs.insert(*r) {
                return Err("hierarchical or duplicate designators need a reviewed assembly reference mapping".into());
            }
        }
        let candidate = if g["status"] == "selected" {
            cat.items
                .iter()
                .find(|p| Some(p.id.as_str()) == g["candidate_id"].as_str())
        } else {
            None
        };
        let comment = candidate
            .map(|c| format!("{} {}", c.mpn, c.specification))
            .unwrap_or_else(|| format!("UNRESOLVED {}", g["value"].as_str().unwrap()));
        csv.push_str(
            &[
                comment,
                designators.join(","),
                g["footprint_ref"].as_str().unwrap().to_string(),
                candidate.map(|c| c.id.clone()).unwrap_or_default(),
            ]
            .iter()
            .map(|s| csv_cell(s))
            .collect::<Vec<_>>()
            .join(","),
        );
        csv.push_str("\r\n");
    }
    Ok(
        json!({"filename":format!("{}-JLCPCB-{}BOM.csv",project.id,if draft {"DRAFT-"}else{""}),"content":csv,
        "board_quantity":view["board_quantity"],"bom_is_per_board":true,"mapping_complete":complete,
        "manufacturing_release":false,"inventory_status":"not_verified","summary":view["summary"]}),
    )
}
pub async fn export_jlcpcb_bom(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(q): Query<BomQuery>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(p) = projects.get(&id) else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    match jlc_bom(p, &catalog(), q.draft) {
        Ok(v) => Json(v).into_response(),
        Err(e) => error(StatusCode::UNPROCESSABLE_ENTITY, e),
    }
}

