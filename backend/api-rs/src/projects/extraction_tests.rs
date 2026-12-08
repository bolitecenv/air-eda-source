use super::*;
use crate::kicad_symbol::SymbolPin;
use serde_json::json;

fn fixture() -> (
    Project,
    HashMap<String, SymbolGraphic>,
    ModuleExtractionRequest,
) {
    let mut project = Project::new("extraction-test");
    let graphic = SymbolGraphic {
        name: "pin".into(),
        symbol_name: None,
        reference: Some("J".into()),
        footprint: None,
        primitives: vec![],
        units: vec![],
        pins: vec![SymbolPin {
            number: "1".into(),
            name: None,
            pin_type: Some("passive".into()),
            x: 0.,
            y: 0.,
            angle: 0.,
            length: 0.,
        }],
    };
    project.library.components.insert(
        "pin".into(),
        json!({"id":"pin","symbol":{"pins":graphic.pins,"primitives":[],"units":[]}}),
    );
    for (id, x, y) in [
        ("a", 200., 200.),
        ("b", 600., 200.),
        ("c", 200., 500.),
        ("d", 600., 500.),
    ] {
        project.schematic.components.push(Component {
            id: id.into(),
            refdes: id.to_uppercase(),
            value: id.into(),
            symbol_ref: Some("pin".into()),
            footprint_ref: Some("TEST:one".into()),
        });
        project
            .schematic
            .layout
            .components
            .insert(id.into(), SymbolPlacement { x, y, rotation: 0. });
        project.board.parts.push(serde_json::from_value(json!({
            "id":format!("part-{id}"),"component_id":id,"refdes":id.to_uppercase(),
            "footprint_ref":"TEST:one","x":x/10.,"y":y/10.,"rotation":90.,"flipped":true,"lock":{"reason":"fixture"}
        })).unwrap());
    }
    project.schematic.synchronize_top_module_from_legacy_view();
    let graphics = HashMap::from([("pin".into(), graphic)]);
    let sheet = build_module_sheet(&project, "module-top", &graphics).unwrap();
    let at = |id: &str| {
        let p = sheet
            .pins
            .iter()
            .find(|p| p.token == format!("{id}:1"))
            .unwrap();
        WirePoint { x: p.x, y: p.y }
    };
    project.schematic.layout.wires = vec![
        SchematicWire {
            id: "boundary".into(),
            points: vec![at("a"), at("b")],
        },
        SchematicWire {
            id: "internal".into(),
            points: vec![at("c"), at("d")],
        },
    ];
    project
        .schematic
        .layout
        .labels
        .insert("netlabel:0:BUS".into(), at("a"));
    project
        .schematic
        .layout
        .labels
        .insert("netlabel:1:LOCAL".into(), at("c"));
    project
        .schematic
        .layout
        .label_mirrors
        .insert("netlabel:1:LOCAL".into());
    project.schematic.synchronize_top_module_from_legacy_view();
    refresh_geometric_nets(&mut project, &graphics);
    let request = ModuleExtractionRequest {
        parent_module_id: "module-top".into(),
        component_ids: vec!["a".into(), "c".into(), "d".into()],
        module_id: "child".into(),
        module_name: "Child".into(),
        instance_id: "child1".into(),
        instance_refdes: "M1".into(),
        expected_fingerprint: None,
        port_types: BTreeMap::new(),
    };
    (project, graphics, request)
}

#[test]
fn extraction_preserves_drawn_internal_and_boundary_connections_and_board() {
    let (source, graphics, request) = fixture();
    let before = serde_json::to_value(&source).unwrap();
    let (candidate, preview) = prepare(&source, &request, &graphics).unwrap();
    assert_eq!(serde_json::to_value(&source).unwrap(), before);
    assert_eq!(preview.split_wires, 1);
    assert_eq!(preview.remapped_board_parts, 3);
    assert_eq!(preview.verified_pin_nets, 4);
    let child = &candidate.schematic.modules["child"];
    assert!(child.layout.label_mirrors.contains("netlabel:1:LOCAL"));
    assert_eq!(
        child.layout.wires.iter().find(|w| w.id == "internal"),
        source
            .schematic
            .layout
            .wires
            .iter()
            .find(|w| w.id == "internal")
    );
    for (old, new) in source.board.parts.iter().zip(&candidate.board.parts) {
        assert_eq!(
            (old.x, old.y, old.rotation, old.flipped),
            (new.x, new.y, new.rotation, new.flipped)
        );
        assert_eq!(old.id, new.id);
    }
    let mut reload: Project =
        serde_json::from_value(serde_json::to_value(&candidate).unwrap()).unwrap();
    migrate::freeze_wires(&mut reload, &graphics);
    refresh_geometric_nets(&mut reload, &graphics);
    assert_eq!(
        pin_nets(&candidate, &BTreeMap::new()),
        pin_nets(&reload, &BTreeMap::new())
    );
    assert_eq!(
        serde_json::to_value(&candidate.board).unwrap(),
        serde_json::to_value(&reload.board).unwrap()
    );
    // The next ordinary edit/recalculation must not resurrect parent wires.
    assert_eq!(
        serde_json::to_value(&candidate.schematic).unwrap(),
        serde_json::to_value(&reload.schematic).unwrap()
    );
}

#[test]
fn extraction_handles_t_junctions_and_preserves_unrelated_crossings() {
    let (mut source, graphics, mut request) = fixture();
    let pins = build_module_sheet(&source, "module-top", &graphics)
        .unwrap()
        .pins;
    let p = |id: &str| {
        let a = pins.iter().find(|p| p.token == format!("{id}:1")).unwrap();
        WirePoint { x: a.x, y: a.y }
    };
    let branch = WirePoint {
        x: (p("a").x + p("b").x) / 2.,
        y: p("a").y,
    };
    source.schematic.layout.wires = vec![
        SchematicWire {
            id: "trunk".into(),
            points: vec![p("a"), p("b")],
        },
        SchematicWire {
            id: "branch".into(),
            points: vec![
                p("c"),
                WirePoint {
                    x: branch.x,
                    y: p("c").y,
                },
                branch,
            ],
        },
    ];
    source
        .schematic
        .layout
        .labels
        .retain(|k, _| k.ends_with(":BUS"));
    source.schematic.layout.label_mirrors.clear();
    source.schematic.synchronize_top_module_from_legacy_view();
    refresh_geometric_nets(&mut source, &graphics);
    request.component_ids = vec!["a".into()];
    let (candidate, _) = prepare(&source, &request, &graphics).unwrap();
    assert_eq!(
        pin_nets(&source, &path_remap(&source, &request).unwrap()),
        pin_nets(&candidate, &BTreeMap::new())
    );
}

#[test]
fn extraction_fingerprint_covers_selection_source_and_symbols() {
    let (source, mut graphics, mut request) = fixture();
    let original = fingerprint(&source, &request, &graphics);
    request.expected_fingerprint = Some(original.clone());
    assert_eq!(original, fingerprint(&source, &request, &graphics));
    request.module_name.push('x');
    assert_ne!(original, fingerprint(&source, &request, &graphics));
    request.module_name.pop();
    graphics.get_mut("pin").unwrap().pins[0].x += 1.;
    assert_ne!(original, fingerprint(&source, &request, &graphics));
}

fn test_state() -> crate::AppState {
    let root = std::env::temp_dir().join(format!(
        "air-eda-extraction-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    crate::AppState::new(
        crate::LibraryPaths::new(root.join("library")),
        String::new(),
        std::sync::Arc::new(crate::ProjectDb::open(&root.join("projects.sqlite")).unwrap()),
    )
}

#[tokio::test]
async fn extraction_apply_guards_stale_preview_and_undo_redo_is_exact() {
    use axum::{extract::Path, response::IntoResponse};
    let (mut project, _, mut request) = fixture();
    let state = test_state();
    let graphics = super::super::symbols::project_symbol_graphics(&state, &project);
    let before = serde_json::to_value(&project).unwrap();
    let changeset = |r: ModuleExtractionRequest| ChangeSet {
        id: "extract-test".into(),
        author: "test".into(),
        created_at: String::new(),
        rationale: None,
        operations: vec![ChangeSetOperation::ExtractModule { request: r }],
    };
    let id = project.id.clone();
    assert!(super::super::apply_changeset_to_project(
        &state,
        &id,
        &mut project,
        &changeset(request.clone())
    )
    .await
    .unwrap_err()
    .contains("missing or stale"));
    assert_eq!(before, serde_json::to_value(&project).unwrap());
    let (_, preview) = prepare(&project, &request, &graphics).unwrap();
    request.expected_fingerprint = Some(preview.source_fingerprint);
    project.name.push('!');
    let stale_source = serde_json::to_value(&project).unwrap();
    assert!(super::super::apply_changeset_to_project(
        &state,
        &id,
        &mut project,
        &changeset(request.clone())
    )
    .await
    .unwrap_err()
    .contains("missing or stale"));
    assert_eq!(stale_source, serde_json::to_value(&project).unwrap());
    project.name.pop();
    super::super::apply_changeset_to_project(&state, &id, &mut project, &changeset(request))
        .await
        .unwrap();
    let accepted = serde_json::to_value(&project).unwrap();
    state.projects.write().await.insert(id.clone(), project);
    let response = super::super::undo_project(Path(id.clone()), crate::auth::State(state.clone()))
        .await
        .into_response();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    assert_eq!(
        before,
        serde_json::to_value(&state.projects.read().await[&id]).unwrap()
    );
    let response = super::super::redo_project(Path(id.clone()), crate::auth::State(state.clone()))
        .await
        .into_response();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    assert_eq!(
        accepted,
        serde_json::to_value(&state.projects.read().await[&id]).unwrap()
    );
    assert_eq!(
        accepted,
        serde_json::to_value(state.project_db.get(&id).unwrap().unwrap()).unwrap()
    );
}

#[test]
fn extraction_repeated_and_nested_with_reviewed_ports_keeps_board_sync_identity() {
    let (source, graphics, mut request) = fixture();
    request.component_ids = vec!["a".into()];
    request.port_types.insert(
        "BUS".into(),
        core_rs::extraction::ExtractionPortType {
            direction: PortDirection::Input,
            signal_type: SignalType::Digital,
        },
    );
    let (first, preview) = prepare(&source, &request, &graphics).unwrap();
    assert!(matches!(
        preview.structure.boundary_nets[0].port.signal_type,
        SignalType::Digital
    ));
    request.parent_module_id = "child".into();
    request.module_id = "nested".into();
    request.instance_id = "nested1".into();
    let (nested, _) = prepare(&first, &request, &graphics).unwrap();
    assert_eq!(
        nested.board.parts[0]
            .component_path
            .as_ref()
            .unwrap()
            .to_string(),
        "/top/i/child1/i/nested1/c/a"
    );
    let candidates = crate::board::schematic_part_candidates(&nested, &HashMap::new());
    let sync = crate::board::reconcile_board_parts(
        &nested.board.parts,
        &candidates,
        crate::board::PartSyncStrategy::Replace,
    );
    assert_eq!(sync.added, 0);
    assert!(sync.removed.is_empty());
    for old in &nested.board.parts {
        let new = sync.parts.iter().find(|p| p.id == old.id).unwrap();
        assert_eq!(
            (old.x, old.y, old.rotation, old.flipped),
            (new.x, new.y, new.rotation, new.flipped)
        );
        assert_eq!(
            old.component_path,
            new.component_path
                .as_ref()
                .filter(|_| old.component_path.is_some())
                .cloned()
        );
    }
}

/// Opt-in audit of a private snapshot: never loads or writes a live database.
/// AIR_EDA_EXTRACTION_SNAPSHOT=/absolute/project.json cargo test -p api-rs
/// audit_private_extraction_snapshot -- --ignored --nocapture
#[test]
#[ignore]
fn audit_private_extraction_snapshot() {
    let path = std::env::var("AIR_EDA_EXTRACTION_SNAPSHOT").expect("snapshot path");
    let source: Project = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let root =
        std::env::temp_dir().join(format!("air-eda-extraction-audit-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let state = crate::AppState::new(
        crate::LibraryPaths::new(root.join("library")),
        String::new(),
        std::sync::Arc::new(crate::ProjectDb::open(&root.join("projects.sqlite")).unwrap()),
    );
    let graphics = super::super::symbols::project_symbol_graphics(&state, &source);
    let mut baseline = source.clone();
    migrate::freeze_wires(&mut baseline, &graphics);
    refresh_geometric_nets(&mut baseline, &graphics);
    // Snapshot audits include individual parts and a large mixed group, then
    // repeated extraction from the result. No candidates are installed live.
    let ids: Vec<_> = baseline
        .schematic
        .components
        .iter()
        .map(|c| c.id.clone())
        .collect();
    for (index, selection) in [
        vec![ids[0].clone()],
        ids[..27.min(ids.len())].to_vec(),
        ids.clone(),
    ]
    .into_iter()
    .enumerate()
    {
        let request = ModuleExtractionRequest {
            parent_module_id: baseline.schematic.top_module_id.clone(),
            component_ids: selection,
            module_id: format!("audit-{index}"),
            module_name: "Audit".into(),
            instance_id: format!("audit-{index}"),
            instance_refdes: format!("M_AUDIT{index}"),
            expected_fingerprint: None,
            port_types: BTreeMap::new(),
        };
        let (mut candidate, preview) = prepare(&baseline, &request, &graphics).unwrap();
        let expected = pin_nets(&candidate, &BTreeMap::new());
        candidate = serde_json::from_slice(&serde_json::to_vec(&candidate).unwrap()).unwrap();
        migrate::freeze_wires(&mut candidate, &graphics);
        refresh_geometric_nets(&mut candidate, &graphics);
        assert_eq!(expected, pin_nets(&candidate, &BTreeMap::new()));
        println!("{}", serde_json::to_string(&preview).unwrap());
    }
    // Exercise four successive cuts (27/37/22/21 on the reported board),
    // including parents which already contain ports and child instances.
    let mut cumulative = baseline;
    let mut offset = 0;
    for (index, count) in [27, 37, 22, 21].into_iter().enumerate() {
        if offset >= ids.len() {
            break;
        }
        let end = (offset + count).min(ids.len());
        let request = ModuleExtractionRequest {
            parent_module_id: cumulative.schematic.top_module_id.clone(),
            component_ids: ids[offset..end].to_vec(),
            module_id: format!("sequential-{index}"),
            module_name: format!("Group {index}"),
            instance_id: format!("sequential-{index}"),
            instance_refdes: format!("M_SEQ{index}"),
            expected_fingerprint: None,
            port_types: BTreeMap::new(),
        };
        let (candidate, preview) = prepare(&cumulative, &request, &graphics).unwrap();
        cumulative = serde_json::from_slice(&serde_json::to_vec(&candidate).unwrap()).unwrap();
        migrate::freeze_wires(&mut cumulative, &graphics);
        refresh_geometric_nets(&mut cumulative, &graphics);
        assert_eq!(
            pin_nets(&candidate, &BTreeMap::new()),
            pin_nets(&cumulative, &BTreeMap::new())
        );
        println!(
            "Sequential {}: pins {}, board parts {}",
            index, preview.verified_pin_nets, preview.remapped_board_parts
        );
        offset = end;
    }
    let mut sheet_counts = BTreeMap::<String, usize>::new();
    for module in cumulative.schematic.modules.values() {
        let mut sheet = build_module_sheet(&cumulative, &module.id, &graphics).unwrap();
        let hierarchy =
            build_module_hierarchy_sheet(&cumulative, &module.id, &graphics, SCHEMATIC_WIDTH);
        prepare_sheet_for_review(&mut sheet, module, hierarchy.as_ref());
        for issue in crate::sheet::check::run_sheet_check(&sheet) {
            *sheet_counts.entry(issue.code).or_default() += 1;
        }
    }
    println!("Sequential sheet issues: {sheet_counts:?}");
}
