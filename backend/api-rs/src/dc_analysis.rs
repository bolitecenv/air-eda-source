//! Bounded DC finite-volume resistive-sheet estimate; never a release gate.
use crate::auth::State;
use crate::{
    common::{
        footprint::{collect_part_pad_flashes, resolve_part_geometry, GerberFlash},
        pour_geometry::{contour_area2, land_contour, resolved_copper_regions, with_board_copper},
    },
    AppState, ComponentFootprint,
};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::{ChangeSet, ChangeSetOperation, DcAnalysisCase, Project};
use i_overlay::{
    core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule},
    i_float::int::point::IntPoint,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

const MAX_NODES: usize = 8_000;
const MAX_CLIPS: usize = 60_000;
const MAX_ITERATIONS: usize = 4_000;
const RHO20: f64 = 1.7241e-8;
const ALPHA: f64 = 0.00393;
#[cfg(test)]
#[path = "dc_analysis_review_tests.rs"]
mod review_tests;
pub(crate) type Shape = Vec<Vec<IntPoint<i64>>>;
fn error(status: StatusCode, message: impl ToString) -> Response {
    (status, Json(json!({"error":message.to_string()}))).into_response()
}
pub(crate) fn pad_key(p: &GerberFlash, back: bool) -> String {
    serde_json::to_string(&json!([
        p.component_path,
        p.pin,
        if back { "back" } else { "front" },
        p.cx,
        p.cy,
        p.w,
        p.h
    ]))
    .unwrap()
}
pub(crate) fn design_fingerprint(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> String {
    // Unrelated global definitions must not invalidate or inflate this snapshot.
    let used: BTreeMap<_, _> = project
        .board
        .parts
        .iter()
        .filter_map(|part| {
            let reference = part.footprint_ref.trim();
            library
                .get(reference)
                .filter(|shape| shape.footprint_model.is_some())
                .or_else(|| {
                    library.values().find(|shape| {
                        shape.footprint_model.is_some()
                            && shape
                                .footprint_ref
                                .as_deref()
                                .is_some_and(|r| r.eq_ignore_ascii_case(reference))
                    })
                })
                .map(|shape| (&part.footprint_ref, shape))
        })
        .collect();
    crate::project_archive::hash(
        crate::project_archive::pretty(&json!({"design":project,"library":used}))
            .unwrap()
            .as_bytes(),
    )
}
pub(crate) fn pad_list(project: &Project, library: &HashMap<String, ComponentFootprint>) -> Vec<Value> {
    collect_part_pad_flashes(project,library).iter().filter(|(p,_)|!p.npth && !p.mechanical && p.component_path.is_some()).map(|(p,b)|json!({"key":pad_key(p,*b),"component_path":p.component_path,"refdes":p.refdes,"pin":p.pin,"side":if *b{"back"}else{"front"},"x":p.cx,"y":p.cy,"width":p.w,"height":p.h,"net":p.net})).collect()
}
pub(crate) fn validate(cases: &[DcAnalysisCase]) -> Result<(), String> {
    core_rs::dc_model::validate_dc_analysis_cases(cases)
}
pub(crate) async fn get_conditions(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Response {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    let library = state.project_footprints(&project).await;
    Json(json!({"fingerprint":design_fingerprint(&project,&library),"revision":crate::project_revision(&project).to_string(),"cases":project.board.dc_analysis_cases,"pads":pad_list(&project,&library),"copper_layers":crate::auto_router::copper_layers(project.board.layer_count),"execution":state.analysis_policy,"limits":{"max_nodes_per_mesh":MAX_NODES,"max_cell_clips":MAX_CLIPS,"max_iterations":MAX_ITERATIONS},"model":"one fixed-voltage source, constant-current loads, ideal external return; resistive sheet at fixed temperature"})).into_response()
}
#[derive(Deserialize)]
pub(crate) struct SaveRequest {
    expected_revision: String,
    cases: Vec<DcAnalysisCase>,
}
pub(crate) async fn save_conditions(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<SaveRequest>,
) -> Response {
    if let Err(e) = validate(&req.cases) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, e);
    }
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    if crate::project_revision(project).to_string() != req.expected_revision {
        return error(
            StatusCode::CONFLICT,
            "design changed; reload DC conditions before saving",
        );
    }
    let before = project.clone();
    let mut candidate = before.clone();
    let cs = ChangeSet {
        id: format!("dc-{}", req.expected_revision),
        author: "dc-analysis".into(),
        created_at: String::new(),
        rationale: Some("Save DC boundary conditions only".into()),
        operations: vec![ChangeSetOperation::SetDcAnalysisCases { cases: req.cases }],
    };
    if let Err(e) = core_rs::apply_changeset(&mut candidate, &cs) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, e);
    }
    crate::project_archive::pin_library(&mut candidate, &state.paths.root);
    if let Err(e) = state.project_db.upsert(&candidate) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    *project = candidate;
    let revision = state.announce_revision(project);
    state
        .project_history
        .write()
        .await
        .entry(id)
        .or_default()
        .record(before, project.clone(), cs);
    (crate::revision_header(revision),Json(json!({"revision":crate::project_revision(project).to_string(),"cases":project.board.dc_analysis_cases}))).into_response()
}
pub(crate) async fn analyze_case(
    Path((id, case_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Response {
    crate::analysis::submit_dc(id, case_id, state).await
}

#[derive(Clone)]
struct Cell {
    shape: Shape,
    layer: usize,
    gx: i64,
    gy: i64,
    x: f64,
    y: f64,
}
#[derive(Clone, Copy, Debug)]
struct Edge {
    a: usize,
    b: usize,
    g: f64,
}
struct Network {
    cells: Vec<Cell>,
    edges: Vec<Edge>,
    edge_cells: Vec<(usize, usize)>,
    terminals: Vec<usize>,
    barrels: Vec<(String, usize, usize)>,
    roots: Vec<usize>,
    n: usize,
    h: f64,
    warnings: Vec<String>,
    floating: usize,
    active: Vec<bool>,
}
struct Uf(Vec<usize>);
impl Uf {
    fn new(n: usize) -> Self {
        Self((0..n).collect())
    }
    fn root(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    fn join(&mut self, a: usize, b: usize) {
        let a = self.root(a);
        let b = self.root(b);
        self.0[b] = a;
    }
}
pub(crate) fn overlay(a: &Shape, b: &Shape, rule: OverlayRule) -> Vec<Shape> {
    let mut o = Overlay::from_subj_and_clip(a, b);
    o.options.ogc = true;
    o.overlay(rule, FillRule::NonZero)
}
pub(crate) fn rect(x: i64, y: i64, h: i64) -> Shape {
    vec![vec![
        IntPoint::new(x, y),
        IntPoint::new(x + h, y),
        IntPoint::new(x + h, y + h),
        IntPoint::new(x, y + h),
    ]]
}
pub(crate) fn bounds(s: &Shape) -> [i64; 4] {
    s.iter()
        .flatten()
        .fold([i64::MAX, i64::MAX, i64::MIN, i64::MIN], |b, p| {
            [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]
        })
}
pub(crate) fn circle(x: f64, y: f64, r: f64) -> Shape {
    vec![(0..128)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / 128.;
            IntPoint::new(
                ((x + r * a.cos()) * 1000.).round() as i64,
                ((y + r * a.sin()) * 1000.).round() as i64,
            )
        })
        .collect()]
}
pub(crate) fn drill_contour(p: &GerberFlash) -> Shape {
    let angle = p.hole_angle.to_radians();
    let distance = (p.hole_width - p.hole_height).abs() / 2.;
    let radius = p.hole_width.min(p.hole_height) / 2.;
    let mut contour = Vec::new();
    for (sign, start) in [
        (1., angle - std::f64::consts::FRAC_PI_2),
        (-1., angle + std::f64::consts::FRAC_PI_2),
    ] {
        for i in 0..=64 {
            let a = start + std::f64::consts::PI * i as f64 / 64.;
            contour.push(IntPoint::new(
                ((p.cx + sign * distance * angle.cos() + radius * a.cos()) * 1000.).round() as i64,
                ((p.cy + sign * distance * angle.sin() + radius * a.sin()) * 1000.).round() as i64,
            ));
        }
    }
    vec![contour]
}
pub(crate) fn intervals(s: &Shape, axis: usize, at: f64) -> Vec<(f64, f64)> {
    let mut hits = Vec::new();
    for contour in s {
        for (a, b) in contour
            .iter()
            .zip(contour.iter().cycle().skip(1))
            .take(contour.len())
        {
            let (a0, a1, b0, b1) = if axis == 0 {
                (a.x as f64, a.y as f64, b.x as f64, b.y as f64)
            } else {
                (a.y as f64, a.x as f64, b.y as f64, b.x as f64)
            };
            if (a0 <= at && b0 > at) || (b0 <= at && a0 > at) {
                hits.push(a1 + (b1 - a1) * (at - a0) / (b0 - a0));
            }
        }
    }
    hits.sort_by(f64::total_cmp);
    hits.as_chunks::<2>()
        .0
        .iter()
        .map(|p| (p[0], p[1]))
        .collect()
}
fn face_width(a: &Cell, b: &Cell, axis: usize, h: i64) -> f64 {
    let at = if axis == 0 {
        (a.gx + 1) * h
    } else {
        (a.gy + 1) * h
    };
    let left = intervals(&a.shape, axis, at as f64 - 0.001);
    let right = intervals(&b.shape, axis, at as f64 + 0.001);
    left.iter()
        .flat_map(|(a, b)| {
            right
                .iter()
                .map(move |(c, d)| (b.min(*d) - a.max(*c)).max(0.0))
        })
        .sum::<f64>()
        / 10000.
}
fn contacts(cell: &Cell, shape: &Shape) -> bool {
    let a = bounds(&cell.shape);
    let b = bounds(shape);
    a[0] < b[2]
        && a[2] > b[0]
        && a[1] < b[3]
        && a[3] > b[1]
        && !overlay(&cell.shape, shape, OverlayRule::Intersect).is_empty()
}
fn model(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    case: &DcAnalysisCase,
    h_mm: f64,
) -> Result<Network, String> {
    let layers = crate::auto_router::copper_layers(project.board.layer_count);
    let temp = case.temperature_c.ok_or("temperature_c not entered")?;
    let rho = RHO20 * (1. + ALPHA * (temp - 20.));
    let source = case.source.as_ref().ok_or("source not selected")?;
    if case.loads.is_empty() {
        return Err("at least one load is required".into());
    }
    let pads = collect_part_pad_flashes(project, library);
    let terminals: Vec<_> = std::iter::once(source.pad_key.as_str())
        .chain(case.loads.iter().map(|l| l.pad_key.as_str()))
        .map(|key| {
            let found: Vec<_> = pads
                .iter()
                .filter(|(p, b)| !p.npth && pad_key(p, *b) == key)
                .collect();
            if found.len() != 1 {
                return Err(
                    "terminal pad missing/ambiguous or moved; select the physical pad again".into(),
                );
            }
            let (p, b) = found[0];
            if p.net.as_deref() != Some(&case.net) {
                return Err("terminal pad is not on the selected net".into());
            }
            Ok((p, *b))
        })
        .collect::<Result<_, String>>()?;
    if terminals.iter().enumerate().any(|(i, (p, b))| {
        terminals
            .iter()
            .take(i)
            .any(|(q, c)| pad_key(p, *b) == pad_key(q, *c))
    }) {
        return Err("source and loads must use distinct physical pads".into());
    }
    if project.board.parts.iter().any(|p| {
        p.rotation.rem_euclid(90.).abs() > 1e-7
            && pads
                .iter()
                .any(|(f, _)| f.refdes == p.refdes && f.net.as_deref() == Some(&case.net))
    }) {
        return Err(
            "non-cardinal footprint rotation is unsupported by this DC conductor extraction".into(),
        );
    }
    let mut holes = Vec::new();
    let mut barrels = Vec::new();
    for v in &project.board.vias {
        if v.drill <= 0.0 || v.diameter <= v.drill {
            return Err("invalid via drill/land geometry".into());
        }
        holes.extend(circle(v.x, v.y, v.drill / 2.));
        if v.net_name.as_deref() == Some(&case.net) {
            barrels.push((format!("via:{}", v.id), v.x, v.y, v.diameter, v.drill));
        }
    }
    for (p, _) in &pads {
        if p.plated || p.npth {
            if p.hole_width <= 0. || p.hole_height <= 0. || !p.hole_angle.is_finite() {
                return Err("missing drill metadata; DC copper cannot be reconstructed".into());
            }
            holes.extend(drill_contour(p));
            if p.plated
                && p.net.as_deref() == Some(&case.net)
                && (p.hole_width - p.hole_height).abs() > 1e-7
            {
                return Err("selected-net slotted plated barrel resistance is unsupported".into());
            }
            if p.plated && p.net.as_deref() == Some(&case.net) {
                barrels.push((
                    format!(
                        "pad:{}:{}",
                        p.component_path.as_deref().unwrap_or(&p.refdes),
                        p.pin
                    ),
                    p.cx,
                    p.cy,
                    p.w.min(p.h),
                    p.hole_width,
                ));
            }
        }
    }
    let thickness: Vec<_> = layers
        .iter()
        .map(|layer| {
            case.layers
                .iter()
                .find(|c| c.layer == *layer)
                .and_then(|c| c.copper_um)
        })
        .collect();
    let zs: Vec<_> = layers
        .iter()
        .map(|layer| {
            case.layers
                .iter()
                .find(|c| c.layer == *layer)
                .and_then(|c| c.z_mm)
        })
        .collect();
    let plating = if !barrels.is_empty() {
        let p = case.via_plating_um.ok_or("via_plating_um not entered")?;
        if zs.iter().any(Option::is_none) || zs.windows(2).any(|p| p[1].unwrap() <= p[0].unwrap()) {
            return Err("each layer needs strictly increasing z_mm for barrels".into());
        }
        p / 1000.
    } else {
        0.
    };
    let pours = resolved_copper_regions(project, library);
    let regions = with_board_copper(project, &pads, &pours);
    let h = (h_mm * 10000.).round() as i64;
    if h < 1 {
        return Err("mesh step below fabrication precision".into());
    }
    let mut cells = Vec::new();
    let mut grid = BTreeMap::<(usize, i64, i64), Vec<usize>>::new();
    let mut clips: usize = 0;
    for region in regions.iter().filter(|r| r.net_name == case.net) {
        let li = layers
            .iter()
            .position(|l| *l == region.layer)
            .ok_or("copper on unsupported layer")?;
        if thickness[li].is_none() {
            return Err(format!("copper thickness missing for {}", layers[li]));
        }
        let shapes = if holes.is_empty() {
            vec![region.dc_contours().clone()]
        } else {
            overlay(region.dc_contours(), &holes, OverlayRule::Difference)
        };
        for shape in shapes {
            let b = bounds(&shape);
            let minx = b[0].div_euclid(h);
            let miny = b[1].div_euclid(h);
            let maxx = (b[2] - 1).div_euclid(h);
            let maxy = (b[3] - 1).div_euclid(h);
            let count = usize::try_from(maxx - minx + 1)
                .ok()
                .and_then(|w| {
                    usize::try_from(maxy - miny + 1)
                        .ok()
                        .and_then(|h| w.checked_mul(h))
                })
                .ok_or("mesh geometry range exceeded")?;
            clips = clips
                .checked_add(count)
                .ok_or("mesh geometry range exceeded")?;
            if clips > MAX_CLIPS {
                return Err(format!("mesh cell clipping limit {MAX_CLIPS} exceeded; use a coarser grid or smaller net"));
            }
            for gx in minx..=maxx {
                for gy in miny..=maxy {
                    for cut in overlay(&shape, &rect(gx * h, gy * h, h), OverlayRule::Intersect) {
                        if cells.len() >= MAX_NODES {
                            return Err(format!("mesh node limit {MAX_NODES} exceeded"));
                        }
                        if cut.iter().map(|c| contour_area2(c).abs()).sum::<i128>() == 0 {
                            continue;
                        }
                        let id = cells.len();
                        cells.push(Cell {
                            shape: cut,
                            layer: li,
                            gx,
                            gy,
                            x: (gx as f64 + 0.5) * h as f64 / 1000.,
                            y: (gy as f64 + 0.5) * h as f64 / 1000.,
                        });
                        grid.entry((li, gx, gy)).or_default().push(id);
                    }
                }
            }
        }
    }
    if cells.is_empty() {
        return Err("selected net has no resolved copper".into());
    }
    let mut uf = Uf::new(cells.len());
    let mut terminal_nodes = Vec::new();
    for (p, back) in &terminals {
        let li = if *back { layers.len() - 1 } else { 0 };
        let land = vec![land_contour(p)];
        let nodes: Vec<_> = cells
            .iter()
            .enumerate()
            .filter(|(_, c)| c.layer == li && contacts(c, &land))
            .map(|(i, _)| i)
            .collect();
        let first = *nodes
            .first()
            .ok_or("terminal contact unresolved at this grid size")?;
        for n in nodes {
            uf.join(first, n);
        }
        terminal_nodes.push(first);
    }
    let mut barrel_nodes = Vec::new();
    for (id, x, y, diameter, drill) in &barrels {
        let land = circle(*x, *y, *diameter / 2.);
        let mut nodes = Vec::new();
        for li in 0..layers.len() {
            let contact: Vec<_> = cells
                .iter()
                .enumerate()
                .filter(|(_, c)| c.layer == li && contacts(c, &land))
                .map(|(i, _)| i)
                .collect();
            let first = *contact
                .first()
                .ok_or("barrel annular contact unresolved at this grid")?;
            for n in contact {
                uf.join(first, n);
            }
            nodes.push(first);
        }
        barrel_nodes.push((id.clone(), nodes, *drill));
    }
    let mut raw_edges = Vec::new();
    for (a, c) in cells.iter().enumerate() {
        for (axis, dx, dy) in [(0, 1, 0), (1, 0, 1)] {
            if let Some(other) = grid.get(&(c.layer, c.gx + dx, c.gy + dy)) {
                for b in other {
                    let w = face_width(c, &cells[*b], axis, h);
                    if w > 1e-10 {
                        raw_edges.push(Edge {
                            a,
                            b: *b,
                            g: thickness[c.layer].unwrap() * 1e-6 * (w * 1e-3)
                                / (rho * (h as f64 / 1e7)),
                        });
                    }
                }
            }
        }
    }
    let mut barrel_edge_ids = Vec::new();
    for (id, nodes, drill) in barrel_nodes {
        let area = std::f64::consts::PI * (drill / 10. * plating + plating * plating) * 1e-6;
        for li in 0..nodes.len() - 1 {
            let g = area / (rho * (zs[li + 1].unwrap() - zs[li].unwrap()) * 1e-3);
            barrel_edge_ids.push((id.clone(), raw_edges.len(), li));
            raw_edges.push(Edge {
                a: nodes[li],
                b: nodes[li + 1],
                g,
            });
        }
    }
    let mut rootmap = BTreeMap::new();
    let roots: Vec<_> = (0..cells.len())
        .map(|i| {
            let root = uf.root(i);
            let next = rootmap.len();
            *rootmap.entry(root).or_insert(next)
        })
        .collect();
    let terminals: Vec<_> = terminal_nodes.into_iter().map(|i| roots[i]).collect();
    if terminals
        .iter()
        .enumerate()
        .any(|(i, n)| terminals[..i].contains(n))
    {
        return Err("distinct terminals collapse into one mesh contact; refine the grid".into());
    }
    let edge_cells = raw_edges.iter().map(|e| (e.a, e.b)).collect();
    let edges: Vec<_> = raw_edges
        .into_iter()
        .map(|e| Edge {
            a: roots[e.a],
            b: roots[e.b],
            g: e.g,
        })
        .collect();
    let mut connected = Uf::new(rootmap.len());
    for e in &edges {
        connected.join(e.a, e.b);
    }
    let main = connected.root(terminals[0]);
    if terminals.iter().any(|t| connected.root(*t) != main) {
        return Err(
            "a load is disconnected or unresolved by the mesh; no load voltage is available".into(),
        );
    }
    let active: Vec<_> = (0..rootmap.len())
        .map(|i| connected.root(i) == main)
        .collect();
    let floating = (0..rootmap.len())
        .filter(|i| connected.root(*i) != main)
        .count();
    let mut warnings = Vec::new();
    let minimum = project
        .board
        .traces
        .iter()
        .filter(|t| t.net_name.as_deref() == Some(&case.net))
        .map(|t| t.width / 10.)
        .chain(barrels.iter().map(|(_, _, _, d, h)| (d - h) / 20.))
        .reduce(f64::min);
    if minimum.is_some_and(|w| w < h_mm * 3.) {
        warnings.push(format!("mesh {h_mm} mm has fewer than three cells across a trace/annular feature; local current density is under-resolved"));
    }
    if floating > 0 {
        warnings.push(format!(
            "{floating} floating mesh nodes excluded; these copper islands have no source/loads"
        ));
    }
    Ok(Network {
        cells,
        edges,
        edge_cells,
        terminals,
        barrels: barrel_edge_ids,
        roots,
        n: rootmap.len(),
        h: h_mm,
        warnings,
        floating,
        active,
    })
}

/// Solve the grounded conductance Laplacian. Voltages are relative to source
/// voltage so the linear residual measures currents without large DC offsets.
fn solve(
    n: usize,
    edges: &[Edge],
    source: usize,
    withdrawals: &[(usize, f64)],
) -> Result<(Vec<f64>, usize, f64), String> {
    if source >= n
        || edges
            .iter()
            .any(|e| e.a >= n || e.b >= n || !e.g.is_finite() || e.g <= 0.)
        || withdrawals
            .iter()
            .any(|(i, a)| *i >= n || !a.is_finite() || *a < 0.)
    {
        return Err("invalid resistor network".into());
    }
    let mut graph = Uf::new(n);
    for e in edges {
        graph.join(e.a, e.b);
    }
    let root = graph.root(source);
    let active: Vec<_> = (0..n)
        .map(|i| graph.root(i) == root && i != source)
        .collect();
    let mut b = vec![0.; n];
    for (i, a) in withdrawals {
        if !active[*i] {
            return Err("load is floating or at source contact".into());
        }
        b[*i] -= *a;
    }
    let mut diag = vec![1.; n];
    for i in 0..n {
        if active[i] {
            diag[i] = 0.;
        }
    }
    for e in edges {
        if e.a != e.b {
            if active[e.a] {
                diag[e.a] += e.g;
            }
            if active[e.b] {
                diag[e.b] += e.g;
            }
        }
    }
    if diag.iter().any(|d| !d.is_finite() || *d <= 0.) {
        return Err("singular/invalid conductance matrix".into());
    }
    let mat = |x: &[f64]| {
        let mut y = vec![0.; n];
        for e in edges {
            if e.a != e.b {
                let f = e.g * (x[e.a] - x[e.b]);
                if active[e.a] {
                    y[e.a] += f;
                }
                if active[e.b] {
                    y[e.b] -= f;
                }
            }
        }
        y
    };
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let mut x = vec![0.; n];
    let mut r = b.clone();
    let mut z: Vec<_> = r.iter().zip(&diag).map(|(r, d)| r / d).collect();
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    let tolerance = 1e-10 * (withdrawals.iter().map(|(_, i)| i).sum::<f64>().max(1.));
    for iteration in 0..=MAX_ITERATIONS {
        if x.iter().chain(&r).any(|v| !v.is_finite()) {
            return Err("non-finite DC iteration".into());
        }
        let residual = r.iter().map(|r| r.abs()).fold(0., f64::max);
        if residual <= tolerance {
            let exact: Vec<_> = mat(&x).iter().zip(&b).map(|(a, b)| a - b).collect();
            if exact.iter().any(|v| !v.is_finite()) {
                return Err("non-finite KCL residual".into());
            }
            let exact_residual = exact.iter().map(|v| v.abs()).fold(0., f64::max);
            if exact_residual <= tolerance {
                return Ok((x, iteration, exact_residual));
            }
            return Err(format!(
                "recomputed KCL residual {exact_residual} A exceeds {tolerance} A"
            ));
        }
        if iteration == MAX_ITERATIONS {
            break;
        }
        let ap = mat(&p);
        let denom = dot(&p, &ap);
        if !denom.is_finite() || denom <= 0. {
            return Err("DC matrix is not positive definite".into());
        }
        let alpha = rz / denom;
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * ap[i];
            z[i] = r[i] / diag[i];
        }
        let next = dot(&r, &z);
        let beta = next / rz;
        for i in 0..n {
            p[i] = z[i] + beta * p[i];
        }
        rz = next;
    }
    Err(format!(
        "CG did not converge within {MAX_ITERATIONS} iterations"
    ))
}
fn solved(network: &Network, case: &DcAnalysisCase) -> Result<Value, String> {
    let source = case.source.as_ref().unwrap();
    let loads: Vec<_> = case
        .loads
        .iter()
        .enumerate()
        .map(|(i, l)| (network.terminals[i + 1], l.current_a))
        .collect();
    let (v, iterations, residual) = solve(network.n, &network.edges, network.terminals[0], &loads)?;
    let currents: Vec<_> = network
        .edges
        .iter()
        .map(|e| e.g * (v[e.a] - v[e.b]))
        .collect();
    let mut divergence = vec![0.; network.n];
    let mut loss = 0.;
    let mut cell_loss = vec![0.; network.cells.len()];
    for (index, (e, i)) in network.edges.iter().zip(&currents).enumerate() {
        divergence[e.a] += i;
        divergence[e.b] -= i;
        loss += i * i / e.g;
        let (a, b) = network.edge_cells[index];
        cell_loss[a] += 0.5 * i * i / e.g;
        cell_loss[b] += 0.5 * i * i / e.g;
    }
    let source_current = divergence[network.terminals[0]];
    let total_load = case.loads.iter().map(|l| l.current_a).sum::<f64>();
    let delivered = loads
        .iter()
        .map(|(i, a)| a * (source.voltage_v + v[*i]))
        .sum::<f64>();
    let supplied = source.voltage_v * source_current;
    let balance = (supplied - delivered - loss).abs();
    if [
        source_current,
        total_load,
        delivered,
        supplied,
        balance,
        loss,
    ]
    .iter()
    .any(|v| !v.is_finite())
    {
        return Err("non-finite current/power result".into());
    }
    if (source_current - total_load).abs() > 1e-7 * total_load.max(1.)
        || balance > 1e-7 * supplied.abs().max(1.)
    {
        return Err("KCL or electrical power balance failed".into());
    }
    // Reconstruct local face current density on the uncollapsed sheet edges.
    let mut faces = vec![[[0.; 2]; 4]; network.cells.len()];
    let mut grid = HashMap::new();
    for (i, c) in network.cells.iter().enumerate() {
        grid.entry((c.layer, c.gx, c.gy))
            .or_insert_with(Vec::new)
            .push(i);
    }
    let rho = RHO20 * (1. + ALPHA * (case.temperature_c.unwrap() - 20.));
    let h = (network.h * 10000.).round() as i64;
    for (a, c) in network.cells.iter().enumerate() {
        for (axis, dx, dy) in [(0, 1, 0), (1, 0, 1)] {
            if let Some(bs) = grid.get(&(c.layer, c.gx + dx, c.gy + dy)) {
                for b in bs {
                    let width = face_width(c, &network.cells[*b], axis, h);
                    if width > 1e-10 {
                        let value = -(v[network.roots[*b]] - v[network.roots[a]])
                            / (rho * network.h * 1e-3)
                            / 1e6;
                        faces[a][axis * 2 + 1][0] += value * width;
                        faces[a][axis * 2 + 1][1] += width;
                        faces[*b][axis * 2][0] += value * width;
                        faces[*b][axis * 2][1] += width;
                    }
                }
            }
        }
    }
    let mut ideal = vec![false; network.n];
    let mut counts = vec![0; network.n];
    for root in &network.roots {
        counts[*root] += 1;
    }
    for (i, count) in counts.iter().enumerate() {
        ideal[i] = *count > 1;
    }
    for root in &network.terminals {
        ideal[*root] = true;
    }
    for (_, index, _) in &network.barrels {
        let e = network.edges[*index];
        ideal[e.a] = true;
        ideal[e.b] = true;
    }
    let cells:Vec<_>=network.cells.iter().enumerate().map(|(i,c)|{let average=|axis:usize|{let sides=&faces[i][axis*2..axis*2+2];let n=sides.iter().filter(|s|s[1]>0.).count();sides.iter().filter(|s|s[1]>0.).map(|s|s[0]/s[1]).sum::<f64>()/n.max(1) as f64};let jx=average(0);let jy=average(1);json!({"loss_w":cell_loss[i],"layer_index":c.layer,"floating":!network.active[network.roots[i]],"x":c.x,"y":c.y,"contours":c.shape.iter().map(|p|p.iter().map(|p|[p.x as f64/1000.,p.y as f64/1000.]).collect::<Vec<_>>()).collect::<Vec<_>>(),"voltage_v":network.active[network.roots[i]].then_some(source.voltage_v+v[network.roots[i]]),"drop_mv":network.active[network.roots[i]].then_some(-v[network.roots[i]]*1000.),"ideal_contact":ideal[network.roots[i]],"current_density_a_mm2":(network.active[network.roots[i]] && !ideal[network.roots[i]]).then_some(jx.hypot(jy)),"jx_a_mm2":(!ideal[network.roots[i]]).then_some(jx),"jy_a_mm2":(!ideal[network.roots[i]]).then_some(jy)} )}).collect();
    let barrels:Vec<_>=network.barrels.iter().map(|(id,index,layer)|{let e=network.edges[*index];json!({"id":id,"from_layer_index":layer,"to_layer_index":layer+1,"current_a":currents[*index],"drop_mv":(v[e.a]-v[e.b])*1000.,"resistance_ohm":1./e.g})}).collect();
    Ok(
        json!({"loads":case.loads.iter().enumerate().map(|(i,l)|{let voltage=source.voltage_v+v[network.terminals[i+1]];json!({"id":l.id,"pad_key":l.pad_key,"current_a":l.current_a,"voltage_v":voltage,"drop_mv":(source.voltage_v-voltage)*1000.,"min_voltage_v":l.min_voltage_v,"below_limit":l.min_voltage_v.is_some_and(|min|voltage<min),"nonpositive_voltage":voltage<=0.})}).collect::<Vec<_>>(),"source":{"pad_key":source.pad_key,"voltage_v":source.voltage_v,"current_a":source_current},"cells":cells,"barrels":barrels,"mesh_step_mm":network.h,"nodes":network.n,"floating_nodes":network.floating,"iterations":iterations,"max_kcl_residual_a":residual,"copper_loss_w":loss,"loss_distribution_w":cell_loss.iter().sum::<f64>(),"loss_distribution_method":"half of each resistor edge I^2R to each physical endpoint cell; includes barrel losses; ideal contacts dissipate no power","supplied_power_w":supplied,"load_power_w":delivered,"power_balance_error_w":balance,"warnings":network.warnings.iter().cloned().chain(case.loads.iter().enumerate().filter(|(i,_)|source.voltage_v+v[network.terminals[i+1]]<=0.).map(|(_,l)|format!("{}: load voltage is nonpositive; this constant-current load cannot be maintained by the specified source",l.id))).collect::<Vec<_>>()}),
    )
}
pub(crate) fn analyze(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    case: &DcAnalysisCase,
) -> Value {
    let base = json!({"case_id":case.id,"case":case,"net":case.net,"status":"unverified","manufacturing_release":false,"model":"cut-cell finite-volume resistor mesh; ideal equipotential pad/via contacts; one voltage source and constant-current sinks referenced to an ideal external return; fixed temperature, no thermal/EM/SPICE calculation","resistivity_20c_ohm_m":RHO20,"temperature_coefficient_per_c":ALPHA,"layers":crate::auto_router::copper_layers(project.board.layer_count)});
    let run = || -> Result<Value, String> {
        validate(&project.board.dc_analysis_cases)?;
        validate(std::slice::from_ref(case))?;
        if project.board.traces.len()
            + project.board.vias.len()
            + project.board.parts.len()
            + project.board.zones.len()
            > 10000
        {
            return Err("DC input geometry limit (10000 features) exceeded".into());
        }
        let coordinates_ok = |x: f64| x.is_finite() && x.abs() <= 100_000.;
        let copper_layers = crate::auto_router::copper_layers(project.board.layer_count);
        if project.board.traces.iter().any(|t| {
            [t.x1, t.y1, t.x2, t.y2, t.width]
                .iter()
                .any(|x| !coordinates_ok(*x))
                || (copper_layers.contains(&t.layer) && t.width <= 0.)
        }) || project.board.vias.iter().any(|v| {
            [v.x, v.y, v.diameter, v.drill]
                .iter()
                .any(|x| !coordinates_ok(*x))
        }) || project
            .board
            .parts
            .iter()
            .any(|p| [p.x, p.y, p.rotation].iter().any(|x| !coordinates_ok(*x)))
            || project.board.zones.iter().any(|z| {
                z.outline.len() > 10000
                    || z.clearance < 0.
                    || z.edge_clearance < 0.
                    || z.spoke_width < 0.
                    || [z.clearance, z.edge_clearance, z.spoke_width]
                        .iter()
                        .any(|x| !coordinates_ok(*x))
                    || z.outline.iter().flatten().any(|x| !coordinates_ok(*x))
            })
        {
            return Err("non-finite/out-of-range board geometry".into());
        }
        if project
            .board
            .parts
            .iter()
            .any(|p| resolve_part_geometry(&p.footprint_ref, library).is_none())
        {
            return Err(
                "unresolved board footprint; foreign copper and holes cannot be reconstructed"
                    .into(),
            );
        }
        let pads = collect_part_pad_flashes(project, library);
        if pads.iter().any(|(p, _)| {
            [p.cx, p.cy, p.w, p.h, p.hole_width, p.hole_height]
                .iter()
                .any(|x| !coordinates_ok(*x))
                || (!p.npth && (p.w <= 0. || p.h <= 0.))
                || p.hole_width < 0.
                || p.hole_height < 0.
        }) {
            return Err("non-finite/out-of-range pad geometry".into());
        }
        let shorts = crate::common::drc::board_copper_drc_uncapped(project, library)
            .into_iter()
            .filter(|i| i.code.contains("SHORT"))
            .collect::<Vec<_>>();
        if !shorts.is_empty() {
            return Err(format!(
                "board has physical shorts; resolve before DC analysis ({})",
                shorts[0].message
            ));
        }
        let step = case.mesh_step_mm.ok_or("mesh_step_mm not entered")?;
        let coarse = model(project, library, case, step)?;
        let coarse = solved(&coarse, case)?;
        let fine = model(project, library, case, step / 2.)
            .map_err(|e| format!("refined mesh failed: {e}"))?;
        let fine = solved(&fine, case).map_err(|e| format!("refined solve failed: {e}"))?;
        let deltas:Vec<_>=coarse["loads"].as_array().unwrap().iter().zip(fine["loads"].as_array().unwrap()).map(|(a,b)|{let delta=(a["drop_mv"].as_f64().unwrap()-b["drop_mv"].as_f64().unwrap()).abs();let relative=delta/b["drop_mv"].as_f64().unwrap().abs().max(1e-9);json!({"load_id":b["id"],"coarse_drop_mv":a["drop_mv"],"fine_drop_mv":b["drop_mv"],"difference_mv":delta,"relative_difference":relative,"within_tolerance":delta<=0.5 || relative<=0.05})}).collect();
        let converged = deltas.iter().all(|d| d["within_tolerance"] == true);
        let resolved = fine["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| !w.as_str().unwrap_or("").contains("under-resolved"));
        Ok(
            json!({"status":if converged&&resolved{"estimated"}else{"unverified"},"result":fine,"refinement":{"coarse_step_mm":step,"fine_step_mm":step/2.,"loads":deltas,"within_tolerance":converged,"absolute_tolerance_mv":0.5,"relative_tolerance":0.05},"note":if !converged {"grid refinement changed load drops beyond tolerance; values are not a converged estimate"} else if !resolved {"local copper feature under-resolved; refine grid before using current-density peaks"}else{"mesh-converged resistance estimate only; material/contact tolerances and spreading approximations remain"}}),
        )
    };
    let mut output = base;
    match run() {
        Ok(r) => {
            output
                .as_object_mut()
                .unwrap()
                .extend(r.as_object().unwrap().clone());
        }
        Err(e) => {
            output["reason"] = json!(e);
            output["result"] = Value::Null;
        }
    }
    output
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use core_rs::{DcLayer, DcLoad, DcSource};
    pub(crate) fn fixture() -> (Project, HashMap<String, ComponentFootprint>, DcAnalysisCase) {
        let mut p = crate::project_archive::tests::fixture();
        p.library.footprints.get_mut("Test:R").unwrap().as_object_mut().unwrap().extend(json!({"width":10.,"height":100.,"body":{"x":0.,"y":0.,"width":10.,"height":100.},"pads":[{"pin":"1","x":0.,"y":0.,"width":10.,"height":100.,"plated_through":false}]}).as_object().unwrap().clone());
        let module = p
            .schematic
            .modules
            .get_mut(core_rs::IMPLICIT_TOP_MODULE_ID)
            .unwrap();
        module.components = vec![
            p.schematic.components[0].clone(),
            p.schematic.components[0].clone(),
        ];
        module.components[1].id = "r2".into();
        module.components[1].refdes = "R2".into();
        module.nets = vec![core_rs::HierarchicalNet {
            name: "VCC".into(),
            endpoints: ["r1", "r2"]
                .into_iter()
                .map(|id| core_rs::NetEndpoint::ComponentPin {
                    component_id: id.into(),
                    pin: "1".into(),
                })
                .collect(),
        }];
        p.schematic.synchronize_legacy_view_from_top();
        for (id, x) in [("r1", 0.), ("r2", 110.)] {
            p.board.parts.push(serde_json::from_value(json!({"id":id,"component_id":id,"refdes":if id=="r1"{"R1"}else{"R2"},"footprint_ref":"Test:R","x":x,"y":0.})).unwrap());
        }
        p.board.zones.push(serde_json::from_value(json!({"id":"plane","net_name":"VCC","layer":"front_copper","outline":[[0.,0.],[120.,0.],[120.,100.],[0.,100.]],"clearance":0.,"edge_clearance":0.,"thermal_relief":false,"spoke_width":0.})).unwrap());
        let mut library = HashMap::new();
        crate::project_archive::overlay_footprints(&mut library, &p);
        let pads = pad_list(&p, &library);
        let c = DcAnalysisCase {
            id: "rail".into(),
            name: "Rail".into(),
            net: "VCC".into(),
            source: Some(DcSource {
                pad_key: pads[0]["key"].as_str().unwrap().into(),
                voltage_v: 5.,
            }),
            loads: vec![DcLoad {
                id: "load".into(),
                pad_key: pads[1]["key"].as_str().unwrap().into(),
                current_a: 5.,
                min_voltage_v: Some(4.9),
            }],
            layers: vec![
                DcLayer {
                    layer: "front_copper".into(),
                    copper_um: Some(35.),
                    z_mm: Some(0.),
                },
                DcLayer {
                    layer: "back_copper".into(),
                    copper_um: Some(35.),
                    z_mm: Some(1.6),
                },
            ],
            temperature_c: Some(20.),
            via_plating_um: Some(25.),
            mesh_step_mm: Some(0.5),
        };
        p.board.dc_analysis_cases = vec![c.clone()];
        (p, library, c)
    }
    #[test]
    fn dc_sheet_rectangle_matches_resistance_and_current_density_and_power() {
        let (p, l, c) = fixture();
        let r = analyze(&p, &l, &c);
        assert_eq!(r["status"], "estimated", "{r}");
        // Full-width ideal pad electrodes leave a 10 x 10 mm copper square.
        // Cut cells lump pad contacts; refinement leaves an O(h) contact offset.
        let expected = RHO20 / (35e-6) * 5. * 1000.;
        let drop = r["result"]["loads"][0]["drop_mv"].as_f64().unwrap();
        assert!(
            (drop - expected).abs() / expected < 0.03,
            "{drop} vs {expected}"
        );
        assert!((r["result"]["source"]["current_a"].as_f64().unwrap() - 5.).abs() < 1e-8);
        assert!(r["result"]["power_balance_error_w"].as_f64().unwrap() < 1e-8);
        let cell = r["result"]["cells"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| {
                (v["x"].as_f64().unwrap() - 60.).abs() < 2.
                    && (v["y"].as_f64().unwrap() - 50.).abs() < 2.
            })
            .unwrap();
        let j = cell["current_density_a_mm2"].as_f64().unwrap();
        assert!((j - 5. / (10. * 0.035)).abs() < 0.001, "{j}");
        assert_eq!(r["refinement"]["within_tolerance"], true);
    }
    #[test]
    fn dc_missing_conditions_moved_pad_and_refinement_failure_return_no_numbers() {
        let (mut p, l, mut c) = fixture();
        c.temperature_c = None;
        assert!(analyze(&p, &l, &c)["result"].is_null());
        c.temperature_c = Some(20.);
        p.board.parts[1].x += 1.;
        assert!(analyze(&p, &l, &c)["result"].is_null());
        p.board.parts[1].x -= 1.;
        c.mesh_step_mm = Some(0.2);
        let r = analyze(&p, &l, &c);
        assert!(r["result"].is_null());
        assert!(
            r["reason"]
                .as_str()
                .unwrap()
                .contains("refined mesh failed"),
            "{r}"
        );
    }
    #[test]
    fn dc_via_barrel_obeys_entered_plating_and_stack_height() {
        let (mut p, l, mut c) = fixture();
        p.board.parts[1].layer = "back".into();
        p.board.zones[0].outline = vec![[0., 0.], [61., 0.], [61., 100.], [0., 100.]];
        let mut back = p.board.zones[0].clone();
        back.id = "back-plane".into();
        back.layer = "back_copper".into();
        back.outline = vec![[59., 0.], [120., 0.], [120., 100.], [59., 100.]];
        p.board.zones.push(back);
        p.board.vias.push(core_rs::BoardVia {
            id: "v1".into(),
            net_name: Some("VCC".into()),
            x: 60.,
            y: 50.,
            diameter: 8.,
            drill: 4.,
            stack: None,
        });
        c.loads[0].pad_key = pad_list(&p, &l)[1]["key"].as_str().unwrap().into();
        let net = model(&p, &l, &c, 0.25).unwrap();
        let r = solved(&net, &c).unwrap();
        let spatial_loss: f64 = r["cells"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["loss_w"].as_f64().unwrap())
            .sum();
        assert!((spatial_loss - r["copper_loss_w"].as_f64().unwrap()).abs() < 1e-10);
        let barrel = &r["barrels"][0];
        assert!((barrel["current_a"].as_f64().unwrap() - 5.).abs() < 1e-7);
        let expected =
            RHO20 * 0.0016 / (std::f64::consts::PI * (0.0004 * 0.000025 + 0.000025f64.powi(2)));
        assert!((barrel["resistance_ohm"].as_f64().unwrap() - expected).abs() < 1e-12);
        c.via_plating_um = None;
        assert!(model(&p, &l, &c, 0.25).is_err());
    }
    #[test]
    fn dc_saved_conditions_have_core_validation_and_undo() {
        let (mut p, _, c) = fixture();
        let mut duplicate = c.clone();
        duplicate.id = c.id.clone();
        let bad = ChangeSet {
            id: "bad".into(),
            author: "test".into(),
            created_at: String::new(),
            rationale: None,
            operations: vec![ChangeSetOperation::SetDcAnalysisCases {
                cases: vec![c, duplicate],
            }],
        };
        assert!(core_rs::apply_changeset(&mut p, &bad).is_err());
        let before = p.clone();
        let clear = ChangeSet {
            id: "clear".into(),
            author: "test".into(),
            created_at: String::new(),
            rationale: None,
            operations: vec![ChangeSetOperation::SetDcAnalysisCases { cases: vec![] }],
        };
        let undo = core_rs::invert_change_set(&before, &clear).unwrap();
        core_rs::apply_changeset(&mut p, &clear).unwrap();
        core_rs::apply_changeset(&mut p, &undo).unwrap();
        assert_eq!(p.board.dc_analysis_cases, before.board.dc_analysis_cases);
    }
    #[test]
    fn dc_foreign_slot_capsule_rotates_and_removes_copper() {
        let (p, l, _) = fixture();
        let mut pad = collect_part_pad_flashes(&p, &l).remove(0).0;
        pad.cx = 0.;
        pad.cy = 0.;
        pad.hole_width = 20.;
        pad.hole_height = 10.;
        pad.hole_angle = 0.;
        let horizontal = drill_contour(&pad);
        let bounds = |s: &Shape| {
            let pts: Vec<_> = s.iter().flatten().collect();
            (
                pts.iter().map(|p| p.x).min().unwrap(),
                pts.iter().map(|p| p.x).max().unwrap(),
                pts.iter().map(|p| p.y).min().unwrap(),
                pts.iter().map(|p| p.y).max().unwrap(),
            )
        };
        assert_eq!(bounds(&horizontal), (-10000, 10000, -5000, 5000));
        pad.hole_angle = 90.;
        assert_eq!(bounds(&drill_contour(&pad)), (-5000, 5000, -10000, 10000));
        let removed = overlay(
            &rect(-20000, -20000, 40000),
            &horizontal,
            OverlayRule::Difference,
        );
        assert_eq!(
            intervals(&removed[0], 0, 0.),
            vec![(-20000., -5000.), (5000., 20000.)]
        );
    }
    #[test]
    fn dc_unknown_foreign_footprint_cannot_produce_an_estimate() {
        let (mut p, l, c) = fixture();
        p.board.parts[1].footprint_ref = "missing".into();
        let r = analyze(&p, &l, &c);
        assert!(r["result"].is_null());
        assert!(r["reason"]
            .as_str()
            .unwrap()
            .contains("unresolved board footprint"));
    }
}
