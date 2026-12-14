use crate::common::connectivity::board_connectivity;
use crate::common::drc::{board_manufacturing_drc, board_manufacturing_drc_with_connectivity};
use crate::common::footprint::resolve_board_pads;
use crate::kicad_symbol::{SymbolGraphic, SymbolPin};
use crate::sheet::{build_module_sheet, build_sheet, connectivity::persisted_nets, router::Point};
use crate::ComponentFootprint;
use std::collections::{BTreeSet, HashMap};

use super::*;
use crate::{FootprintBody, FootprintModel, FootprintPad};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preview_worker_timeout_and_future_drop_cancel_only_their_own_job() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use std::time::Duration;

    let stopped = Arc::new(AtomicBool::new(false));
    let stopped_worker = stopped.clone();
    let timeout_result = run_preview_worker(Duration::from_millis(50), move |cancel| {
        while !cancel.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        stopped_worker.store(true, Ordering::SeqCst);
    })
    .await;
    assert!(matches!(timeout_result, Err(PreviewWorkerError::TimedOut)));
    tokio::time::timeout(Duration::from_secs(2), async {
        while !stopped.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("timed out worker did not observe cancellation");

    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let disconnected_stopped = Arc::new(AtomicBool::new(false));
    let observed = disconnected_stopped.clone();
    let disconnected = tokio::spawn(run_preview_worker(Duration::from_secs(2), move |cancel| {
        let _ = started_tx.send(());
        while !cancel.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        observed.store(true, Ordering::SeqCst);
    }));
    started_rx.await.expect("worker did not start");
    let independent = run_preview_worker(Duration::from_secs(1), |cancel| {
        assert!(!cancel.load(Ordering::SeqCst));
        42
    })
    .await
    .expect("independent worker should finish");
    assert_eq!(independent, 42);
    disconnected.abort();
    let _ = disconnected.await;
    tokio::time::timeout(Duration::from_secs(2), async {
        while !disconnected_stopped.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("disconnected worker did not observe cancellation");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preview_worker_detects_http_client_disconnect() {
    use std::io::Write;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use std::time::Duration;
    let started = Arc::new(AtomicBool::new(false));
    let stopped = Arc::new(AtomicBool::new(false));
    let shared_started = started.clone();
    let shared_stopped = stopped.clone();
    let app = axum::Router::new().route(
        "/preview-test",
        axum::routing::get(move || {
            let started = shared_started.clone();
            let stopped = shared_stopped.clone();
            async move {
                let _ = run_preview_worker(Duration::from_millis(800), move |cancel| {
                    started.store(true, Ordering::SeqCst);
                    while !cancel.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    stopped.store(true, Ordering::SeqCst);
                })
                .await;
                "done"
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut socket = std::net::TcpStream::connect(addr).unwrap();
    write!(
        socket,
        "GET /preview-test HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !started.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    drop(socket);
    let early = tokio::time::timeout(Duration::from_millis(300), async {
        while !stopped.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .is_ok();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !stopped.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    server.abort();
    assert!(
        early,
        "HTTP disconnect did not drop handler before its deadline"
    );
}

#[test]
fn a_branch_wire_turns_away_from_the_wire_and_pins_it_would_run_along() {
    let pin = |token: &str, x: f64, y: f64| crate::sheet::SheetPin {
        token: token.to_string(),
        x,
        y,
    };
    let pins = vec![
        pin("cmp-1:2", 520.0, 320.0),
        pin("cmp-2:1", 1080.0, 600.0),
        pin("cmp-2:2", 1080.0, 660.0),
    ];
    let layout = SchematicLayout {
        wires: vec![SchematicWire {
            id: "wire-1".to_string(),
            points: vec![
                WirePoint { x: 520.0, y: 320.0 },
                WirePoint {
                    x: 1080.0,
                    y: 320.0,
                },
                WirePoint {
                    x: 1080.0,
                    y: 600.0,
                },
            ],
        }],
        ..SchematicLayout::default()
    };
    // Horizontal-first would lie along wire-1 and run over cmp-2:1 on the
    // way to cmp-2:2; vertical-first leaves a clean T at the start.
    let route = canonicalize_wire_clear_of_sheet(
        &[
            Point { x: 560.0, y: 320.0 },
            Point {
                x: 1080.0,
                y: 660.0,
            },
        ],
        &pins,
        &layout,
    );
    assert_eq!(
        route,
        vec![
            Point { x: 560.0, y: 320.0 },
            Point { x: 560.0, y: 660.0 },
            Point {
                x: 1080.0,
                y: 660.0
            },
        ]
    );

    // With nothing in the way the usual elbow stands.
    let clear = canonicalize_wire_clear_of_sheet(
        &[Point { x: 0.0, y: 0.0 }, Point { x: 200.0, y: 100.0 }],
        &[],
        &SchematicLayout::default(),
    );
    assert_eq!(clear[1], Point { x: 200.0, y: 0.0 });
}

fn preview_changeset(operations: Vec<ChangeSetOperation>) -> ChangeSet {
    ChangeSet {
        id: "preview".into(),
        author: "test".into(),
        operations,
        rationale: None,
        created_at: String::new(),
    }
}

fn placed_part() -> BoardPart {
    BoardPart {
        lock: None,
        id: "part-1".into(),
        component_id: "component-1".into(),
        component_path: None,
        source_key: None,
        refdes: "U1".into(),
        footprint_ref: "missing-footprint".into(),
        x: 10.0,
        y: 20.0,
        layer: "front".into(),
        rotation: 0.0,
        flipped: false,
    }
}

fn move_preview_fixture() -> (Project, HashMap<String, ComponentFootprint>) {
    let mut project = Project::new("preview-move");
    project.schematic.components.push(Component {
        id: "component-1".into(),
        refdes: "U1".into(),
        value: "test".into(),
        footprint_ref: Some("TEST".into()),
        symbol_ref: None,
    });
    project.schematic.nets.push(Net {
        name: "NET".into(),
        pins: vec!["component-1:1".into()],
    });
    project.schematic.synchronize_top_module_from_legacy_view();
    let mut part = placed_part();
    part.footprint_ref = "TEST".into();
    part.source_key = Some("component-1@0".into());
    project.board.parts.push(part);
    let pad = FootprintPad {
        pin: "1".into(),
        x: 0.0,
        y: 0.0,
        width: 8.0,
        height: 8.0,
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
    let library = HashMap::from([(
        "test".into(),
        ComponentFootprint {
            footprint_ref: Some("TEST".into()),
            footprint_model: Some(FootprintModel {
                width: 10.0,
                height: 10.0,
                body: FootprintBody {
                    x: 0.0,
                    y: 0.0,
                    width: 10.0,
                    height: 10.0,
                    round: None,
                },
                pads: vec![pad],
                silk: vec![],
            }),
            ..Default::default()
        },
    )]);
    (project, library)
}

fn connectivity_reuse_fixture(count: usize) -> (Project, HashMap<String, ComponentFootprint>) {
    let (mut project, mut library) = move_preview_fixture();
    let model = library
        .get_mut("test")
        .unwrap()
        .footprint_model
        .as_mut()
        .unwrap();
    let mut pad = model.pads[0].clone();
    pad.pin = "2".into();
    pad.x = 20.0;
    model.pads.push(pad);
    let component = project.schematic.components[0].clone();
    let part = project.board.parts[0].clone();
    project.schematic.components.clear();
    project.schematic.nets.clear();
    project.board.parts.clear();
    for i in 0..count {
        let mut component = component.clone();
        component.id = format!("component-{i}");
        component.refdes = format!("U{i}");
        let mut part = part.clone();
        part.id = format!("part-{i}");
        part.component_id = component.id.clone();
        part.source_key = Some(format!("{}@0", component.id));
        part.refdes = component.refdes.clone();
        part.x += 80.0 * i as f64;
        project.schematic.nets.push(Net {
            name: format!("NET{i:02}"),
            pins: vec![format!("{}:1", component.id), format!("{}:2", component.id)],
        });
        project.schematic.components.push(component);
        project.board.parts.push(part);
    }
    project.schematic.synchronize_top_module_from_legacy_view();
    (project, library)
}

fn connect_reuse_fixture(project: &mut Project, library: &HashMap<String, ComponentFootprint>) {
    let pads: Vec<_> = resolve_board_pads(project, library)
        .into_iter()
        .filter(|p| p.net.as_deref() == Some("NET00"))
        .collect();
    assert_eq!(pads.len(), 2);
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "reconnect".into(),
        net_name: Some("NET00".into()),
        layer: "front_copper".into(),
        width: project.design_rules.min_track_width,
        x1: pads[0].cx,
        y1: pads[0].cy,
        x2: pads[1].cx,
        y2: pads[1].cy,
    });
}

fn assert_reused_manufacturing_matches(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<ValidationIssue> {
    let connectivity = board_connectivity(project, library);
    let reused = board_manufacturing_drc_with_connectivity(project, library, &connectivity);
    assert_eq!(
        serde_json::to_value(&reused).unwrap(),
        serde_json::to_value(board_manufacturing_drc(project, library)).unwrap()
    );
    reused
}

#[test]
fn connectivity_reuse_recomputes_after_copper_and_placement_changes() {
    let (mut project, library) = connectivity_reuse_fixture(1);
    let unrouted = |issues: Vec<ValidationIssue>| {
        issues
            .into_iter()
            .filter(|i| i.code == "BOARD_NET_UNROUTED")
            .count()
    };
    assert_eq!(
        unrouted(assert_reused_manufacturing_matches(&project, &library)),
        1
    );
    connect_reuse_fixture(&mut project, &library);
    assert_eq!(
        unrouted(assert_reused_manufacturing_matches(&project, &library)),
        0
    );
    let before = project.clone();
    let cs = preview_changeset(vec![ChangeSetOperation::MovePart {
        part_id: "part-0".into(),
        x: None,
        y: Some(100.0),
        rotation: None,
        flipped: None,
        layer: None,
    }]);
    let preview =
        preview_board_changeset_for_project(&project, &library, std::path::Path::new("."), &cs)
            .unwrap();
    assert!(!preview.safe_to_apply);
    assert_eq!(
        preview.affected_nets[0]
            .before
            .as_ref()
            .unwrap()
            .connected_segments,
        1
    );
    assert_eq!(
        preview.affected_nets[0]
            .after
            .as_ref()
            .unwrap()
            .connected_segments,
        0
    );
    assert_eq!(
        serde_json::to_value(&project).unwrap(),
        serde_json::to_value(before).unwrap()
    );
    apply_changeset(&mut project, &cs).unwrap();
    assert_eq!(
        unrouted(assert_reused_manufacturing_matches(&project, &library)),
        1
    );
}

#[test]
fn moving_an_unrouted_part_reports_the_changed_marker_without_blocking() {
    let (project, library) = connectivity_reuse_fixture(1);
    let cs = preview_changeset(vec![ChangeSetOperation::MovePart {
        part_id: "part-0".into(),
        x: Some(100.0),
        y: Some(100.0),
        rotation: None,
        flipped: None,
        layer: None,
    }]);
    let preview =
        preview_board_changeset_for_project(&project, &library, std::path::Path::new("."), &cs)
            .unwrap();
    assert!(
        preview
            .new_issues
            .iter()
            .any(|issue| issue.code == "BOARD_NET_UNROUTED"),
        "{preview:?}"
    );
    assert!(preview
        .regression_issues
        .iter()
        .all(|issue| issue.code != "BOARD_NET_UNROUTED"));
    assert!(preview.safe_to_apply, "{preview:?}");
    assert_eq!(
        preview.affected_nets[0]
            .before
            .as_ref()
            .unwrap()
            .connected_segments,
        0
    );
    assert_eq!(
        preview.affected_nets[0]
            .after
            .as_ref()
            .unwrap()
            .connected_segments,
        0
    );
}

#[test]
fn connectivity_reuse_preserves_unrouted_cap_and_promoted_issue() {
    let (mut project, library) = connectivity_reuse_fixture(41);
    let names = |issues: Vec<ValidationIssue>| {
        issues
            .into_iter()
            .filter(|i| i.code == "BOARD_NET_UNROUTED")
            .map(|i| i.location.unwrap().net_name.unwrap())
            .collect::<Vec<_>>()
    };
    let before = names(assert_reused_manufacturing_matches(&project, &library));
    assert_eq!(before.len(), 40);
    assert!(before.contains(&"NET00".to_string()) && !before.contains(&"NET40".to_string()));
    connect_reuse_fixture(&mut project, &library);
    let after = names(assert_reused_manufacturing_matches(&project, &library));
    assert_eq!(after.len(), 40);
    assert!(!after.contains(&"NET00".to_string()) && after.contains(&"NET40".to_string()));
}

fn unrouted_issue(message: &str) -> ValidationIssue {
    ValidationIssue {
        detail: None,
        code: "BOARD_NET_UNROUTED".into(),
        severity: ValidationSeverity::Error,
        message: message.into(),
        hint: None,
        location: Some(IssueLocation::net(
            message.split_whitespace().next().unwrap(),
        )),
    }
}

#[test]
fn preview_connectivity_gate_finds_foreign_zone_net_beyond_issue_cap() {
    use crate::common::connectivity::NetProgress;
    let mut before: Vec<_> = (0..45)
        .map(|i| NetProgress {
            net_name: format!("NET{i:02}"),
            required_segments: 1,
            connected_segments: 0,
            completion: 0.0,
        })
        .collect();
    before.push(NetProgress {
        net_name: "SW_1V2".into(),
        required_segments: 3,
        connected_segments: 3,
        completion: 1.0,
    });
    let mut after = before.clone();
    after[0].connected_segments = 1;
    after[0].completion = 1.0;
    let last = after.last_mut().unwrap();
    last.connected_segments = 2;
    last.completion = 2.0 / 3.0;
    let issues = preview_connectivity_regressions(&before, &after);
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].code, "BOARD_CONNECTIVITY_REGRESSION");
    assert_eq!(
        issues[0].location.as_ref().unwrap().net_name.as_deref(),
        Some("SW_1V2")
    );
    assert!(preview_connectivity_regressions(&before, &before).is_empty());
}

fn progress(before: f64, after: f64) -> AffectedNetPreview {
    AffectedNetPreview {
        net_name: "NET".into(),
        retired_copper_net: false,
        before: Some(crate::common::connectivity::NetProgress {
            net_name: "NET".into(),
            required_segments: 2,
            connected_segments: (before * 2.0) as usize,
            completion: before,
        }),
        after: Some(crate::common::connectivity::NetProgress {
            net_name: "NET".into(),
            required_segments: 2,
            connected_segments: (after * 2.0) as usize,
            completion: after,
        }),
        remaining_open_connections: Vec::new(),
    }
}

fn net_progress(name: &str, completion: f64) -> crate::common::connectivity::NetProgress {
    crate::common::connectivity::NetProgress {
        net_name: name.into(),
        required_segments: 2,
        connected_segments: (completion * 2.0) as usize,
        completion,
    }
}

#[test]
fn new_placement_only_updates_an_existing_unrouted_net_when_progress_is_preserved() {
    use crate::common::connectivity::NetProgress;
    let issue = unrouted_issue("NET 0/3");
    let old = NetProgress {
        net_name: "NET".into(),
        required_segments: 2,
        connected_segments: 0,
        completion: 0.0,
    };
    let mut new = NetProgress {
        net_name: "NET".into(),
        required_segments: 3,
        connected_segments: 0,
        completion: 0.0,
    };
    let nets = BTreeSet::from(["NET".to_string()]);
    assert!(placement_unrouted_update(
        &issue,
        &nets,
        std::slice::from_ref(&old),
        &[new.clone()]
    ));
    assert!(!placement_unrouted_update(
        &issue,
        &BTreeSet::new(),
        std::slice::from_ref(&old),
        &[new.clone()]
    ));
    assert!(!placement_unrouted_update(
        &issue,
        &nets,
        &[],
        &[new.clone()]
    ));
    new.required_segments = 2;
    assert!(!placement_unrouted_update(
        &issue,
        &nets,
        std::slice::from_ref(&old),
        &[new.clone()]
    ));
    new.required_segments = 3;
    let connected_old = NetProgress {
        connected_segments: 1,
        completion: 0.5,
        ..old
    };
    assert!(!placement_unrouted_update(
        &issue,
        &nets,
        &[connected_old],
        &[new]
    ));
    let mut short = issue;
    short.code = "BOARD_SHORT".into();
    assert!(!placement_unrouted_update(&short, &nets, &[], &[]));
}

#[test]
fn preview_allows_unrouted_issue_replacement_only_when_progress_improves() {
    let before = vec![unrouted_issue("NET 0/2")];
    let after = vec![unrouted_issue("NET 1/2")];
    let new = new_issues(&before, &after);
    assert_eq!(new.len(), 1);
    assert!(regression_issues(
        &new,
        &before,
        &after,
        &[progress(0.0, 0.5)],
        &[net_progress("NET", 0.0)],
        &[net_progress("NET", 0.5)]
    )
    .is_empty());
}

#[test]
fn preview_allows_unrouted_cap_churn_when_affected_progress_improves() {
    let before: Vec<_> = (0..40)
        .map(|i| unrouted_issue(&format!("N{i} 0/2")))
        .collect();
    let mut after = before[1..].to_vec();
    after.push(unrouted_issue("N40 0/2"));
    let before_nets: Vec<_> = (0..41)
        .map(|i| net_progress(&format!("N{i}"), 0.0))
        .collect();
    let mut after_nets = before_nets.clone();
    after_nets[0] = net_progress("N0", 1.0);
    let mut completed = progress(0.0, 1.0);
    completed.net_name = "N0".into();
    completed.before = Some(before_nets[0].clone());
    completed.after = Some(after_nets[0].clone());
    let new = new_issues(&before, &after);
    assert_eq!(new.len(), 1);
    assert!(regression_issues(
        &new,
        &before,
        &after,
        &[completed],
        &before_nets,
        &after_nets
    )
    .is_empty());
}

#[test]
fn preview_allows_relocated_unimproved_net_when_another_net_completes() {
    let before = vec![unrouted_issue("NET 0/2"), unrouted_issue("OTHER 0/2")];
    let mut relocated = unrouted_issue("OTHER 0/2");
    relocated.location.as_mut().unwrap().x = Some(100.0);
    let after = vec![relocated];
    let new = new_issues(&before, &after);
    let before_nets = [net_progress("NET", 0.0), net_progress("OTHER", 0.0)];
    let after_nets = [net_progress("NET", 1.0), net_progress("OTHER", 0.0)];
    assert_eq!(
        regression_issues(
            &new,
            &before,
            &after,
            &[progress(0.0, 1.0)],
            &before_nets,
            &after_nets
        )
        .len(),
        0
    );
}

#[test]
fn preview_allows_new_unrouted_net_when_another_net_completes() {
    let before = vec![unrouted_issue("NET 0/2")];
    let after = vec![unrouted_issue("NEW 0/2")];
    let new = new_issues(&before, &after);
    let before_nets = [net_progress("NET", 0.0)];
    let after_nets = [net_progress("NET", 1.0), net_progress("NEW", 0.0)];
    assert_eq!(
        regression_issues(
            &new,
            &before,
            &after,
            &[progress(0.0, 1.0)],
            &before_nets,
            &after_nets
        )
        .len(),
        0
    );
}

#[test]
fn unrouted_issue_is_not_itself_a_regression_when_progress_decreases() {
    let before = vec![unrouted_issue("NET 1/2")];
    let after = vec![unrouted_issue("NET 0/2")];
    let new = new_issues(&before, &after);
    assert_eq!(new.len(), 1);
    assert_eq!(
        regression_issues(
            &new,
            &before,
            &after,
            &[progress(0.5, 0.0)],
            &[net_progress("NET", 0.5)],
            &[net_progress("NET", 0.0)]
        )
        .len(),
        0
    );
}

#[test]
fn preview_connectivity_drop_is_unsafe_even_without_new_issue() {
    assert!(!connectivity_non_regressing(&[progress(0.5, 0.0)]));
    assert!(connectivity_non_regressing(&[progress(0.5, 0.5)]));
}

#[test]
fn preview_allows_only_complete_removal_of_orphan_copper() {
    let mut before = Project::default();
    before.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "obsolete".into(),
        net_name: Some("OLD".into()),
        layer: "front_copper".into(),
        width: 2.0,
        x1: 10.0,
        y1: 10.0,
        x2: 20.0,
        y2: 10.0,
    });
    let mut after = before.clone();
    assert!(!fully_removed_orphan_copper(&before, &after, "OLD"));
    after.board.traces.clear();
    assert!(fully_removed_orphan_copper(&before, &after, "OLD"));
    assert!(!fully_removed_orphan_copper(&after, &before, "OLD"));
    assert!(!fully_removed_orphan_copper(&after, &after, "OLD"));
    let mut absent = progress(0.0, 0.0);
    absent.before = None;
    absent.after = None;
    assert!(!connectivity_non_regressing(&[absent]));
    let retired = AffectedNetPreview {
        net_name: "OLD".into(),
        before: None,
        after: None,
        retired_copper_net: true,
        remaining_open_connections: vec![],
    };
    let exposed = unrouted_issue("HIDDEN 0/2");
    assert!(regression_issues(
        std::slice::from_ref(&exposed),
        &[],
        std::slice::from_ref(&exposed),
        &[progress(0.0, 1.0), retired],
        &[net_progress("NET", 0.0), net_progress("HIDDEN", 0.0)],
        &[net_progress("NET", 1.0), net_progress("HIDDEN", 0.0)],
    )
    .is_empty());
}

#[test]
fn move_part_preview_validates_fields_without_mutating_the_project() {
    let mut project = Project::default();
    project.board.parts.push(placed_part());
    let valid = preview_changeset(vec![ChangeSetOperation::MovePart {
        part_id: "part-1".into(),
        x: Some(30.0),
        y: None,
        rotation: None,
        flipped: None,
        layer: Some("back".into()),
    }]);
    guard_preview_operations(&project, &valid).unwrap();
    let mut candidate = project.clone();
    apply_changeset(&mut candidate, &valid).unwrap();
    assert_eq!(project.board.parts[0].x, 10.0);
    assert_eq!(candidate.board.parts[0].x, 30.0);
    assert_eq!(candidate.board.parts[0].layer, "back");

    for operation in [
        ChangeSetOperation::MovePart {
            part_id: "missing".into(),
            x: Some(1.0),
            y: None,
            rotation: None,
            flipped: None,
            layer: None,
        },
        ChangeSetOperation::MovePart {
            part_id: "part-1".into(),
            x: None,
            y: None,
            rotation: None,
            flipped: None,
            layer: None,
        },
        ChangeSetOperation::MovePart {
            part_id: "part-1".into(),
            x: Some(f64::NAN),
            y: None,
            rotation: None,
            flipped: None,
            layer: None,
        },
        ChangeSetOperation::MovePart {
            part_id: "part-1".into(),
            x: None,
            y: None,
            rotation: None,
            flipped: None,
            layer: Some("in1_copper".into()),
        },
    ] {
        assert!(guard_preview_operations(&project, &preview_changeset(vec![operation])).is_err());
    }
}

#[test]
fn move_part_preview_is_clone_only_and_reports_part_pad_nets() {
    let (project, library) = move_preview_fixture();
    let changeset = preview_changeset(vec![ChangeSetOperation::MovePart {
        part_id: "part-1".into(),
        x: Some(30.0),
        y: None,
        rotation: None,
        flipped: None,
        layer: None,
    }]);
    let preview = preview_board_changeset_for_project(
        &project,
        &library,
        std::path::Path::new("."),
        &changeset,
    )
    .unwrap();
    assert!(preview.would_apply);
    assert!(preview.safe_to_apply);
    assert_eq!(preview.affected_nets.len(), 1);
    assert_eq!(preview.affected_nets[0].net_name, "NET");
    assert_eq!(project.board.parts[0].x, 10.0);
}

fn preview_zone(id: &str, outline: Vec<[f64; 2]>) -> BoardZone {
    BoardZone {
        id: id.into(),
        layer: "front_copper".into(),
        net_name: "NET".into(),
        outline,
        clearance: 2.5,
        edge_clearance: 2.5,
        thermal_relief: true,
        spoke_width: 2.5,
    }
}

fn zone_preview_project() -> Project {
    let mut project = Project::default();
    let corners = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
    project.board.traces = (0..corners.len())
        .map(|index| BoardTrace {
            bulge: 0.0,
            id: format!("edge-{index}"),
            layer: "board_outline".into(),
            width: 0.0,
            net_name: None,
            x1: corners[index][0],
            y1: corners[index][1],
            x2: corners[(index + 1) % corners.len()][0],
            y2: corners[(index + 1) % corners.len()][1],
        })
        .collect();
    project
}

fn outline_replacement(project: &Project, points: &[[f64; 2]]) -> Vec<ChangeSetOperation> {
    let mut operations: Vec<_> = project
        .board
        .traces
        .iter()
        .filter(|t| t.layer == "board_outline")
        .map(|t| ChangeSetOperation::RemoveTrace {
            trace_id: t.id.clone(),
        })
        .collect();
    operations.extend(points.iter().enumerate().map(|(i, a)| {
        let b = points[(i + 1) % points.len()];
        ChangeSetOperation::AddTrace {
            trace: BoardTrace {
                bulge: 0.0,
                id: format!("new-edge-{i}"),
                layer: "board_outline".into(),
                net_name: None,
                width: 0.5,
                x1: a[0],
                y1: a[1],
                x2: b[0],
                y2: b[1],
            },
        }
    }));
    operations
}

#[test]
fn atomic_outline_preview_uses_final_bounds_and_preserves_source() {
    let (mut project, library) = move_preview_fixture();
    project.board.traces = zone_preview_project().board.traces;
    let saved = serde_json::to_value(&project).unwrap();
    let mut operations =
        outline_replacement(&project, &[[0., 0.], [150., 0.], [150., 150.], [0., 150.]]);
    // This pour is outside the OLD 100 x 100 board, but inside the candidate.
    operations.push(ChangeSetOperation::AddBoardZone {
        zone: preview_zone(
            "expanded",
            vec![[110., 110.], [140., 110.], [140., 140.], [110., 140.]],
        ),
    });
    let changeset = preview_changeset(operations);
    guard_preview_operations(&project, &changeset).unwrap();
    let result = preview_board_changeset_for_project(
        &project,
        &library,
        std::path::Path::new("../.."),
        &changeset,
    )
    .unwrap();
    assert!(
        result.safe_to_apply,
        "{}",
        serde_json::to_string(&result).unwrap()
    );
    assert_eq!(result.regression_issue_count, 0);
    assert_eq!(serde_json::to_value(&project).unwrap(), saved);

    let mut with_copper = project.clone();
    with_copper.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "retained".into(),
        layer: "front_copper".into(),
        net_name: Some("NET".into()),
        width: 2.,
        x1: 70.,
        y1: 70.,
        x2: 80.,
        y2: 70.,
    });
    let shrink = preview_changeset(outline_replacement(
        &with_copper,
        &[[0., 0.], [50., 0.], [50., 50.], [0., 50.]],
    ));
    let result = preview_board_changeset_for_project(
        &with_copper,
        &library,
        std::path::Path::new("../.."),
        &shrink,
    )
    .unwrap();
    assert!(!result.safe_to_apply);
    assert!(result.regression_issue_count > 0);
    assert!(result
        .new_issues
        .iter()
        .any(|i| i.code == "BOARD_COPPER_OUTSIDE_OUTLINE"));
}

#[test]
fn atomic_outline_preview_rejects_open_crossed_and_multiple_loops() {
    let project = zone_preview_project();
    let mut open = outline_replacement(&project, &[[0., 0.], [50., 0.], [50., 50.], [0., 50.]]);
    open.pop();
    assert!(guard_preview_operations(&project, &preview_changeset(open)).is_err());
    let crossed = outline_replacement(&project, &[[0., 0.], [60., 50.], [0., 50.], [50., 0.]]);
    assert!(guard_preview_operations(&project, &preview_changeset(crossed)).is_err());
    let mut multiple = outline_replacement(&project, &[[0., 0.], [20., 0.], [20., 20.], [0., 20.]]);
    let extra = outline_replacement(
        &Project::default(),
        &[[30., 30.], [40., 30.], [40., 40.], [30., 40.]],
    );
    multiple.extend(extra);
    assert!(guard_preview_operations(&project, &preview_changeset(multiple)).is_err());
    let mut bad = outline_replacement(&project, &[[0., 0.], [50., 0.], [50., 50.], [0., 50.]]);
    if let ChangeSetOperation::AddTrace { trace } = bad.last_mut().unwrap() {
        trace.net_name = Some("NET".into());
    }
    assert!(guard_preview_operations(&project, &preview_changeset(bad)).is_err());
}

fn diff_pair_preview_project() -> (Project, HashMap<String, ComponentFootprint>) {
    let mut project = Project::new("pair-preview");
    for id in ["p1", "p2", "n1", "n2"] {
        project.schematic.components.push(Component {
            id: id.into(),
            refdes: id.into(),
            value: "test".into(),
            footprint_ref: Some("TEST".into()),
            symbol_ref: None,
        });
    }
    project.schematic.nets.extend([
        Net {
            name: "P".into(),
            pins: vec!["p1:1".into(), "p2:1".into()],
        },
        Net {
            name: "N".into(),
            pins: vec!["n1:1".into(), "n2:1".into()],
        },
    ]);
    project.schematic.synchronize_top_module_from_legacy_view();
    for (id, x, y) in [
        ("p1", 10.0, 10.0),
        ("p2", 30.0, 10.0),
        ("n1", 10.0, 20.0),
        ("n2", 30.0, 20.0),
    ] {
        project.board.parts.push(BoardPart {
            lock: None,
            id: format!("part-{id}"),
            component_id: id.into(),
            component_path: None,
            source_key: Some(format!("{id}@0")),
            refdes: id.into(),
            footprint_ref: "TEST".into(),
            x,
            y,
            layer: "front".into(),
            rotation: 0.0,
            flipped: false,
        });
    }
    project
        .board
        .diff_pair_constraints
        .push(BoardDiffPairConstraint {
            id: "pair".into(),
            plus_net: "P".into(),
            minus_net: "N".into(),
            target_impedance_ohms: 90.0,
            spacing: 2.0,
            max_skew: 3.0,
            length_tolerance: 3.0,
            reference_layer: Some("in1_copper".into()),
        });
    let library = HashMap::from([(
        "test".into(),
        ComponentFootprint {
            footprint_ref: Some("TEST".into()),
            footprint_model: Some(FootprintModel {
                width: 10.0,
                height: 10.0,
                body: FootprintBody {
                    x: 0.0,
                    y: 0.0,
                    width: 10.0,
                    height: 10.0,
                    round: None,
                },
                pads: vec![FootprintPad {
                    pin: "1".into(),
                    x: 0.0,
                    y: 0.0,
                    width: 2.0,
                    height: 2.0,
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
                }],
                silk: vec![],
            }),
            ..Default::default()
        },
    )]);
    project.board.traces.extend([
        BoardTrace {
            bulge: 0.0,
            id: "p-old".into(),
            layer: "front_copper".into(),
            width: 1.5,
            net_name: Some("P".into()),
            x1: 10.0,
            y1: 10.0,
            x2: 30.0,
            y2: 10.0,
        },
        BoardTrace {
            bulge: 0.0,
            id: "n-old".into(),
            layer: "front_copper".into(),
            width: 1.5,
            net_name: Some("N".into()),
            x1: 10.0,
            y1: 20.0,
            x2: 30.0,
            y2: 20.0,
        },
    ]);
    project.board.zones.push(BoardZone {
        id: "gnd-ref".into(),
        layer: "in1_copper".into(),
        net_name: "GND".into(),
        outline: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]],
        clearance: 2.5,
        edge_clearance: 2.5,
        thermal_relief: true,
        spoke_width: 2.5,
    });
    (project, library)
}

#[test]
fn board_preview_returns_metrics_for_clean_multi_net_pair_edit() {
    let (project, library) = diff_pair_preview_project();
    assert_eq!(project.board.diff_pair_constraints.len(), 1);
    let changeset = preview_changeset(vec![
        ChangeSetOperation::RemoveTrace {
            trace_id: "p-old".into(),
        },
        ChangeSetOperation::RemoveTrace {
            trace_id: "n-old".into(),
        },
        ChangeSetOperation::AddTrace {
            trace: BoardTrace {
                bulge: 0.0,
                id: "p-new".into(),
                layer: "front_copper".into(),
                width: 1.5,
                net_name: Some("P".into()),
                x1: 10.0,
                y1: 10.0,
                x2: 30.0,
                y2: 10.0,
            },
        },
        ChangeSetOperation::AddTrace {
            trace: BoardTrace {
                bulge: 0.0,
                id: "n-new".into(),
                layer: "front_copper".into(),
                width: 1.5,
                net_name: Some("N".into()),
                x1: 10.0,
                y1: 20.0,
                x2: 30.0,
                y2: 20.0,
            },
        },
    ]);
    let preview = preview_board_changeset_for_project(
        &project,
        &library,
        std::path::Path::new("."),
        &changeset,
    )
    .unwrap();
    assert_eq!(preview.diff_pair_metrics.len(), 1, "{preview:?}");
    assert!(preview.safe_to_apply, "{preview:?}");
    assert_eq!(preview.diff_pair_metrics[0].constraint_id, "pair");
    assert!(preview.diff_pair_metrics[0].new_signal_issues.is_empty());
}

#[test]
fn board_preview_rejects_new_diff_pair_integrity_issue() {
    let (project, library) = diff_pair_preview_project();
    assert_eq!(project.board.diff_pair_constraints.len(), 1);
    let changeset = preview_changeset(vec![ChangeSetOperation::AddVia {
        via: BoardVia {
            id: "p-only-via".into(),
            x: 20.0,
            y: 10.0,
            diameter: 4.5,
            drill: 2.5,
            net_name: Some("P".into()),
            stack: None,
        },
    }]);
    let preview = preview_board_changeset_for_project(
        &project,
        &library,
        std::path::Path::new("."),
        &changeset,
    )
    .unwrap();
    assert_eq!(preview.diff_pair_metrics.len(), 1, "{preview:?}");
    assert!(!preview.safe_to_apply, "{preview:?}");
    assert!(preview.diff_pair_metrics[0]
        .new_signal_issues
        .iter()
        .any(|issue| issue.code == "SIGPAIR_VIA_COUNT_MISMATCH"));
}

#[test]
fn zone_preview_is_clone_only_and_replace_requires_remove_first() {
    let project = zone_preview_project();
    let library = HashMap::new();
    let add = preview_changeset(vec![ChangeSetOperation::AddBoardZone {
        zone: preview_zone("zone-1", vec![[10.0, 10.0], [20.0, 10.0], [10.0, 20.0]]),
    }]);
    let preview =
        preview_board_changeset_for_project(&project, &library, std::path::Path::new("."), &add)
            .unwrap();
    assert!(preview.would_apply);
    assert!(project.board.zones.is_empty());

    let mut existing = project.clone();
    existing.board.zones.push(preview_zone(
        "zone-1",
        vec![[10.0, 10.0], [20.0, 10.0], [10.0, 20.0]],
    ));
    assert!(guard_preview_board_ids(&existing, &add).is_err());
    let replace = preview_changeset(vec![
        ChangeSetOperation::RemoveBoardZone {
            zone_id: "zone-1".into(),
        },
        ChangeSetOperation::AddBoardZone {
            zone: preview_zone("zone-1", vec![[10.0, 10.0], [30.0, 10.0], [10.0, 30.0]]),
        },
    ]);
    guard_preview_operations(&existing, &replace).unwrap();
    guard_preview_board_ids(&existing, &replace).unwrap();
}

#[test]
fn zone_preview_rejects_non_simple_outline_without_mutating() {
    let project = zone_preview_project();
    let invalid = preview_changeset(vec![ChangeSetOperation::AddBoardZone {
        zone: preview_zone(
            "bow-tie",
            vec![[0.0, 0.0], [10.0, 10.0], [0.0, 10.0], [10.0, 0.0]],
        ),
    }]);
    assert!(guard_preview_operations(&project, &invalid).is_err());
    assert!(project.board.zones.is_empty());
}

#[test]
fn zone_preview_rejects_outside_board_and_nonadjacent_touch() {
    let project = zone_preview_project();
    let outside = preview_changeset(vec![ChangeSetOperation::AddBoardZone {
        zone: preview_zone("outside", vec![[10.0, 10.0], [110.0, 10.0], [10.0, 20.0]]),
    }]);
    assert!(guard_preview_operations(&project, &outside).is_err());
    let touching = preview_changeset(vec![ChangeSetOperation::AddBoardZone {
        zone: preview_zone(
            "touching",
            vec![
                [0.0, 0.0],
                [10.0, 0.0],
                [10.0, 10.0],
                [0.0, 10.0],
                [5.0, 0.0],
            ],
        ),
    }]);
    assert!(guard_preview_operations(&project, &touching).is_err());
    assert!(project.board.zones.is_empty());
}

#[test]
fn move_part_preview_reports_new_part_overlap_without_applying() {
    let (mut project, library) = move_preview_fixture();
    project.schematic.components.push(Component {
        id: "component-2".into(),
        refdes: "U2".into(),
        value: "test".into(),
        footprint_ref: Some("TEST".into()),
        symbol_ref: None,
    });
    project.schematic.synchronize_top_module_from_legacy_view();
    let mut other = placed_part();
    other.id = "part-2".into();
    other.component_id = "component-2".into();
    other.source_key = Some("component-2@0".into());
    other.footprint_ref = "TEST".into();
    other.x = 30.0;
    project.board.parts.push(other);
    let changeset = preview_changeset(vec![ChangeSetOperation::MovePart {
        part_id: "part-1".into(),
        x: Some(30.0),
        y: None,
        rotation: None,
        flipped: None,
        layer: None,
    }]);
    let preview = preview_board_changeset_for_project(
        &project,
        &library,
        std::path::Path::new("."),
        &changeset,
    )
    .unwrap();
    assert!(!preview.safe_to_apply);
    assert!(preview
        .new_issues
        .iter()
        .any(|issue| issue.code == "BOARD_PART_OVERLAP"));
    assert_eq!(project.board.parts[0].x, 10.0);
}

#[test]
fn wire_target_chooses_the_nearest_server_pin_and_honours_exclusion() {
    let pins = vec![
        crate::sheet::SheetPin {
            token: "r1:1".to_string(),
            x: 100.0,
            y: 100.0,
        },
        crate::sheet::SheetPin {
            token: "r1:2".to_string(),
            x: 120.0,
            y: 100.0,
        },
    ];
    let empty = SchematicLayout::default();
    let pin = nearest_wire_target(&pins, &empty, 104.0, 102.0, None, WireTargetPurpose::Wire);
    assert_eq!(pin.kind, "pin");
    assert_eq!(pin.pin.as_deref(), Some("r1:1"));
    let excluded = nearest_wire_target(
        &pins,
        &empty,
        104.0,
        102.0,
        Some("r1:1"),
        WireTargetPurpose::Wire,
    );
    assert_eq!(excluded.kind, "none");

    let layout = SchematicLayout {
        labels: [(
            "netlabel:0:SIG".to_string(),
            WirePoint { x: 200.0, y: 100.0 },
        )]
        .into_iter()
        .collect(),
        wires: vec![SchematicWire {
            id: "wire-1".to_string(),
            points: vec![
                WirePoint { x: 300.0, y: 100.0 },
                WirePoint { x: 500.0, y: 100.0 },
            ],
        }],
        ..Default::default()
    };
    assert_eq!(
        nearest_wire_target(&[], &layout, 202.0, 100.0, None, WireTargetPurpose::Wire).kind,
        "label"
    );
    let wire = nearest_wire_target(&[], &layout, 380.0, 106.0, None, WireTargetPurpose::Wire);
    assert_eq!(wire.kind, "wire");
    assert_eq!(wire.wire_id.as_deref(), Some("wire-1"));
    assert_eq!((wire.x, wire.y), (380.0, 100.0));

    let committed = canonicalize_wire_add_intent(
        &[
            WirePoint { x: 104.0, y: 102.0 },
            WirePoint { x: 380.0, y: 106.0 },
        ],
        &pins,
        &layout,
    );
    assert_eq!((committed[0].x, committed[0].y), (100.0, 100.0));
    let last = committed.last().expect("canonical wire end");
    assert_eq!((last.x, last.y), (380.0, 100.0));

    let hier = nearest_wire_target(
        &pins,
        &empty,
        70.0,
        150.0,
        None,
        WireTargetPurpose::HierLabel,
    );
    assert_eq!(hier.pin.as_deref(), Some("r1:1"));
}

#[test]
fn server_wire_edit_helpers_preserve_endpoints_and_choose_detour_segment() {
    let route = vec![
        Point { x: 0.0, y: 0.0 },
        Point { x: 100.0, y: 0.0 },
        Point { x: 100.0, y: 100.0 },
        Point { x: 200.0, y: 100.0 },
    ];
    let moved = move_wire_segment(&route, 1, 40.0).expect("interior segment moves");
    assert_eq!((moved[0].x, moved[0].y), (0.0, 0.0));
    assert_eq!(
        (moved[moved.len() - 1].x, moved[moved.len() - 1].y),
        (200.0, 100.0)
    );
    assert_eq!(
        nearest_wire_segment(&route, Point { x: 40.0, y: 8.0 }),
        Some(0)
    );
    let detoured = insert_wire_detour(&route, 0, Point { x: 40.0, y: 0.0 }).expect("detour");
    assert!(detoured.len() > route.len());

    let l_shape = vec![
        Point { x: 0.0, y: 0.0 },
        Point { x: 100.0, y: 0.0 },
        Point { x: 100.0, y: 100.0 },
    ];
    let expanded = move_wire_segment(&l_shape, 1, 40.0).expect("three-point bend expands");
    assert_eq!(
        expanded,
        vec![
            Point { x: 0.0, y: 0.0 },
            Point { x: 40.0, y: 0.0 },
            Point { x: 40.0, y: 100.0 },
            Point { x: 100.0, y: 100.0 },
        ]
    );
}

#[test]
fn label_command_realizes_only_a_loose_wire_touching_a_pin_and_label() {
    let pins = vec![crate::sheet::SheetPin {
        token: "r1:1".to_string(),
        x: 0.0,
        y: 0.0,
    }];
    let mut annotations = [(
        "loose".to_string(),
        SheetAnnotation::Wire {
            points: vec![WirePoint { x: 0.0, y: 0.0 }, WirePoint { x: 100.0, y: 0.0 }],
            stroke: StrokeStyle::Solid,
            stroke_width: 1.4,
        },
    )]
    .into_iter()
    .collect();
    let realized = realize_annotation_wires(&mut annotations, &pins, Point { x: 60.0, y: 0.0 });
    assert_eq!(realized.len(), 1);
    assert!(realized[0]
        .iter()
        .any(|point| (point.x, point.y) == (60.0, 0.0)));
    assert!(annotations.is_empty());

    let mut untouched = [(
        "loose".to_string(),
        SheetAnnotation::Wire {
            points: vec![WirePoint { x: 0.0, y: 0.0 }, WirePoint { x: 100.0, y: 0.0 }],
            stroke: StrokeStyle::Solid,
            stroke_width: 1.4,
        },
    )]
    .into_iter()
    .collect();
    assert!(realize_annotation_wires(&mut untouched, &pins, Point { x: 60.0, y: 20.0 }).is_empty());
    assert_eq!(untouched.len(), 1);
}

#[test]
fn hierarchy_response_contains_module_summaries_and_relationships() {
    let mut project = Project {
        id: "project-hierarchy".to_string(),
        name: "Hierarchy".to_string(),
        ..Project::default()
    };
    project.schematic.modules.insert(
        "module-child".to_string(),
        SchematicModule {
            id: "module-child".to_string(),
            name: "Child".to_string(),
            interface_version: 1,
            description: Some("Child module".to_string()),
            ports: vec![],
            components: vec![],
            instances: vec![],
            nets: vec![],
            layout: Default::default(),
        },
    );
    project
        .schematic
        .modules
        .get_mut(&project.schematic.top_module_id)
        .unwrap()
        .instances
        .push(ModuleInstance {
            id: "instance-child".to_string(),
            refdes: "M1".to_string(),
            module_id: "module-child".to_string(),
            expected_interface_version: 1,
            parameters: Default::default(),
        });

    let response = hierarchy_response(&project);
    assert_eq!(response.top_module_id, project.schematic.top_module_id);
    assert!(response
        .modules
        .iter()
        .any(|module| module.id == "module-child"));
    assert_eq!(
        response.instances,
        vec![ModuleInstanceRelationshipDto {
            parent_module_id: IMPLICIT_TOP_MODULE_ID.to_string(),
            instance_id: "instance-child".to_string(),
            refdes: "M1".to_string(),
            module_id: "module-child".to_string(),
            expected_interface_version: 1,
        }]
    );
}

#[test]
fn synchronized_hierarchy_view_includes_flat_top_edits() {
    let mut project = Project {
        id: "project-flat".to_string(),
        name: "Flat".to_string(),
        ..Project::default()
    };
    project.schematic.components.push(Component {
        id: "cmp-r1".to_string(),
        refdes: "R1".to_string(),
        value: "10k".to_string(),
        footprint_ref: Some("R_0603".to_string()),
        symbol_ref: Some("R".to_string()),
    });

    let view = synchronized_hierarchy_view(&project);
    assert_eq!(
        view.schematic.modules[IMPLICIT_TOP_MODULE_ID].components[0].id,
        "cmp-r1"
    );
}

#[test]
fn a_wire_layout_changeset_replaces_stale_pin_membership_from_geometry() {
    fn component(id: &str, refdes: &str) -> Component {
        Component {
            id: id.to_string(),
            refdes: refdes.to_string(),
            value: "10k".to_string(),
            footprint_ref: Some("R_0603".to_string()),
            symbol_ref: Some("Device:R".to_string()),
        }
    }

    let graphic = SymbolGraphic {
        name: "Device:R".to_string(),
        symbol_name: None,
        reference: Some("R".to_string()),
        footprint: None,
        primitives: vec![],
        pins: vec![
            SymbolPin {
                x: -3.81,
                y: 0.0,
                angle: 0.0,
                length: 1.27,
                number: "1".to_string(),
                name: Some("~".to_string()),
                pin_type: None,
            },
            SymbolPin {
                x: 3.81,
                y: 0.0,
                angle: 180.0,
                length: 1.27,
                number: "2".to_string(),
                name: Some("~".to_string()),
                pin_type: None,
            },
        ],
        units: vec![],
    };
    let graphics = HashMap::from([("Device:R".to_string(), graphic)]);
    let mut project = Project {
        id: "geometry-adopt".to_string(),
        name: "Geometry adopt".to_string(),
        ..Project::default()
    };
    project.schematic.components = vec![component("c1", "R1"), component("c2", "R2")];
    project.schematic.nets = vec![
        Net {
            name: "SENSOR_IN".to_string(),
            pins: vec!["c1:2".to_string(), "c2:1".to_string()],
        },
        // This is the stale net membership G3 must remove. It has no
        // corresponding geometry, even though the old netlist says it did.
        Net {
            name: "STALE".to_string(),
            pins: vec!["c1:1".to_string()],
        },
    ];
    project.schematic.layout.components = HashMap::from([
        (
            "c1".to_string(),
            SymbolPlacement {
                x: 0.0,
                y: 0.0,
                rotation: 0.0,
            },
        ),
        (
            "c2".to_string(),
            SymbolPlacement {
                x: 300.0,
                y: 0.0,
                rotation: 0.0,
            },
        ),
    ])
    .into_iter()
    .collect();
    let sheet = build_sheet(&project, &graphics);
    let first = sheet.pin("c1:2").unwrap();
    let second = sheet.pin("c2:1").unwrap();
    let wires = vec![SchematicWire {
        id: "wire-1".to_string(),
        points: vec![
            WirePoint {
                x: first.x,
                y: first.y,
            },
            WirePoint {
                x: second.x,
                y: second.y,
            },
        ],
    }];

    let changeset = ChangeSet {
        id: "store-geometry".to_string(),
        author: "test".to_string(),
        operations: vec![ChangeSetOperation::PatchModuleLayout {
            module_id: IMPLICIT_TOP_MODULE_ID.to_string(),
            components: None,
            instances: None,
            routes: None,
            labels: None,
            label_nets: None,
            label_mirrors: None,
            page: None,
            annotations: None,
            wire_links: None,
            wires: Some(wires),
        }],
        rationale: None,
        created_at: String::new(),
    };
    apply_changeset(&mut project, &changeset).unwrap();

    assert!(refresh_geometric_nets(&mut project, &graphics));
    assert_eq!(
        project.schematic.nets.len(),
        1,
        "the wire is now the only connectivity source"
    );
    assert_eq!(project.schematic.nets[0].name, "SENSOR_IN");
    assert_eq!(
        project.schematic.nets[0].pins,
        vec!["c1:2".to_string(), "c2:1".to_string()]
    );
}

#[test]
fn moving_a_component_follows_only_the_wire_ends_on_its_pins() {
    fn component(id: &str, refdes: &str) -> Component {
        Component {
            id: id.to_string(),
            refdes: refdes.to_string(),
            value: "10k".to_string(),
            footprint_ref: Some("R_0603".to_string()),
            symbol_ref: Some("Device:R".to_string()),
        }
    }

    let graphic = SymbolGraphic {
        name: "Device:R".to_string(),
        symbol_name: None,
        reference: Some("R".to_string()),
        footprint: None,
        primitives: vec![],
        pins: vec![
            SymbolPin {
                x: -3.81,
                y: 0.0,
                angle: 0.0,
                length: 1.27,
                number: "1".to_string(),
                name: Some("~".to_string()),
                pin_type: None,
            },
            SymbolPin {
                x: 3.81,
                y: 0.0,
                angle: 180.0,
                length: 1.27,
                number: "2".to_string(),
                name: Some("~".to_string()),
                pin_type: None,
            },
        ],
        units: vec![],
    };
    let graphics = HashMap::from([("Device:R".to_string(), graphic)]);
    let mut project = Project {
        id: "wire-follow".to_string(),
        name: "Wire follow".to_string(),
        ..Project::default()
    };
    let module_id = project.schematic.top_module_id.clone();
    let initial_placements = std::collections::BTreeMap::from([
        (
            "c1".to_string(),
            SymbolPlacement {
                x: 0.0,
                y: 0.0,
                rotation: 0.0,
            },
        ),
        (
            "c2".to_string(),
            SymbolPlacement {
                x: 300.0,
                y: 0.0,
                rotation: 0.0,
            },
        ),
    ]);
    {
        let module = project.schematic.modules.get_mut(&module_id).unwrap();
        module.components = vec![component("c1", "R1"), component("c2", "R2")];
        module.layout.components = initial_placements.clone();
    }
    let before_sheet = build_module_sheet(&project, &module_id, &graphics).unwrap();
    let start = before_sheet.pin("c1:2").unwrap();
    let end = before_sheet.pin("c2:1").unwrap();
    let middle = WirePoint {
        x: end.x,
        y: start.y,
    };
    project
        .schematic
        .modules
        .get_mut(&module_id)
        .unwrap()
        .layout
        .wires = vec![SchematicWire {
        id: "wire-follow".to_string(),
        points: vec![
            WirePoint {
                x: start.x,
                y: start.y,
            },
            middle,
            WirePoint { x: end.x, y: end.y },
        ],
    }];

    let moved_placements = std::collections::BTreeMap::from([
        (
            "c1".to_string(),
            SymbolPlacement {
                x: 140.0,
                y: 60.0,
                rotation: 0.0,
            },
        ),
        (
            "c2".to_string(),
            SymbolPlacement {
                x: 300.0,
                y: 0.0,
                rotation: 0.0,
            },
        ),
    ]);
    let followed =
        wires_following_component_placements(&project, &module_id, &moved_placements, &graphics)
            .expect("the c1 endpoint follows its moved pin");

    let mut after_project = project.clone();
    after_project
        .schematic
        .modules
        .get_mut(&module_id)
        .unwrap()
        .layout
        .components = moved_placements;
    let after_sheet = build_module_sheet(&after_project, &module_id, &graphics).unwrap();
    let moved_start = after_sheet.pin("c1:2").unwrap();

    assert_eq!(followed[0].points[0].x, moved_start.x);
    assert_eq!(followed[0].points[0].y, moved_start.y);
    assert_eq!(
        followed[0].points[1],
        WirePoint {
            x: middle.x,
            y: moved_start.y
        },
        "one new corner keeps the moved endpoint orthogonal",
    );
    assert_eq!(
        followed[0].points[2], middle,
        "interior vertices are authored shape"
    );
    assert_eq!(
        followed[0].points[3].x, end.x,
        "the fixed part's endpoint stays put"
    );
    assert_eq!(followed[0].points[3].y, end.y);
    assert!(followed[0].points.windows(2).all(|pair| {
        (pair[0].x - pair[1].x).abs() <= 0.5 || (pair[0].y - pair[1].y).abs() <= 0.5
    }));
}

#[test]
fn geometric_nets_keep_l5_pins_split() {
    let nets = hierarchical_nets_from_geometry(vec![
        Net {
            name: "mono".to_string(),
            pins: vec![
                "l5:1".to_string(),
                format!("{MODULE_ENDPOINT_PREFIX}SWITCH"),
            ],
        },
        Net {
            name: "SWITCH_GND".to_string(),
            pins: vec![
                "l5:2".to_string(),
                format!("{MODULE_ENDPOINT_PREFIX}SWITCH_GND"),
            ],
        },
    ]);

    assert_eq!(nets.len(), 2);
    let mono = nets.iter().find(|net| net.name == "mono").unwrap();
    assert!(mono.endpoints.iter().any(|endpoint| matches!(
        endpoint,
        NetEndpoint::ComponentPin { component_id, pin }
            if component_id == "l5" && pin == "1"
    )));
    assert!(!mono.endpoints.iter().any(|endpoint| matches!(
        endpoint,
        NetEndpoint::ComponentPin { component_id, pin }
            if component_id == "l5" && pin == "2"
    )));
    let ground = nets.iter().find(|net| net.name == "SWITCH_GND").unwrap();
    assert!(ground.endpoints.iter().any(|endpoint| matches!(
        endpoint,
        NetEndpoint::ComponentPin { component_id, pin }
            if component_id == "l5" && pin == "2"
    )));
}

#[test]
fn a_wire_touching_a_module_terminal_derives_its_typed_endpoint() {
    let points = vec![
        crate::sheet::SheetPin {
            token: "c1:1".to_string(),
            x: 100.0,
            y: 200.0,
        },
        crate::sheet::SheetPin {
            token: format!("{MODULE_ENDPOINT_PREFIX}SWIO"),
            x: 300.0,
            y: 200.0,
        },
    ];
    let geometric = persisted_nets(
        &points,
        &[SchematicWire {
            id: "terminal-wire".to_string(),
            points: vec![
                WirePoint { x: 100.0, y: 200.0 },
                WirePoint { x: 300.0, y: 200.0 },
            ],
        }],
        &[],
        &[Net {
            name: "SWIO".to_string(),
            pins: vec![format!("{MODULE_ENDPOINT_PREFIX}SWIO")],
        }],
    );
    let nets = hierarchical_nets_from_geometry(geometric);

    assert_eq!(nets.len(), 1);
    assert_eq!(nets[0].name, "SWIO");
    assert!(nets[0].endpoints.iter().any(|endpoint| matches!(
        endpoint,
        NetEndpoint::ComponentPin { component_id, pin }
            if component_id == "c1" && pin == "1"
    )));
    assert!(nets[0].endpoints.iter().any(|endpoint| matches!(
        endpoint,
        NetEndpoint::ModulePort { port_id, .. } if port_id == "SWIO"
    )));
}

#[test]
fn a_wire_touching_an_instance_port_derives_its_typed_endpoint() {
    let points = vec![
        crate::sheet::SheetPin {
            token: "c1:1".to_string(),
            x: 100.0,
            y: 200.0,
        },
        crate::sheet::SheetPin {
            token: format!("{INSTANCE_ENDPOINT_PREFIX}inst-amp:SIG"),
            x: 300.0,
            y: 200.0,
        },
    ];
    let geometric = persisted_nets(
        &points,
        &[SchematicWire {
            id: "instance-wire".to_string(),
            points: vec![
                WirePoint { x: 100.0, y: 200.0 },
                WirePoint { x: 300.0, y: 200.0 },
            ],
        }],
        &[],
        &[Net {
            name: "SIG".to_string(),
            pins: vec![format!("{INSTANCE_ENDPOINT_PREFIX}inst-amp:SIG")],
        }],
    );
    let nets = hierarchical_nets_from_geometry(geometric);

    assert_eq!(nets.len(), 1);
    assert_eq!(nets[0].name, "SIG");
    assert!(nets[0].endpoints.iter().any(|endpoint| matches!(
        endpoint,
        NetEndpoint::InstancePort { instance_id, port_id, .. }
            if instance_id == "inst-amp" && port_id == "SIG"
    )));
}
