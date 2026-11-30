//! Manufacturing checks, including same-net geometry and local topology.
//! Copper minima come from saved design rules, not JLCDFM's generic green band.
//! Values are canvas units (10 = 1 mm).
use super::{advisory, pad_object, recommendation, DfmCheck, Land, EPS};
use crate::common::footprint::GerberFlash;
use crate::common::geometry::{closest_points_segment_segment, point_segment_distance};
use crate::common::measurements::{self as measure, Copper, StrokeKernel};
use crate::common::pour_geometry::{pour_contacts_trace, resolved_copper_regions, CopperRegion};
use crate::ComponentFootprint;
use core_rs::{BoardTrace, BoardVia, IssueLocation, IssueObject, Project, ValidationIssue};
use std::collections::{BTreeSet, HashMap};

const MASK_CLEARANCE: f64 = 0.9; // JLCPCB LDI opening-to-trace/pour minimum, 0.09 mm.
fn trace_object(t: &BoardTrace) -> IssueObject {
    IssueObject {
        kind: "trace".into(),
        id: Some(t.id.clone()),
        net_name: t.net_name.clone(),
        ..Default::default()
    }
}
fn via_object(v: &BoardVia) -> IssueObject {
    IssueObject {
        kind: "via".into(),
        id: Some(v.id.clone()),
        net_name: v.net_name.clone(),
        ..Default::default()
    }
}
fn side(back: bool) -> &'static str {
    if back {
        "back_copper"
    } else {
        "front_copper"
    }
}
fn on_layer(p: &GerberFlash, back: bool, layer: &str) -> bool {
    !p.npth && (p.plated || side(back) == layer)
}
fn same(a: &Option<String>, b: &Option<String>) -> bool {
    a.is_some() && a == b
}
fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn ends(t: &BoardTrace) -> [[f64; 2]; 2] {
    [[t.x1, t.y1], [t.x2, t.y2]]
}
fn probe(t: &BoardTrace, p: [f64; 2]) -> BoardTrace {
    BoardTrace {
        x1: p[0],
        y1: p[1],
        x2: p[0],
        y2: p[1],
        ..t.clone()
    }
}
fn in_pour<'a>(
    regions: &'a [CopperRegion],
    t: &BoardTrace,
    p: [f64; 2],
) -> Option<&'a CopperRegion> {
    regions.iter().find(|r| {
        Some(&r.net_name) == t.net_name.as_ref()
            && r.layer == t.layer
            && r.contacts_trace(&probe(t, p))
    })
}

/// What a trace end lands on, in the order `DFM_DANGLING_TRACE` tests it.
/// A pour is reported only when no pad, via or other trace also takes the end,
/// so the editor's pour-entry markers and the dangling-trace check agree.
/// `pour_at` is the pour-contact test: resolved regions for DRC, a local fill
/// for the editor; both answer positive-area contact with the same copper.
pub enum EndpointContact<P> {
    Pad,
    Via,
    Trace,
    Pour(P),
    None,
}

pub fn endpoint_contact<P>(
    project: &Project,
    pads: &[(GerberFlash, bool)],
    traces: &[&BoardTrace],
    t: &BoardTrace,
    p: [f64; 2],
    pour_at: impl FnOnce(&BoardTrace, [f64; 2]) -> Option<P>,
) -> EndpointContact<P> {
    if pads.iter().any(|(pad, back)| {
        same(&pad.net, &t.net_name)
            && on_layer(pad, *back, &t.layer)
            && Land::from_pad(pad).point_sdf(p[0], p[1]) <= t.width / 2.0 + EPS
    }) {
        return EndpointContact::Pad;
    }
    if project.board.vias.iter().any(|v| {
        same(&v.net_name, &t.net_name)
            && distance(p, [v.x, v.y]) <= (t.width + v.diameter) / 2.0 + EPS
    }) {
        return EndpointContact::Via;
    }
    if traces.iter().any(|u| {
        u.id != t.id
            && u.layer == t.layer
            && same(&u.net_name, &t.net_name)
            && point_segment_distance(p[0], p[1], u.x1, u.y1, u.x2, u.y2)
                <= (t.width + u.width) / 2.0 + EPS
    }) {
        return EndpointContact::Trace;
    }
    match pour_at(t, p) {
        Some(pour) => EndpointContact::Pour(pour),
        None => EndpointContact::None,
    }
}

/// Same-net copper a trace end can reach, found without testing the end
/// against every pad, via and track on the board. Cells only narrow the
/// candidates (each item is filed under every cell its copper can reach);
/// `contact` then applies exactly the rule of `endpoint_contact`, so the
/// answers are the same.
pub struct ContactIndex<'a> {
    project: &'a Project,
    pads: &'a [(GerberFlash, bool)],
    traces: &'a [&'a BoardTrace],
    nets: HashMap<&'a str, NetCells>,
}

#[derive(Default)]
struct NetCells {
    pads: Cells,
    vias: Cells,
    traces: Cells,
}

/// Item indices by grid cell. An item whose extent spans too many cells
/// (bad coordinates) is kept aside and offered to every query.
#[derive(Default)]
struct Cells {
    cells: HashMap<(i64, i64), Vec<usize>>,
    everywhere: Vec<usize>,
}

const CONTACT_CELL: f64 = 50.0;
const MAX_CELL_SPAN: i64 = 256;

fn cell_range(lo: f64, hi: f64) -> Option<(i64, i64)> {
    let (a, b) = ((lo / CONTACT_CELL).floor(), (hi / CONTACT_CELL).floor());
    (a.is_finite() && b.is_finite() && b - a <= MAX_CELL_SPAN as f64)
        .then_some((a as i64, b as i64))
}

impl Cells {
    fn insert(&mut self, i: usize, centre: [f64; 2], other: [f64; 2], reach: f64) {
        let reach = reach.abs() + EPS;
        let x = cell_range(
            centre[0].min(other[0]) - reach,
            centre[0].max(other[0]) + reach,
        );
        let y = cell_range(
            centre[1].min(other[1]) - reach,
            centre[1].max(other[1]) + reach,
        );
        match (x, y) {
            (Some(x), Some(y)) => {
                for cx in x.0..=x.1 {
                    for cy in y.0..=y.1 {
                        self.cells.entry((cx, cy)).or_default().push(i);
                    }
                }
            }
            _ => self.everywhere.push(i),
        }
    }
    /// Whether `hit` holds for any item filed near `p` (within `reach`).
    fn any(&self, p: [f64; 2], reach: f64, mut hit: impl FnMut(usize) -> bool) -> bool {
        let reach = reach.abs() + EPS;
        if self.everywhere.iter().any(|&i| hit(i)) {
            return true;
        }
        let (Some(x), Some(y)) = (
            cell_range(p[0] - reach, p[0] + reach),
            cell_range(p[1] - reach, p[1] + reach),
        ) else {
            // A query that cannot be placed sees every item.
            return self.cells.values().flatten().any(|&i| hit(i));
        };
        for cx in x.0..=x.1 {
            for cy in y.0..=y.1 {
                if let Some(items) = self.cells.get(&(cx, cy)) {
                    if items.iter().any(|&i| hit(i)) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

impl<'a> ContactIndex<'a> {
    pub fn new(
        project: &'a Project,
        pads: &'a [(GerberFlash, bool)],
        traces: &'a [&'a BoardTrace],
    ) -> Self {
        let mut nets: HashMap<&str, NetCells> = HashMap::new();
        for (i, (pad, _)) in pads.iter().enumerate() {
            if let Some(net) = pad.net.as_deref() {
                let land = Land::from_pad(pad);
                // A rounded rectangle lies within this distance of its centre.
                let radius = land.hx.abs().hypot(land.hy.abs()) + land.r.abs();
                let c = [pad.cx, pad.cy];
                nets.entry(net).or_default().pads.insert(i, c, c, radius);
            }
        }
        for (i, v) in project.board.vias.iter().enumerate() {
            if let Some(net) = v.net_name.as_deref() {
                let c = [v.x, v.y];
                nets.entry(net)
                    .or_default()
                    .vias
                    .insert(i, c, c, v.diameter / 2.0);
            }
        }
        for (i, u) in traces.iter().enumerate() {
            if let Some(net) = u.net_name.as_deref() {
                nets.entry(net).or_default().traces.insert(
                    i,
                    [u.x1, u.y1],
                    [u.x2, u.y2],
                    u.width / 2.0,
                );
            }
        }
        Self {
            project,
            pads,
            traces,
            nets,
        }
    }

    /// `endpoint_contact` for one end of `t`, with the same answer.
    pub fn contact<P>(
        &self,
        t: &BoardTrace,
        p: [f64; 2],
        pour_at: impl FnOnce(&BoardTrace, [f64; 2]) -> Option<P>,
    ) -> EndpointContact<P> {
        let reach = t.width / 2.0 + EPS;
        if let Some(cells) = t.net_name.as_deref().and_then(|n| self.nets.get(n)) {
            if cells.pads.any(p, reach, |i| {
                let (pad, back) = &self.pads[i];
                same(&pad.net, &t.net_name)
                    && on_layer(pad, *back, &t.layer)
                    && Land::from_pad(pad).point_sdf(p[0], p[1]) <= t.width / 2.0 + EPS
            }) {
                return EndpointContact::Pad;
            }
            if cells.vias.any(p, reach, |i| {
                let v = &self.project.board.vias[i];
                same(&v.net_name, &t.net_name)
                    && distance(p, [v.x, v.y]) <= (t.width + v.diameter) / 2.0 + EPS
            }) {
                return EndpointContact::Via;
            }
            if cells.traces.any(p, reach, |i| {
                let u = self.traces[i];
                u.id != t.id
                    && u.layer == t.layer
                    && same(&u.net_name, &t.net_name)
                    && point_segment_distance(p[0], p[1], u.x1, u.y1, u.x2, u.y2)
                        <= (t.width + u.width) / 2.0 + EPS
            }) {
                return EndpointContact::Trace;
            }
        }
        match pour_at(t, p) {
            Some(pour) => EndpointContact::Pour(pour),
            None => EndpointContact::None,
        }
    }
}

/// A trace end whose only same-net copper is a pour.
#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct PourEntry {
    pub trace_id: String,
    pub x: f64,
    pub y: f64,
    pub net: String,
    pub layer: String,
    pub zone_ids: Vec<String>,
}

pub fn pour_entries(
    project: &Project,
    pads: &[(GerberFlash, bool)],
    pours: &[crate::board::RenderPour],
) -> Vec<PourEntry> {
    let copper_layers = crate::auto_router::copper_layers(project.board.layer_count);
    let traces: Vec<_> = project
        .board
        .traces
        .iter()
        .filter(|t| copper_layers.contains(&t.layer))
        .collect();
    let index = ContactIndex::new(project, pads, &traces);
    let mut out = Vec::new();
    for t in &traces {
        for p in ends(t) {
            let contact = index.contact(t, p, |t, p| {
                let probe = probe(t, p);
                let zones: Vec<_> = pours
                    .iter()
                    .filter(|pour| Some(&pour.net) == t.net_name.as_ref() && pour.layer == t.layer)
                    .filter(|pour| pour_contacts_trace(pour, &probe))
                    .collect();
                (!zones.is_empty()).then_some(zones)
            });
            if let EndpointContact::Pour(zones) = contact {
                out.push(PourEntry {
                    trace_id: t.id.clone(),
                    x: p[0],
                    y: p[1],
                    net: zones[0].net.clone(),
                    layer: zones[0].layer.clone(),
                    zone_ids: zones.iter().map(|z| z.id.clone()).collect(),
                });
            }
        }
    }
    out
}
fn covered_gap(regions: &[CopperRegion], t: &BoardTrace, other: &BoardTrace) -> bool {
    // Full centreline corridor containment, not merely same island membership.
    let (a, b) = closest_points_segment_segment(
        (t.x1, t.y1),
        (t.x2, t.y2),
        (other.x1, other.y1),
        (other.x2, other.y2),
    );
    let bridge = BoardTrace {
        x1: a.0,
        y1: a.1,
        x2: b.0,
        y2: b.1,
        width: 0.002,
        ..t.clone()
    };
    regions.iter().any(|r| {
        Some(&r.net_name) == t.net_name.as_ref() && r.layer == t.layer && r.covers_trace(&bridge)
    })
}
fn exposed_acute_corner(
    filled: &[CopperRegion],
    t: &BoardTrace,
    u: &BoardTrace,
    p: [f64; 2],
    v: [f64; 2],
    w: [f64; 2],
    cosine: f64,
) -> bool {
    // Intersect the two facing straight copper edges, not their centreline vertex.
    // A via/pad/pour can fill this notch, and a short ray can end in a rounded cap
    // before a notch exists. Neither is an exposed acute copper junction.
    let lv = v[0].hypot(v[1]);
    let lw = w[0].hypot(w[1]);
    let a = [v[0] / lv, v[1] / lv];
    let b = [w[0] / lw, w[1] / lw];
    let sin = (1.0 - cosine * cosine).sqrt();
    let offset = [
        (u.width * a[0] + t.width * b[0]) / (2.0 * sin),
        (u.width * a[1] + t.width * b[1]) / (2.0 * sin),
    ];
    if offset[0] * a[0] + offset[1] * a[1] > lv + EPS
        || offset[0] * b[0] + offset[1] * b[1] > lw + EPS
    {
        return false;
    }
    let bisector = [a[0] + b[0], a[1] + b[1]];
    let scale = 0.01 / bisector[0].hypot(bisector[1]);
    let probe = BoardTrace {
        width: 0.002,
        ..probe(
            t,
            [
                p[0] + offset[0] + bisector[0] * scale,
                p[1] + offset[1] + bisector[1] * scale,
            ],
        )
    };
    !filled.iter().any(|r| {
        r.layer == t.layer && Some(&r.net_name) == t.net_name.as_ref() && r.covers_trace(&probe)
    })
}

fn issue(
    DfmCheck { code, label, hint }: DfmCheck<'_>,
    a: IssueObject,
    b: IssueObject,
    layer: &str,
    gap: f64,
    loc: IssueLocation,
) -> ValidationIssue {
    advisory(
        DfmCheck { code, label, hint },
        [a, b],
        Some(layer),
        gap,
        1.0,
        1.6,
        Some(loc),
    )
}

// Routing-debris checks (house rule PCB-ROUTE-ANGLES). Canvas units: 10 = 1 mm.
const SHORT_SEGMENT: f64 = 3.0; // 0.3 mm
const ANGLE_TOLERANCE_DEG: f64 = 0.5;
const OVERLAP_MIN: f64 = 1.0; // 0.1 mm
const COLLINEAR_TOLERANCE: f64 = 0.05; // 5 um floor on the centreline offset

/// Debris findings start as Info: every DFM_* warning blocks fabrication
/// (`blocks_fabrication`), and these checks are new. Promote to Warning only
/// after existing boards are cleaned and the release gate is re-baselined.
fn debris_issue(
    DfmCheck { code, label, hint }: DfmCheck<'_>,
    t: &BoardTrace,
    other: IssueObject,
    point: [f64; 2],
    message: String,
    requirements: Vec<core_rs::IssueRequirement>,
) -> ValidationIssue {
    let mut finding = issue(
        DfmCheck { code, label, hint },
        trace_object(t),
        other,
        &t.layer,
        0.0,
        IssueLocation::default()
            .with_trace(&t.id)
            .with_point(point[0], point[1]),
    );
    finding.severity = core_rs::ValidationSeverity::Info;
    finding.message = message;
    finding.hint = Some(format!("{hint} Reported as info for now so existing fabrication gates are unchanged; clean it up before release."));
    let detail = finding.detail.as_mut().unwrap();
    detail.collision = None;
    detail.requirements = requirements;
    finding
}
fn requirement(field: &str, actual: String, required: &str) -> core_rs::IssueRequirement {
    core_rs::IssueRequirement {
        field: field.into(),
        actual_value: Some(actual),
        required_value: required.into(),
    }
}
fn length(t: &BoardTrace) -> f64 {
    distance([t.x1, t.y1], [t.x2, t.y2])
}
/// Deviation in degrees from the nearest horizontal/vertical/45-degree direction.
fn off_axis_degrees(t: &BoardTrace) -> Option<f64> {
    if length(t) < EPS {
        return None;
    }
    let a = (t.y2 - t.y1)
        .atan2(t.x2 - t.x1)
        .to_degrees()
        .rem_euclid(45.0);
    Some(a.min(45.0 - a))
}
/// True when the whole centreline lies inside same-net pad or via copper on
/// this layer (pad/via entry stubs, including pad-to-via joins).
fn inside_terminal_copper(project: &Project, pads: &[(GerberFlash, bool)], t: &BoardTrace) -> bool {
    let inside = |p: [f64; 2]| {
        pads.iter().any(|(pad, back)| {
            same(&pad.net, &t.net_name)
                && on_layer(pad, *back, &t.layer)
                && Land::from_pad(pad).point_sdf(p[0], p[1]) <= EPS
        }) || project.board.vias.iter().any(|v| {
            same(&v.net_name, &t.net_name) && distance(p, [v.x, v.y]) <= v.diameter / 2.0 + EPS
        })
    };
    (0..=8).all(|k| {
        let s = k as f64 / 8.0;
        inside([t.x1 + (t.x2 - t.x1) * s, t.y1 + (t.y2 - t.y1) * s])
    })
}
/// Overlap length and its midpoint when `u` lies on `t`'s centreline. Offsets up to
/// half the narrower width count as collinear: the copper bodies then mostly coincide
/// (e.g. a 10-70 um shifted retrace), which is still redundant duplicate copper.
fn collinear_overlap(t: &BoardTrace, u: &BoardTrace) -> Option<(f64, [f64; 2])> {
    let l = length(t);
    if l < EPS || length(u) < EPS {
        return None;
    }
    let n = [(t.x2 - t.x1) / l, (t.y2 - t.y1) / l];
    let offset = |p: [f64; 2]| ((p[0] - t.x1) * n[1] - (p[1] - t.y1) * n[0]).abs();
    let along = |p: [f64; 2]| (p[0] - t.x1) * n[0] + (p[1] - t.y1) * n[1];
    let [a, b] = ends(u);
    let tolerance = (t.width.min(u.width) / 2.0).max(COLLINEAR_TOLERANCE);
    if offset(a) > tolerance + EPS || offset(b) > tolerance + EPS {
        return None;
    }
    let lo = along(a).min(along(b)).max(0.0);
    let hi = along(a).max(along(b)).min(l);
    let mid = (lo + hi) / 2.0;
    (hi - lo > OVERLAP_MIN + EPS).then(|| (hi - lo, [t.x1 + n[0] * mid, t.y1 + n[1] * mid]))
}

fn clearance_issue(
    code: &str,
    label: &str,
    [a, b]: [IssueObject; 2],
    layer: &str,
    gap: f64,
    minimum: f64,
    loc: IssueLocation,
) -> ValidationIssue {
    let mut finding = issue(DfmCheck { code, label, hint: "Use the saved manufacturing clearance, including separated same-net copper. A generic DFM green-band target is not a fabrication minimum." }, a, b, layer, gap, loc);
    finding.message = format!(
        "{label}: {:.4} mm; required >= {:.4} mm (saved manufacturing rule)",
        gap / 10.0,
        minimum / 10.0
    );
    finding.hint = Some("The saved project manufacturing rule is authoritative; actual violations block fabrication. Electrical shorts and drill clearances remain independent checks.".into());
    let collision = finding.detail.as_mut().unwrap().collision.as_mut().unwrap();
    collision.required_gap_mm = Some(minimum / 10.0);
    collision.rule = Some("project_manufacturing_clearance".into());
    finding
}

pub fn geometry_issues(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    pads: &[(GerberFlash, bool)],
) -> Vec<ValidationIssue> {
    let mut out = Vec::new();
    let copper_layers = crate::auto_router::copper_layers(project.board.layer_count);
    let traces: Vec<_> = project
        .board
        .traces
        .iter()
        .filter(|t| copper_layers.contains(&t.layer))
        .collect();
    let regions = resolved_copper_regions(project, library);
    let filled = crate::common::pour_geometry::with_board_copper(project, pads, &regions);
    out.extend(crate::common::pour_neck::issues(
        project, pads, &regions, &filled,
    ));
    out.extend(crate::common::orphan_copper::issues(project, pads, &filled));
    for (pad, back) in pads {
        let mask_expansion =
            crate::board::part_mask_expansion(&project.board, pad.component_path.as_deref());
        let land = Land::from_pad(pad);
        for region in &regions {
            if !matches!(region.layer.as_str(), "front_copper" | "back_copper")
                || !on_layer(pad, *back, &region.layer)
            {
                continue;
            }
            let Some(gap) =
                region.external_land_gap(pad, MASK_CLEARANCE + mask_expansion, |a, b| {
                    measure::land_stroke_gap::<Copper, Copper>(land, a, b, 0.0).canvas()
                })
            else {
                continue;
            };
            let mask_gap = gap - mask_expansion;
            if gap > EPS && mask_gap < MASK_CLEARANCE - EPS {
                out.push(advisory(DfmCheck { code: "DFM_MASK_POUR_CLEARANCE", label: "Mask opening to pour edge", hint: "JLCPCB LDI allows 1:1 openings and requires 0.09 mm opening-to-neighboring-copper clearance. Embedded lands are not separate slits." }, [pad_object(pad), IssueObject {kind:"zone".into(),net_name:Some(region.net_name.clone()),..Default::default()}], Some(&region.layer), mask_gap, MASK_CLEARANCE, MASK_CLEARANCE, Some(IssueLocation::default().with_point(pad.cx,pad.cy))));
            }
        }
    }
    let contacts = ContactIndex::new(project, pads, &traces);
    for (i, t) in traces.iter().enumerate() {
        for u in &traces[i + 1..] {
            if t.layer != u.layer {
                continue;
            }
            let measurement = measure::stroke_pair(
                ends(t)[0],
                ends(t)[1],
                t.width,
                ends(u)[0],
                ends(u)[1],
                u.width,
                StrokeKernel::ClosestWitness,
            );
            let (a, _) = measurement.closest.expect("closest witness kernel");
            let gap = measurement.gap.canvas();
            if gap > EPS
                && gap < project.design_rules.min_clearance - EPS
                && !(same(&t.net_name, &u.net_name) && covered_gap(&filled, t, u))
            {
                out.push(clearance_issue(
                    "DFM_TRACE_SPACING",
                    "Trace edge spacing",
                    [trace_object(t), trace_object(u)],
                    &t.layer,
                    gap,
                    project.design_rules.min_clearance,
                    IssueLocation::default()
                        .with_trace(&t.id)
                        .with_point(a.0, a.1),
                ));
            }
            if !same(&t.net_name, &u.net_name) {
                continue;
            }
            if let Some((overlap, mid)) = collinear_overlap(t, u) {
                out.push(debris_issue(DfmCheck { code: "DFM_OVERLAPPING_TRACE", label: "Overlapping same-net trace", hint: "Redundant duplicate copper on one centreline. Remove the duplicate or merge the segments; widen a single trace instead of stacking copies." }, t, trace_object(u), mid, format!("Traces {} and {} overlap collinearly for {:.4} mm on {}", t.id, u.id, overlap / 10.0, t.layer), vec![requirement("collinear_overlap_mm", format!("{:.6}", overlap / 10.0), "<= 0.1"),
                         requirement("other_trace_id", u.id.clone(), "remove or merge the duplicate")]));
            }
            // Acute turns at a shared vertex, including a branch entering a retained trace interior.
            let mut vertices = Vec::new();
            for p in ends(t).into_iter().chain(ends(u)) {
                if vertices.iter().any(|q| distance(p, *q) < EPS) {
                    continue;
                }
                vertices.push(p);
                if point_segment_distance(p[0], p[1], t.x1, t.y1, t.x2, t.y2) > EPS
                    || point_segment_distance(p[0], p[1], u.x1, u.y1, u.x2, u.y2) > EPS
                {
                    continue;
                }
                for q in ends(t) {
                    for z in ends(u) {
                        let v = [q[0] - p[0], q[1] - p[1]];
                        let w = [z[0] - p[0], z[1] - p[1]];
                        let norm = v[0].hypot(v[1]) * w[0].hypot(w[1]);
                        if norm < EPS {
                            continue;
                        }
                        let cosine = (v[0] * w[0] + v[1] * w[1]) / norm;
                        if cosine > EPS
                            && cosine < 1.0 - EPS
                            && exposed_acute_corner(&filled, t, u, p, v, w, cosine)
                        {
                            let mut finding=issue(DfmCheck { code: "DFM_ACUTE_CORNER", label: "Acute copper junction", hint: "Replace the acute junction with a convex route; check retained as well as newly added copper." }, trace_object(t), trace_object(u), &t.layer, 0.0, IssueLocation::default().with_trace(&t.id).with_point(p[0],p[1]));
                            finding.message = format!(
                                "Acute copper junction: {:.2} degrees",
                                cosine.clamp(-1.0, 1.0).acos().to_degrees()
                            );
                            let detail = finding.detail.as_mut().unwrap();
                            detail.collision = None;
                            detail.requirements.push(core_rs::IssueRequirement {
                                field: "copper_junction_angle_degrees".into(),
                                actual_value: Some(format!(
                                    "{:.6}",
                                    cosine.clamp(-1.0, 1.0).acos().to_degrees()
                                )),
                                required_value: ">= 90 (collinear joins allowed)".into(),
                            });
                            detail.requirements.push(core_rs::IssueRequirement {
                                field: "other_trace_id".into(),
                                actual_value: Some(u.id.clone()),
                                required_value: "inspect the complete copper junction".into(),
                            });
                            out.push(finding);
                        }
                    }
                }
            }
        }
        for (pad, back) in pads {
            if !on_layer(pad, *back, &t.layer) {
                continue;
            }
            let gap = measure::land_stroke_gap::<Copper, Copper>(
                Land::from_pad(pad),
                ends(t)[0],
                ends(t)[1],
                t.width,
            )
            .canvas();
            let minimum = project.design_rules.pad_track_clearance(pad.plated);
            if gap > EPS && gap < minimum - EPS {
                // Same-island membership alone is insufficient: copper must fill the gap.
                let point = BoardTrace {
                    x1: pad.cx,
                    y1: pad.cy,
                    x2: pad.cx,
                    y2: pad.cy,
                    ..(*t).clone()
                };
                if same(&t.net_name, &pad.net) && covered_gap(&filled, t, &point) {
                    continue;
                }
                out.push(clearance_issue(
                    "DFM_TRACE_PAD_SPACING",
                    "Trace to pad copper spacing",
                    [trace_object(t), pad_object(pad)],
                    &t.layer,
                    gap,
                    minimum,
                    IssueLocation::default().with_trace(&t.id),
                ));
            }
        }
        for p in ends(t) {
            // One endpoint rule for both findings and the editor markers.
            let contact = contacts.contact(t, p, |t, p| in_pour(&regions, t, p));
            if matches!(contact, EndpointContact::Pour(_)) {
                out.push(debris_issue(DfmCheck { code: "DFM_POUR_ONLY_STUB", label: "Trace end connects only to pour", hint: "A pour-covered end is not a routed destination. Remove leftover reinforcement/stub copper; keep it only if it is a deliberate pad-to-pour tie whose other end reaches a pad or via." }, t, IssueObject { kind: "unconnected_endpoint".into(), ..Default::default() }, p, format!("Trace {} end on {} touches no same-net pad, via or trace; only the pour covers it", t.id, t.layer), vec![requirement("trace_endpoint_connection", "same-net pour only".into(), "same-net pad, via or trace")]));
            }
            if matches!(contact, EndpointContact::None) {
                let mut finding = issue(DfmCheck { code: "DFM_DANGLING_TRACE", label: "Trace end has no copper destination", hint: "Remove obsolete stubs or complete the intended connection. Full net connectivity alone does not clear this finding." }, trace_object(t), IssueObject{kind:"unconnected_endpoint".into(),..Default::default()}, &t.layer, 0.0, IssueLocation::default().with_trace(&t.id).with_point(p[0],p[1]));
                finding.message = "Trace end has no same-net copper destination".into();
                let detail = finding.detail.as_mut().unwrap();
                detail.collision = None;
                detail.requirements.push(core_rs::IssueRequirement {
                    field: "trace_endpoint_connection".into(),
                    actual_value: Some("none".into()),
                    required_value: "same-net pad, via, trace or resolved pour contact".into(),
                });
                out.push(finding);
            }
        }
        let len = length(t);
        let off_axis = off_axis_degrees(t).filter(|d| *d > ANGLE_TOLERANCE_DEG);
        if (len < SHORT_SEGMENT - EPS || off_axis.is_some())
            && !inside_terminal_copper(project, pads, t)
        {
            let mid = [(t.x1 + t.x2) / 2.0, (t.y1 + t.y2) / 2.0];
            if len < SHORT_SEGMENT - EPS {
                out.push(debris_issue(DfmCheck { code: "DFM_SHORT_SEGMENT", label: "Short trace segment", hint: "PCB-ROUTE-ANGLES: no sub-0.3 mm fragments. Merge the fragment into its neighbours or remove it. Segments whose centreline lies wholly inside same-net pad or via copper (pad/via entry stubs) are exempt." }, t, IssueObject::default(), mid, format!("Trace {} on {} is {:.4} mm long; house rule requires >= 0.3 mm", t.id, t.layer, len / 10.0), vec![requirement("segment_length_mm", format!("{:.6}", len / 10.0), ">= 0.3")]));
            }
            if let Some(deg) = off_axis {
                out.push(debris_issue(DfmCheck { code: "DFM_NON_45_SEGMENT", label: "Trace segment not at 0/45/90 degrees", hint: "PCB-ROUTE-ANGLES: route horizontal, vertical or 45-degree segments (0.5 degree tolerance). Segments wholly inside same-net pad or via copper are exempt." }, t, IssueObject::default(), mid, format!("Trace {} on {} is {:.2} degrees off the nearest 45-degree direction", t.id, t.layer, deg), vec![requirement("angle_deviation_degrees", format!("{deg:.6}"), "<= 0.5")]));
            }
        }
    }
    // Compare actual pad shapes and via annuli on every occupied layer.
    for (i, (p, back)) in pads.iter().enumerate() {
        if p.npth {
            continue;
        }
        for (q, qback) in &pads[i + 1..] {
            if q.npth || (!p.plated && !q.plated && back != qback) {
                continue;
            }
            let gap =
                measure::land_gap::<Copper, Copper>(Land::from_pad(p), Land::from_pad(q)).canvas();
            let minimum = project
                .design_rules
                .min_clearance
                .max(if same(&p.net, &q.net) { 0.0 } else { 1.5 });
            if gap > EPS
                && gap < minimum - EPS
                && !(same(&p.net, &q.net)
                    && filled.iter().any(|r| {
                        Some(&r.net_name) == p.net.as_ref()
                            && r.layer == side(if p.plated { *qback } else { *back })
                            && r.covers_land(p)
                            && r.covers_land(q)
                            && r.covers_trace(&BoardTrace {
                                id: String::new(),
                                net_name: p.net.clone(),
                                layer: r.layer.clone(),
                                width: 0.002,
                                x1: p.cx,
                                y1: p.cy,
                                x2: q.cx,
                                y2: q.cy,
                            })
                    }))
            {
                out.push(clearance_issue(
                    "DFM_PAD_SPACING",
                    "Pad copper spacing",
                    [pad_object(p), pad_object(q)],
                    side(if p.plated { *qback } else { *back }),
                    gap,
                    minimum,
                    IssueLocation::default().with_point(p.cx, p.cy),
                ));
            }
        }
        for v in &project.board.vias {
            let gap =
                measure::land_round::<Copper, Copper>(Land::from_pad(p), [v.x, v.y], v.diameter)
                    .signed_gap()
                    .canvas();
            let minimum = if same(&p.net, &v.net_name) {
                project.design_rules.min_clearance
            } else {
                project.design_rules.min_via_pad_clearance
            };
            if gap > EPS
                && gap < minimum - EPS
                && !(same(&p.net, &v.net_name)
                    && filled.iter().any(|r| {
                        Some(&r.net_name) == p.net.as_ref()
                            && r.layer == side(*back)
                            && r.covers_trace(&BoardTrace {
                                id: String::new(),
                                net_name: p.net.clone(),
                                layer: r.layer.clone(),
                                width: 0.002,
                                x1: v.x,
                                y1: v.y,
                                x2: p.cx,
                                y2: p.cy,
                            })
                    }))
            {
                out.push(clearance_issue(
                    "DFM_PAD_SPACING",
                    "Via annulus to pad copper spacing",
                    [via_object(v), pad_object(p)],
                    side(*back),
                    gap,
                    minimum,
                    IssueLocation::default()
                        .with_via(&v.id)
                        .with_point(v.x, v.y),
                ));
            }
        }
    }
    // Annular requirements are type-specific; never apply the component-PTH
    // target to vias merely because the external parser grouped them together.
    for v in &project.board.vias {
        let ring = measure::via_annular_width(v.diameter, v.drill).canvas();
        if ring < 0.75 - EPS {
            let mut finding=issue(DfmCheck { code: "DFM_VIA_ANNULAR_RING", label: "Via annular width", hint: "JLCPCB via diameter minus drill must be at least 0.10 mm; this profile uses the recommended 0.15 mm difference. Do not substitute the component PTH rule." }, via_object(v), IssueObject{kind:"drill".into(),id:Some(v.id.clone()),..Default::default()}, "all_copper", ring, IssueLocation::default().with_via(&v.id));
            finding.message = format!(
                "Via annular width {:.4} mm; profile target >= 0.075 mm",
                ring / 10.0
            );
            finding
                .detail
                .as_mut()
                .unwrap()
                .collision
                .as_mut()
                .unwrap()
                .required_gap_mm = Some(0.075);
            // 0.075 mm is preferred; 0.05 mm is the published via minimum.
            // Keep the preference visible without labelling it unmanufacturable.
            if ring >= 0.5 - EPS {
                finding = recommendation(finding);
            } else {
                finding
                    .detail
                    .as_mut()
                    .unwrap()
                    .collision
                    .as_mut()
                    .unwrap()
                    .required_gap_mm = Some(0.05);
                finding.message = format!(
                    "Via annular width {:.4} mm; JLCPCB minimum >= 0.05 mm",
                    ring / 10.0
                );
            }
            out.push(finding);
        }
    }
    for (p, back) in pads.iter().filter(|(p, _)| p.plated && !p.npth) {
        let margin = measure::component_annular_width(p).canvas();
        let target = if project.board.layer_count > 2 {
            2.0
        } else {
            2.5
        };
        if margin < target - EPS {
            let mut finding=issue(DfmCheck { code: "DFM_PTH_ANNULAR_RING", label: "Component PTH annular width", hint: "JLCPCB 1 oz profile: 0.20 mm recommended for multilayer component PTH, 0.25 mm for two layers. Heavier copper needs separate qualification." }, pad_object(p), IssueObject{kind:"drill".into(),part_id:p.component_path.clone(),pad:Some(p.pin.clone()),..Default::default()}, side(*back), margin, IssueLocation::default().with_point(p.cx,p.cy));
            finding.message = format!(
                "Component PTH annular width {:.4} mm; profile target >= {:.3} mm",
                margin / 10.0,
                target / 10.0
            );
            finding
                .detail
                .as_mut()
                .unwrap()
                .collision
                .as_mut()
                .unwrap()
                .required_gap_mm = Some(target / 10.0);
            let absolute_minimum = if project.board.layer_count > 2 {
                1.5
            } else {
                1.8
            };
            if margin >= absolute_minimum - EPS {
                finding = recommendation(finding);
            } else {
                finding
                    .detail
                    .as_mut()
                    .unwrap()
                    .collision
                    .as_mut()
                    .unwrap()
                    .required_gap_mm = Some(absolute_minimum / 10.0);
                finding.message = format!(
                    "Component PTH annular width {:.4} mm; JLCPCB minimum >= {:.3} mm",
                    margin / 10.0,
                    absolute_minimum / 10.0
                );
            }
            out.push(finding);
        }
    }
    for v in &project.board.vias {
        let mut layers = BTreeSet::new();
        // A real SMD terminal is functional even when its copper is exactly
        // the same size as the VIP annulus. Otherwise an equal-diameter BGA
        // land is erased from the layer count by extends_beyond_via below.
        // Bare annuli, mechanical/PTH holes and unassigned lands still do not
        // count; the separate filled/capped process gate remains mandatory.
        for (pad, back) in pads {
            if !pad.npth
                && !pad.plated
                && !pad.mechanical
                && pad.component_path.is_some()
                && !pad.pin.trim().is_empty()
                && same(&pad.net, &v.net_name)
                && Land::from_pad(pad).point_sdf(v.x, v.y) <= -v.drill / 2.0 + EPS
            {
                layers.insert(side(*back));
            }
        }
        for r in &filled {
            if Some(&r.net_name) == v.net_name.as_ref()
                && r.contacts_via(v)
                && r.extends_beyond_via(v)
            {
                layers.insert(r.layer.as_str());
            }
        }
        if layers.len() < 2 {
            let mut finding=issue(DfmCheck { code: "DFM_SINGLE_LAYER_VIA", label: "Via connects fewer than two copper layers", hint: "Count real same-net SMD terminals containing the drill and copper extending beyond the via's own annulus. Bare annuli alone do not count. Remove redundant holes and recheck their incident stubs; preserve intentional functional transitions. Filled/capped process verification is separate." }, via_object(v), IssueObject{kind:"copper_layers".into(),..Default::default()}, "all_copper", 0.0, IssueLocation::default().with_via(&v.id).with_point(v.x,v.y));
            finding.message = format!(
                "Via {} connects {} layer(s): {}",
                v.id,
                layers.len(),
                layers.iter().copied().collect::<Vec<_>>().join(", ")
            );
            let detail = finding.detail.as_mut().unwrap();
            detail.collision = None;
            detail.requirements.push(core_rs::IssueRequirement {
                field: "functional_copper_layer_count".into(),
                actual_value: Some(layers.len().to_string()),
                required_value: ">= 2".into(),
            });
            out.push(finding);
        }
    }
    out
}

