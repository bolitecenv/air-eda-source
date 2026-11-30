//! Author reusable library units and place them without duplicating the physical component.
use super::*;
use core_rs::{symbol_unit_key, SymbolUnitDefinition};
use serde_json::{json, Value};

#[derive(Deserialize)]
pub(crate) struct UnitRequest {
    module_id: String,
    component_id: String,
    units: Vec<SymbolUnitDefinition>,
    expected_revision: Option<String>,
    expected_plan_hash: Option<String>,
}
#[derive(Deserialize)]
pub(crate) struct UnitQuery {
    module_id: String,
    component_id: String,
}

fn source<'a>(
    project: &'a Project,
    module_id: &str,
    component_id: &str,
    graphics: &'a HashMap<String, SymbolGraphic>,
) -> Result<(&'a Component, &'a SymbolGraphic), String> {
    let component = project
        .schematic
        .modules
        .get(module_id)
        .ok_or("Module not found")?
        .components
        .iter()
        .find(|c| c.id == component_id)
        .ok_or("Component not found")?;
    let graphic =
        crate::sheet::layout::resolve_component_graphic(graphics, component.symbol_ref.as_deref())
            .ok_or("Resolve the component's library symbol before splitting it")?;
    if graphic.pins.is_empty() {
        return Err("This symbol has no resolved pins".into());
    }
    Ok((component, graphic))
}

fn suggestions(graphic: &SymbolGraphic) -> Vec<SymbolUnitDefinition> {
    let mut assigned = BTreeSet::new();
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    if graphic.units.len() > 1 {
        for native in &graphic.units {
            let pins = native
                .pins
                .iter()
                .filter(|p| assigned.insert(p.number.clone()))
                .map(|p| p.number.clone())
                .collect::<Vec<_>>();
            if !pins.is_empty() {
                groups.push((
                    native
                        .label
                        .clone()
                        .unwrap_or_else(|| format!("Unit {}", native.unit)),
                    pins,
                ));
            }
        }
    }
    let mut buckets: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for pin in &graphic.pins {
        if !assigned.insert(pin.number.clone()) {
            continue;
        }
        let name = pin.name.as_deref().unwrap_or("").to_ascii_uppercase();
        let group = if pin
            .pin_type
            .as_deref()
            .is_some_and(|t| matches!(t, "power_in" | "power_out"))
            || ["VCC", "VDD", "GND", "VSS", "AGND", "DGND"]
                .iter()
                .any(|p| name.starts_with(p))
        {
            "Power / GND".to_string()
        } else if [
            "TCK", "TDI", "TDO", "TMS", "TRST", "CDONE", "CRESET", "PROGRAM", "INIT", "CONF",
        ]
        .iter()
        .any(|p| name.starts_with(p))
        {
            "Configuration / JTAG".to_string()
        } else if name.starts_with("GPIO") {
            name.split('_').next().unwrap_or("GPIO").to_string()
        } else if let Some(start) = name.find("BANK") {
            let number: String = name[start + 4..]
                .trim_start_matches(['_', ' '])
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if number.is_empty() {
                "I/O".into()
            } else {
                format!("Bank {number}")
            }
        } else {
            "I/O".to_string()
        };
        buckets.entry(group).or_default().push(pin.number.clone());
    }
    for (name, pins) in buckets {
        for (i, chunk) in pins.chunks(32).enumerate() {
            groups.push((
                if pins.len() > 32 {
                    format!("{name} {}", i + 1)
                } else {
                    name.clone()
                },
                chunk.to_vec(),
            ));
        }
    }
    groups
        .into_iter()
        .enumerate()
        .map(|(i, (name, pins))| SymbolUnitDefinition {
            id: format!("unit-{}", i + 1),
            name,
            pins,
        })
        .collect()
}

fn validate_units(
    module: &SchematicModule,
    component: &Component,
    graphic: &SymbolGraphic,
    units: &[SymbolUnitDefinition],
) -> Result<(), String> {
    if units.is_empty() {
        return Ok(());
    }
    if !(2..=64).contains(&units.len()) {
        return Err("Create between 2 and 64 units, or merge back to one symbol".into());
    }
    let expected: BTreeSet<_> = graphic.pins.iter().map(|p| p.number.as_str()).collect();
    let mut ids = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for (index, unit) in units.iter().enumerate() {
        if unit.id.is_empty()
            || unit.id.len() > 80
            || !unit
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
            || !ids.insert(&unit.id)
            || unit.name.trim().is_empty()
            || unit.name.chars().count() > 80
            || unit.pins.is_empty()
        {
            return Err("Each unit needs a unique ID, a name and at least one pin".into());
        }
        let key = symbol_unit_key(&component.id, &format!("unit-{}", index + 1));
        if module.components.iter().any(|c| c.id == key) {
            return Err("Unit placement key collides with a component ID".into());
        }
        for pin in &unit.pins {
            if !expected.contains(pin.as_str()) {
                return Err(format!("Unknown physical pin: {pin}"));
            }
            if !seen.insert(pin.as_str()) {
                return Err(format!("Pin {pin} is assigned to more than one unit"));
            }
        }
    }
    let missing: Vec<_> = expected.difference(&seen).copied().collect();
    if !missing.is_empty() {
        return Err(format!(
            "Every physical pin must belong to one unit. Missing: {}",
            missing.join(", ")
        ));
    }
    Ok(())
}

struct UnitPlan {
    candidate: Project,
    changeset: ChangeSet,
    response: Value,
    library_entry: Option<(String, Value)>,
}
fn plan(
    project: &Project,
    graphics: &HashMap<String, SymbolGraphic>,
    request: &UnitRequest,
    library_root: &std::path::Path,
) -> Result<UnitPlan, String> {
    let mut baseline = project.clone();
    baseline.schematic.synchronize_top_module_from_legacy_view();
    migrate::freeze_wires(&mut baseline, graphics);
    // Compare the actual electrical drawing, not an obsolete netlist projection.
    refresh_geometric_nets(&mut baseline, graphics);
    let (component, graphic) = source(
        &baseline,
        &request.module_id,
        &request.component_id,
        graphics,
    )?;
    let module = &baseline.schematic.modules[&request.module_id];
    validate_units(module, component, graphic, &request.units)?;
    let before_sheet =
        build_module_sheet(&baseline, &request.module_id, graphics).ok_or("Sheet not found")?;
    let before_hierarchy =
        build_module_hierarchy_sheet(&baseline, &request.module_id, graphics, SCHEMATIC_WIDTH);
    let affected:BTreeSet<_>=module.nets.iter().filter(|n|n.endpoints.iter().any(|e|matches!(e,NetEndpoint::ComponentPin{component_id,..} if component_id==&request.component_id))).map(|n|n.name.clone()).collect();
    // Add one read-only solver anchor per wire, including branches which never
    // directly touch a pin. This identifies the entire affected wire component.
    let mut witness_points = connectivity_points(&before_sheet.pins, before_hierarchy.as_ref());
    for wire in &module.layout.wires {
        if let Some(p) = wire.points.first() {
            witness_points.push(crate::sheet::SheetPin {
                token: format!("unit-wire:{}", wire.id),
                x: p.x,
                y: p.y,
            });
        }
    }
    let mut previous = connectivity_nets(module);
    if let Some(h) = before_hierarchy.as_ref() {
        previous.extend(hierarchy_endpoint_name_nets(h));
    }
    let solved = persisted_nets(
        &witness_points,
        &module.layout.wires,
        &placed_labels(&before_sheet, &module.layout),
        &previous,
    );
    let removed_ids: BTreeSet<_> = solved
        .iter()
        .filter(|n| affected.contains(&n.name))
        .flat_map(|n| {
            n.pins
                .iter()
                .filter_map(|p| p.strip_prefix("unit-wire:").map(str::to_string))
        })
        .collect();
    let mut candidate = baseline.clone();
    let mut candidate_graphics = graphics.clone();
    let mut library_entry = None;
    let mut active_graphic = graphic.clone();
    if !request.units.is_empty() {
        let source_ref = component
            .symbol_ref
            .as_deref()
            .unwrap_or("")
            .split('#')
            .next()
            .unwrap_or("");
        let mut record =
            crate::project_archive::component_record(&baseline, library_root, source_ref)
                .ok_or("The exact library component definition is unavailable")?;
        active_graphic.units = request
            .units
            .iter()
            .enumerate()
            .map(|(i, u)| {
                crate::sheet::symbol_units::partition(graphic, i as u32 + 1, &u.name, &u.pins)
            })
            .collect();
        let base_ref = record["symbol"]["unit_source_ref"]
            .as_str()
            .unwrap_or(source_ref)
            .to_string();
        let base_name = record["symbol"]["unit_source_name"]
            .as_str()
            .or(record["name"].as_str())
            .unwrap_or(source_ref)
            .to_string();
        record["symbol"]["units"] = serde_json::to_value(&active_graphic.units).unwrap();
        record["symbol"]["unit_source_ref"] = json!(base_ref);
        record["symbol"]["unit_source_name"] = json!(base_name);
        record["id"] = json!(base_ref);
        record["name"] = json!(base_name);
        record["version"] = json!(1);
        let definition_hash = crate::project_archive::hash(&serde_json::to_vec(&record).unwrap());
        let slug: String = base_ref
            .chars()
            .take(80)
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        let library_id = format!("{slug}_units_{}", &definition_hash[..12]);
        record["id"] = json!(library_id);
        record["name"] = json!(format!("{base_name} — units"));
        candidate
            .library
            .components
            .insert(library_id.clone(), record.clone());
        candidate
            .schematic
            .modules
            .get_mut(&request.module_id)
            .unwrap()
            .components
            .iter_mut()
            .find(|c| c.id == request.component_id)
            .unwrap()
            .symbol_ref = Some(library_id.clone());
        active_graphic.name = library_id.clone();
        candidate_graphics.insert(library_id.clone(), active_graphic.clone());
        library_entry = Some((library_id, record));
    }

    let layout = &mut candidate
        .schematic
        .modules
        .get_mut(&request.module_id)
        .unwrap()
        .layout;
    let old_units = layout
        .symbol_units
        .remove(&request.component_id)
        .unwrap_or_default();
    for unit in &old_units {
        layout.components.remove(&symbol_unit_key(
            &request.component_id,
            &format!("unit-{unit}"),
        ));
    }
    if !request.units.is_empty() {
        layout.symbol_units.insert(
            request.component_id.clone(),
            (1..=request.units.len() as u32).collect(),
        );
    }
    // Keep the original placement for joining the views again. New units start
    // beyond the complete existing drawing, where their labels cannot short it.
    let mut x = before_sheet
        .boxes
        .iter()
        .map(|b| b.right)
        .chain(module.layout.labels.values().map(|p| p.x))
        .chain(
            module
                .layout
                .wires
                .iter()
                .flat_map(|w| w.points.iter().map(|p| p.x)),
        )
        .fold(0., f64::max)
        + 160.;
    x = (x / 20.).ceil() * 20.;
    let mut y = 140.;
    let mut column_width: f64 = 0.;
    for (key, _, cell) in
        crate::sheet::symbol_units::views(component, layout, Some(&active_graphic))
    {
        if request.units.is_empty() {
            break;
        }
        let saved = module.layout.components.get(&key).cloned();
        let position = saved.unwrap_or_else(|| {
            if y > 140. && y + cell.height > 1100. {
                x += column_width + 160.;
                y = 140.;
                column_width = 0.;
            }
            let p = SymbolPlacement { x, y, rotation: 0. };
            y += cell.height + 100.;
            column_width = column_width.max(cell.width);
            p
        });
        layout.components.insert(key, position);
    }
    layout.wires.retain(|w| !removed_ids.contains(&w.id));
    layout
        .labels
        .retain(|key, _| free_label_name(key).is_none_or(|name| !affected.contains(name)));
    layout
        .label_mirrors
        .retain(|key| layout.labels.contains_key(key));
    candidate.schematic.synchronize_legacy_view_from_top();
    let after_sheet = build_module_sheet(&candidate, &request.module_id, &candidate_graphics)
        .ok_or("Sheet not found")?;
    let after_hierarchy = build_module_hierarchy_sheet(
        &candidate,
        &request.module_id,
        &candidate_graphics,
        SCHEMATIC_WIDTH,
    );
    let anchors = connectivity_points(&after_sheet.pins, after_hierarchy.as_ref());
    let by_token: HashMap<_, _> = anchors.iter().map(|p| (p.token.as_str(), p)).collect();
    let layout = &mut candidate
        .schematic
        .modules
        .get_mut(&request.module_id)
        .unwrap()
        .layout;
    let mut index = layout
        .labels
        .keys()
        .filter_map(|k| {
            k.strip_prefix("netlabel:")?
                .split(':')
                .next()?
                .parse::<usize>()
                .ok()
        })
        .max()
        .map_or(0, |v| v + 1);
    let mut added = 0;
    for net in module.nets.iter().filter(|n| affected.contains(&n.name)) {
        for endpoint in &net.endpoints {
            let token = endpoint_geometry_token(endpoint);
            let Some(pin) = by_token.get(token.as_str()) else {
                return Err(format!(
                    "No resolved anchor for {token}; split was not applied"
                ));
            };
            let key = format!("netlabel:{index}:{}", net.name);
            index += 1;
            added += 1;
            layout.labels.insert(key, WirePoint { x: pin.x, y: pin.y });
        }
    }
    candidate.schematic.synchronize_legacy_view_from_top();
    refresh_geometric_nets(&mut candidate, &candidate_graphics);
    let preserved = same_hierarchical_nets(
        &module.nets,
        &candidate.schematic.modules[&request.module_id].nets,
    );
    let unchanged_board = serde_json::to_value(&project.board).unwrap()
        == serde_json::to_value(&candidate.board).unwrap();
    let after_module = candidate.schematic.modules[&request.module_id].clone();
    let hash = crate::project_archive::hash(
        serde_json::to_vec(&json!([after_module, active_graphic, library_entry]))
            .unwrap()
            .as_slice(),
    );
    let response = json!({"base_revision":crate::project_revision(project).to_string(),"plan_hash":hash,"safe_to_apply":preserved&&unchanged_board,
        "library_component_id":library_entry.as_ref().map(|(id,_)|id),"library_units_saved":!request.units.is_empty(),"connectivity_preserved":preserved,"board_unchanged":unchanged_board,"physical_component_count":module.components.len(),
        "pin_count":graphic.pins.iter().map(|p|&p.number).collect::<BTreeSet<_>>().len(),"unit_count":request.units.len().max(1),
        "converted_net_count":affected.len(),"removed_wire_count":removed_ids.len(),"attached_label_count":added,
        "views":after_sheet.components.iter().filter(|c|c.id==request.component_id).map(|c|json!({"key":c.view_id,"reference":c.refdes,"pin_count":c.layout.pins.len(),"width":c.layout.width,"height":c.layout.height,"placement":c.placement})).collect::<Vec<_>>()});
    let mut operations = Vec::new();
    if let Some((id, record)) = &library_entry {
        operations.push(ChangeSetOperation::SetProjectLibraryComponent {
            id: id.clone(),
            component: Some(record.clone()),
        });
    }
    operations.push(ChangeSetOperation::RestoreModuleDefinition {
        module: after_module,
    });
    let changeset=ChangeSet{id:format!("symbol-units-{}",request.component_id),author:"schematic-editor".into(),rationale:Some("Use a reusable library symbol with named units; retain one physical component and every electrical endpoint".into()),created_at:String::new(),operations};
    Ok(UnitPlan {
        candidate,
        changeset,
        response,
        library_entry,
    })
}

pub(crate) async fn get_symbol_units(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<UnitQuery>,
) -> axum::response::Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return crate::project_versions::failure(StatusCode::NOT_FOUND, "Project not found");
    };
    let graphics = project_symbol_graphics(&state, project);
    match source(project,&query.module_id,&query.component_id,&graphics) {
        Ok((component,graphic))=>Json(json!({"component_id":component.id,"reference":component.refdes,"pins":graphic.pins,"placed_units":project.schematic.modules[&query.module_id].layout.symbol_units.get(&query.component_id),"library_units":graphic.units,"suggested_units":suggestions(graphic)})).into_response(),
        Err(error)=>crate::project_versions::failure(StatusCode::UNPROCESSABLE_ENTITY,error),
    }
}
pub(crate) async fn preview_symbol_units(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<UnitRequest>,
) -> axum::response::Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return crate::project_versions::failure(StatusCode::NOT_FOUND, "Project not found");
    };
    let graphics = project_symbol_graphics(&state, project);
    match plan(project, &graphics, &request, &state.paths.root) {
        Ok(plan) => Json(plan.response).into_response(),
        Err(error) => crate::project_versions::failure(StatusCode::UNPROCESSABLE_ENTITY, error),
    }
}
pub(crate) async fn apply_symbol_units(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<UnitRequest>,
) -> axum::response::Response {
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return crate::project_versions::failure(StatusCode::NOT_FOUND, "Project not found");
    };
    if request.expected_revision.as_deref()
        != Some(crate::project_revision(project).to_string().as_str())
    {
        return crate::project_versions::failure(
            StatusCode::CONFLICT,
            "Project changed; preview the split again",
        );
    }
    let graphics = project_symbol_graphics(&state, project);
    let plan = match plan(project, &graphics, &request, &state.paths.root) {
        Ok(plan) => plan,
        Err(error) => {
            return crate::project_versions::failure(StatusCode::UNPROCESSABLE_ENTITY, error)
        }
    };
    if request.expected_plan_hash.as_deref() != plan.response["plan_hash"].as_str() {
        return crate::project_versions::failure(
            StatusCode::CONFLICT,
            "Symbol or split plan changed; preview again",
        );
    }
    if plan.response["safe_to_apply"] != true {
        return crate::project_versions::failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "The split changes electrical connectivity; no changes applied",
        );
    }
    let before = project.clone();
    let mut accepted = before.clone();
    if let Err(error) = apply_changeset(&mut accepted, &plan.changeset) {
        return crate::project_versions::failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            error.to_string(),
        );
    }
    if let Some((library_id, record)) = &plan.library_entry {
        if let Some(existing) = crate::project_archive::component_record(
            &Project::default(),
            &state.paths.root,
            library_id,
        ) {
            if existing != *record {
                return crate::project_versions::failure(
                    StatusCode::CONFLICT,
                    "Library definition changed; choose a new split definition",
                );
            }
        } else if let Err(response) =
            crate::routes::components::store_component(&state, library_id, record).await
        {
            return response.into_response();
        }
    }
    *project = accepted;
    debug_assert_eq!(
        serde_json::to_value(&project.board).unwrap(),
        serde_json::to_value(&plan.candidate.board).unwrap()
    );
    if project_changed(&before, project) {
        state
            .project_history
            .write()
            .await
            .entry(id)
            .or_default()
            .record(before, project.clone(), plan.changeset);
    }
    let revision = state.persist_project(project);
    (
        StatusCode::OK,
        crate::revision_header(revision),
        Json(json!({"project":project,"preview":plan.response})),
    )
        .into_response()
}

