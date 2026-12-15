use board_engine_rs::auto_router::length::{
    commit_length_tune_with_settings, preview_length_tune_with_settings, MeanderSettings,
};
use core_rs::{BoardTrace, Project};

fn line() -> BoardTrace {
    BoardTrace {
        id: "span".into(),
        layer: "front_copper".into(),
        net_name: Some("DQ0".into()),
        width: 2.,
        x1: 0.,
        y1: 0.,
        x2: 340.,
        y2: 0.,
        bulge: 0.,
    }
}
fn settings(start: [f64; 2]) -> MeanderSettings {
    MeanderSettings {
        start: Some(start),
        ..Default::default()
    }
}

#[test]
fn reverse_drag_only_changes_selected_interval() {
    let mut p = Project::default();
    p.board.traces.push(BoardTrace {
        net_name: None,
        ..line()
    });
    let (run, g) = commit_length_tune_with_settings(
        &mut p,
        (80., -8.),
        "span",
        0.,
        0.,
        settings([180., 1.]),
        &Default::default(),
    )
    .unwrap();
    assert_eq!((run.run.x0, run.run.x1), (180., 80.));
    assert!(g.teeth > 1 && g.points.iter().all(|&(x, _)| (80.0..=180.0).contains(&x)));
    assert!(g.points[1].1 < 0.);
    assert!(p.board.traces.iter().all(|t| t.net_name.is_none()));
    for x in [0., 340.] {
        assert!(p
            .board
            .traces
            .iter()
            .any(|t| t.bulge == 0. && (t.x1 == x || t.x2 == x)));
    }
}

#[test]
fn bezier_span_keeps_tangency_exact_joins_and_length() {
    let mut p = Project::default();
    let mut chain = route_preview_rs::bezier::cubic(
        &line(),
        [(0., 0.), (112., 102.), (228., -102.), (340., 0.)],
    )
    .unwrap();
    for (i, t) in chain.iter_mut().enumerate() {
        t.id = format!("part-{i}");
    }
    let first = chain.first().unwrap().clone();
    let last = chain.last().unwrap().clone();
    let seed = chain[5].clone();
    let options = settings([seed.x1, seed.y1]);
    let target = chain.iter().map(BoardTrace::length).sum::<f64>() + 67.;
    p.board.traces = chain;
    let end = (240., -15.);
    let (_, preview) =
        preview_length_tune_with_settings(&p, end, Some(&seed.id), None, target, 0., options)
            .unwrap();
    let (_, g) = commit_length_tune_with_settings(
        &mut p,
        end,
        &seed.id,
        target,
        0.,
        options,
        &Default::default(),
    )
    .unwrap();
    assert_eq!(preview.points, g.points);
    assert!(g.delta.abs() < 1e-5, "{}", g.delta);
    let ts = &p.board.traces;
    assert!((ts.iter().map(BoardTrace::length).sum::<f64>() - target).abs() < 1e-5);
    for t in [&first, &last] {
        assert!(ts
            .iter()
            .any(|u| u.id == t.id && u.bulge == t.bulge && u.x1 == t.x1 && u.x2 == t.x2));
    }
    let mut point = (0., 0.);
    let mut heading: Option<f64> = None;
    for _ in 0..ts.len() {
        let t = ts
            .iter()
            .find(|t| (t.x1, t.y1) == point)
            .expect("exactly joined arc endpoints");
        let angle = (t.y2 - t.y1).atan2(t.x2 - t.x1);
        if let Some(h) = heading {
            assert!((h - angle + t.sweep() / 2.).cos() > 1. - 1e-8);
        }
        heading = Some(angle + t.sweep() / 2.);
        point = (t.x2, t.y2);
    }
    assert_eq!(point, (340., 0.));
}

#[test]
fn too_short_or_branched_spans_do_not_modify_copper() {
    let mut p = Project::default();
    p.board.traces = vec![
        line(),
        BoardTrace {
            id: "tap".into(),
            x1: 100.,
            x2: 100.,
            y2: 50.,
            ..line()
        },
    ];
    for end in [(52., 8.), (175., 9.)] {
        assert!(commit_length_tune_with_settings(
            &mut p,
            end,
            "span",
            0.,
            0.,
            settings([50., 0.]),
            &Default::default()
        )
        .is_err());
        assert_eq!(p.board.traces.len(), 2);
        assert_eq!(p.board.traces[0].id, "span");
    }
}
