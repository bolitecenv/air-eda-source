//! Manufacturing checks, including same-net geometry and local topology.
//! Copper minima come from saved design rules, not JLCDFM's generic green band.
//! Values are canvas units (10 = 1 mm).
use super::{advisory, pad_object, recommendation, DfmCheck, Land, EPS};
use crate::common::footprint::GerberFlash;
use crate::common::geometry::{closest_points_segment_segment, point_segment_distance};
use crate::common::measurements::{self as measure, Copper, StrokeKernel};
use crate::common::pour_geometry::{pour_contacts_trace, resolved_copper_regions, CopperRegion};
use crate::ComponentFootprint;
use core_rs::{same_net, BoardTrace, BoardVia, ClearancePolicy, IssueLocation, IssueObject, Project, ValidationIssue};
use route_preview_rs::via_clearance::{check_via_vs_pad, ViaViolationKind};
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
            && v.connects_layer(&t.layer)
            && distance(p, [v.x, v.y]) <= (t.width + v.diameter_on(&t.layer)) / 2.0 + EPS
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
                    .insert(i, c, c, v.max_diameter() / 2.0);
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
                    && v.connects_layer(&t.layer)
                    && distance(p, [v.x, v.y]) <= (t.width + v.diameter_on(&t.layer)) / 2.0 + EPS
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
        bulge: 0.0,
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
            same(&v.net_name, &t.net_name)
                && v.connects_layer(&t.layer)
                && distance(p, [v.x, v.y]) <= v.diameter_on(&t.layer) / 2.0 + EPS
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
    let arc_chords: std::collections::HashSet<_> = project
        .board
        .traces
        .iter()
        .filter(|t| t.bulge != 0.)
        .flat_map(BoardTrace::chords)
        .map(|t| t.id)
        .collect();
    let linear = project.linear_copper();
    let project = linear.as_ref();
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
    let policy = ClearancePolicy::for_nets(
        &project.design_rules,
        traces
            .iter()
            .filter_map(|t| t.net_name.as_deref())
            .chain(pads.iter().filter_map(|(p, _)| p.net.as_deref()))
            .chain(project.board.vias.iter().filter_map(|v| v.net_name.as_deref())),
    );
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
            let same_trace_net = same(&t.net_name, &u.net_name);
            let minimum = if same_trace_net {
                project.design_rules.min_clearance
            } else {
                policy
                    .track_track(
                        t.net_name.as_deref(),
                        u.net_name.as_deref(),
                        &project.board.diff_pair_constraints,
                    )
                    .0
            };
            if gap > EPS
                && gap < minimum - EPS
                && !(same_trace_net && covered_gap(&filled, t, u))
            {
                out.push(clearance_issue(
                    "DFM_TRACE_SPACING",
                    "Trace edge spacing",
                    [trace_object(t), trace_object(u)],
                    &t.layer,
                    gap,
                    minimum,
                    IssueLocation::default()
                        .with_trace(&t.id)
                        .with_point(a.0, a.1),
                ));
            }
            if !same_trace_net {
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
            let same_pad_net = same(&t.net_name, &pad.net);
            let minimum = if same_pad_net {
                project.design_rules.pad_track_clearance(pad.plated)
            } else {
                policy.track_pad(t.net_name.as_deref(), pad.net.as_deref(), pad.plated)
            };
            if gap > EPS && gap < minimum - EPS {
                // Same-island membership alone is insufficient: copper must fill the gap.
                let point = BoardTrace {
                    x1: pad.cx,
                    y1: pad.cy,
                    x2: pad.cx,
                    y2: pad.cy,
                    ..(*t).clone()
                };
                if same_pad_net && covered_gap(&filled, t, &point) {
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
        // Chords are temporary collision geometry, not authored straight runs.
        if !arc_chords.contains(&t.id) && (len < SHORT_SEGMENT - EPS || off_axis.is_some())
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
            let same_pads_net = same(&p.net, &q.net);
            let minimum = if same_pads_net {
                project.design_rules.min_clearance
            } else {
                policy
                    .classes()
                    .between(project.design_rules.min_clearance.max(1.5), p.net.as_deref(), q.net.as_deref())
            };
            if gap > EPS
                && gap < minimum - EPS
                && !(same_pads_net
                    && filled.iter().any(|r| {
                        Some(&r.net_name) == p.net.as_ref()
                            && r.layer == side(if p.plated { *qback } else { *back })
                            && r.covers_land(p)
                            && r.covers_land(q)
                            && r.covers_trace(&BoardTrace {
                                bulge: 0.0,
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
            let layer = side(*back);
            let via_diam = if p.plated {
                v.max_diameter()
            } else {
                v.diameter_on(layer)
            };
            if via_diam <= 0.0 {
                continue;
            }
            let same_vp_net = same_net(p.net.as_deref(), v.net_name.as_deref());
            let minimum =
                policy.via_pad_for(v.net_name.as_deref(), p.net.as_deref(), v.is_through());
            if let Some((kind, gap)) = check_via_vs_pad(
                v.x,
                v.y,
                via_diam,
                &Land::from_pad(p).routing_land(),
                minimum,
                same_vp_net,
                EPS,
            ) {
                if matches!(
                    kind,
                    ViaViolationKind::SameNetPadSlit | ViaViolationKind::PadClearance
                ) && gap > EPS
                    && !(same_vp_net
                        && filled.iter().any(|r| {
                            Some(&r.net_name) == p.net.as_ref()
                                && r.layer == layer
                                && r.covers_trace(&BoardTrace {
                                    bulge: 0.0,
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
                        layer,
                        gap,
                        minimum,
                        IssueLocation::default()
                            .with_via(&v.id)
                            .with_point(v.x, v.y),
                    ));
                }
            }
        }
    }
    // Annular requirements are type-specific; never apply the component-PTH
    // target to vias merely because the external parser grouped them together.
    let via_copper_layers = core_rs::copper_layer_names(project.board.layer_count);
    for v in &project.board.vias {
        let via_diam = via_copper_layers
            .iter()
            .filter(|l| v.connects_layer(l))
            .map(|l| v.diameter_on(l))
            .fold(f64::INFINITY, f64::min);
        let via_diam = if via_diam.is_finite() { via_diam } else { v.diameter };
        let ring = measure::via_annular_width(via_diam, v.drill).canvas();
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
    // A shared annulus is a link, not a terminal. Peel unused spans
    // from both ends of a stack before counting functional layers.
    let vias = &project.board.vias;
    let mut terminals = Vec::with_capacity(vias.len());
    let mut links = vec![Vec::new(); vias.len()];
    for (i, v) in vias.iter().enumerate() {
        if !v.is_through() {
            for (j, other) in vias[..i].iter().enumerate() {
                if same(&v.net_name, &other.net_name)
                    && !v.drill_overlaps(other)
                    && crate::common::connectivity::vias_touch(v, other)
                {
                    for layer in v.shared_layers(other, &via_copper_layers) {
                        links[i].push((j, layer));
                        links[j].push((i, layer));
                    }
                }
            }
        }
    }
    for (i, v) in vias.iter().enumerate() {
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
                && v.connects_layer(side(*back))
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
                // A larger concentric landing can extend past the smaller
                // one without any actual trace or plane on this layer.
                && links[i].iter().all(|&(j, layer)| {
                    let other = &vias[j];
                    layer != r.layer || other.x != v.x || other.y != v.y
                        || other.diameter_on(layer) <= v.diameter_on(layer)
                        || r.extends_beyond_via(other)
                })
            {
                layers.insert(r.layer.as_str());
            }
        }
        terminals.push(layers);
    }

    // Queue neighbours after pruning a span. Count distinct layers, so two
    // barrels meeting the same face cannot supply both ends of a via.
    let mut active = vec![true; vias.len()];
    let mut pending: std::collections::VecDeque<_> = (0..vias.len()).collect();
    while let Some(i) = pending.pop_front() {
        if !active[i] { continue; }
        let v = &vias[i];
        let mut layers = terminals[i].clone();
        layers.extend(links[i].iter().filter_map(|&(j, layer)| active[j].then_some(layer)));
        if layers.len() < 2 {
            active[i] = false;
            pending.extend(links[i].iter().map(|&(j, _)| j));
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

#[cfg(test)]
mod tests {

    use super::*;

    fn trace(id: &str, layer: &str, a: [f64; 2], b: [f64; 2]) -> BoardTrace {
        BoardTrace {
            bulge: 0.0,
            id: id.into(),
            net_name: Some("N".into()),
            layer: layer.into(),
            width: 1.5,
            x1: a[0],
            y1: a[1],
            x2: b[0],
            y2: b[1],
        }
    }

    fn issues(p: &Project) -> Vec<ValidationIssue> {
        geometry_issues(p, &HashMap::new(), &[])
    }
    #[test]
    fn pad_and_pth_clearances_are_not_a_generic_green_band() {
        let mut p = Project::new("pad-minima");
        p.design_rules = core_rs::DesignRulesConfig::jlcpcb_four_layer();
        p.board.traces = vec![trace("a", "front_copper", [0., 0.], [20., 0.])];
        let mut land = pad();
        land.net = Some("other".into());
        let spacing = |p: &Project, land: &GerberFlash| {
            geometry_issues(p, &HashMap::new(), &[(land.clone(), false)])
                .into_iter()
                .find(|i| i.code == "DFM_TRACE_PAD_SPACING")
        };
        assert!(
            spacing(&p, &land).is_none(),
            "0.125 mm exceeds the saved SMD 0.10 mm minimum"
        );
        land.cy = 3.7;
        assert!(
            spacing(&p, &land).is_some(),
            "0.095 mm is below the SMD minimum"
        );
        land.cy = 4.;
        land.plated = true;
        let finding = spacing(&p, &land).unwrap();
        assert!(
            (finding
                .detail
                .unwrap()
                .collision
                .unwrap()
                .required_gap_mm
                .unwrap()
                - 0.28)
                .abs()
                < 1e-12
        );
    }
    #[test]
    fn same_net_spacing_and_connected_junction_are_distinct() {
        let mut p = Project::new("spacing");
        p.board.traces = vec![
            trace("a", "front_copper", [0., 0.], [20., 0.]),
            trace("b", "front_copper", [0., 1.6617], [20., 1.6617]),
        ];
        assert!(issues(&p).iter().any(|i| i.code == "DFM_TRACE_SPACING"));
        p.board.traces[1] = trace("b", "front_copper", [20., 0.], [20., 20.]);
        assert!(!issues(&p)
            .iter()
            .any(|i| i.code == "DFM_TRACE_SPACING" || i.code == "DFM_ACUTE_CORNER"));
    }
    #[test]
    fn retained_acute_corner_is_detected_and_convex_repair_clears_it() {
        let mut p = Project::new("corner");
        p.board.traces = vec![
            trace("neck", "back_copper", [149., 188.25], [152., 191.25]),
            trace("retained", "back_copper", [152., 191.25], [135., 191.25]),
        ];
        assert!(issues(&p).iter().any(|i| i.code == "DFM_ACUTE_CORNER"));
        p.board.traces[0].x2 = 146.;
        p.board.traces[1].x1 = 146.;
        assert!(!issues(&p).iter().any(|i| i.code == "DFM_ACUTE_CORNER"));
    }
    #[test]
    fn stacked_via_dead_ends_are_reported_in_one_pass() {
        let mut p = Project::new("stack");
        p.board.layer_count = 4;
        let layers = core_rs::copper_layer_names(4);
        for (i, span) in layers.windows(2).enumerate() {
            p.board.vias.push(BoardVia {
                id: format!("v{i}"), x: 10., y: 0.,
                diameter: if i == 1 { 3. } else { 2.25 },
                drill: 0.75, net_name: Some("N".into()),
                stack: Some(core_rs::ViaStack {
                    kind: core_rs::ViaKind::Micro,
                    start_layer: span[0].clone(), end_layer: span[1].clone(),
                    layer_diameters: Default::default(), filling: Some(true), capping: Some(true),
                }),
            });
        }
        let unused = |p: &Project| issues(p).into_iter()
            .filter(|i| i.code == "DFM_SINGLE_LAYER_VIA")
            .map(|i| i.location.unwrap().via_id.unwrap()).collect::<BTreeSet<_>>();
        p.board.traces.push(trace("a", "front_copper", [0., 0.], [10., 0.]));
        assert_eq!(unused(&p).len(), 3);
        p.board.traces.push(trace("b", "in1_copper", [10., 0.], [20., 0.]));
        assert_eq!(unused(&p), BTreeSet::from(["v1".into(), "v2".into()]));
        p.board.traces.push(trace("c", "back_copper", [10., 0.], [20., 0.]));
        assert!(unused(&p).is_empty());
        p.board.vias.reverse();
        assert!(unused(&p).is_empty());
    }

    #[test]
    fn via_needs_two_functional_layers_and_removal_exposes_stub() {
        let mut p = Project::new("via");
        p.board.vias = vec![BoardVia {
            id: "v".into(),
            x: 10.,
            y: 0.,
            diameter: 4.5,
            drill: 2.5,
            net_name: Some("N".into()),
            stack: None,
        }];
        p.board.traces = vec![trace("a", "front_copper", [0., 0.], [10., 0.])];
        assert!(issues(&p).iter().any(|i| i.code == "DFM_SINGLE_LAYER_VIA"));
        p.board
            .traces
            .push(trace("tiny", "back_copper", [10., 0.], [10.1, 0.]));
        assert!(issues(&p).iter().any(|i| i.code == "DFM_SINGLE_LAYER_VIA"));
        p.board.traces[1].x2 = 20.;
        assert!(!issues(&p).iter().any(|i| i.code == "DFM_SINGLE_LAYER_VIA"));
        p.board.vias.clear();
        assert!(
            issues(&p)
                .iter()
                .any(|i| i.code == "DFM_DANGLING_TRACE"
                    && i.location.as_ref().unwrap().x == Some(10.))
        );
    }
    #[test]
    fn via_in_pad_terminal_counts_without_waiving_two_functional_layers() {
        let mut p = Project::new("vip-terminal");
        p.board.layer_count = 8;
        p.board.vias.push(BoardVia {
            id: "vip".into(),
            x: 10.,
            y: 4.,
            diameter: 3.5,
            drill: 2.,
            net_name: Some("N".into()),
            stack: None,
        });
        p.board
            .traces
            .push(trace("escape", "in2_copper", [10., 4.], [30., 4.]));
        let mut land = pad();
        land.w = 3.5;
        land.h = 3.5;
        let single = |p: &Project, pads: &[(GerberFlash, bool)]| {
            geometry_issues(p, &HashMap::new(), pads)
                .iter()
                .any(|i| i.code == "DFM_SINGLE_LAYER_VIA")
        };
        assert!(single(&p, &[]), "a bare annulus is not a terminal");
        assert!(
            !single(&p, &[(land.clone(), false)]),
            "front BGA land plus inner escape is functional"
        );
        let mut unrelated = land.clone();
        unrelated.net = Some("OTHER".into());
        assert!(single(&p, &[(unrelated, false)]));
        let mut mechanical = land.clone();
        mechanical.mechanical = true;
        assert!(single(&p, &[(mechanical, false)]));
        let mut anonymous = land.clone();
        anonymous.component_path = None;
        assert!(single(&p, &[(anonymous, false)]));
        let mut too_small = land.clone();
        too_small.w = 1.5;
        too_small.h = 1.5;
        assert!(
            single(&p, &[(too_small, false)]),
            "drill must fit within the actual land"
        );
        p.board.traces[0].layer = "front_copper".into();
        assert!(
            single(&p, &[(land, false)]),
            "terminal and trace on the same layer are still one layer"
        );
    }
    #[test]
    fn trace_interior_contact_is_not_dangling() {
        let mut p = Project::new("junction");
        p.board.traces = vec![
            trace("a", "front_copper", [0., 0.], [20., 0.]),
            trace("b", "front_copper", [10., 10.], [10., 0.]),
        ];
        assert!(!issues(&p).iter().any(|i| i.code == "DFM_DANGLING_TRACE"
            && i.location.as_ref().unwrap().x == Some(10.)
            && i.location.as_ref().unwrap().y == Some(0.)));
    }

    fn codes(found: &[ValidationIssue], code: &str) -> Vec<ValidationIssue> {
        found.iter().filter(|i| i.code == code).cloned().collect()
    }
    #[test]
    fn short_fragment_fires_but_pad_and_via_entry_stubs_do_not() {
        let mut p = Project::new("short");
        p.board.traces = vec![
            trace("a", "front_copper", [0., 0.], [20., 0.]),
            trace("frag", "front_copper", [20., 0.], [22., 0.]),
            trace("b", "front_copper", [22., 0.], [40., 0.]),
        ];
        let short = codes(&issues(&p), "DFM_SHORT_SEGMENT");
        assert_eq!(short.len(), 1);
        assert_eq!(
            short[0].location.as_ref().unwrap().trace_id.as_deref(),
            Some("frag")
        );
        assert_eq!(short[0].location.as_ref().unwrap().x, Some(21.));
        p.board.traces[1].x2 = 23.;
        p.board.traces[2].x1 = 23.;
        assert!(
            codes(&issues(&p), "DFM_SHORT_SEGMENT").is_empty(),
            "exactly 0.3 mm passes"
        );
        // Pad-entry stub: 0.15 mm inside a 0.4 mm same-net land.
        p.board.traces = vec![trace("entry", "front_copper", [10., 4.], [11.5, 4.])];
        let pads = vec![(pad(), false)];
        let check = |p: &Project, pads: &[(GerberFlash, bool)]| {
            codes(
                &geometry_issues(p, &HashMap::new(), pads),
                "DFM_SHORT_SEGMENT",
            )
        };
        assert!(check(&p, &pads).is_empty(), "pad-entry stub is exempt");
        let mut foreign = pad();
        foreign.net = Some("OTHER".into());
        assert_eq!(
            check(&p, &[(foreign, false)]).len(),
            1,
            "foreign pad does not exempt"
        );
        p.board.traces[0].x2 = 12.5; // 0.25 mm, leaves the 0.2 mm-radius land
        assert_eq!(
            check(&p, &pads).len(),
            1,
            "a stub crossing the pad edge is a fragment"
        );
        // Via-entry stub on another layer.
        p.board.traces = vec![trace("via-entry", "back_copper", [30., 0.], [31., 0.])];
        p.board.vias.push(BoardVia {
            id: "v".into(),
            x: 30.,
            y: 0.,
            diameter: 4.5,
            drill: 2.5,
            net_name: Some("N".into()),
            stack: None,
        });
        assert!(check(&p, &[]).is_empty(), "via-entry stub is exempt");
    }
    #[test]
    fn off_axis_segment_fires_and_45_degree_routes_do_not() {
        let mut p = Project::new("angles");
        p.board.traces = vec![
            trace("h", "front_copper", [0., 0.], [20., 0.]),
            trace("d", "front_copper", [20., 0.], [30., 10.]),
            trace("v", "front_copper", [30., 10.], [30., 30.]),
            trace("nearly", "front_copper", [30., 30.], [50., 30.1]), // 0.29 degrees
            trace("d2", "front_copper", [50., 30.1], [40., 40.1]),
        ];
        assert!(codes(&issues(&p), "DFM_NON_45_SEGMENT").is_empty());
        p.board
            .traces
            .push(trace("skew", "front_copper", [40., 40.1], [60., 50.]));
        let bad = codes(&issues(&p), "DFM_NON_45_SEGMENT");
        assert_eq!(bad.len(), 1);
        assert_eq!(
            bad[0].location.as_ref().unwrap().trace_id.as_deref(),
            Some("skew")
        );
        assert!(bad[0].message.contains("degrees"));
    }
    #[test]
    fn collinear_same_net_duplicate_fires_but_end_to_end_and_other_nets_do_not() {
        let mut p = Project::new("overlap");
        p.board.traces = vec![
            trace("a", "back_copper", [0., 0.], [20., 0.]),
            trace("b", "back_copper", [20., 0.], [40., 0.]),
            trace("c", "back_copper", [39.5, 0.], [60., 0.]), // 0.05 mm overlap
        ];
        assert!(codes(&issues(&p), "DFM_OVERLAPPING_TRACE").is_empty());
        p.board
            .traces
            .push(trace("dup", "back_copper", [30., 0.], [5., 0.]));
        let dup = codes(&issues(&p), "DFM_OVERLAPPING_TRACE");
        assert_eq!(dup.len(), 2, "dup overlaps a (1.5 mm) and b (1.0 mm)");
        let ids: BTreeSet<_> = dup
            .iter()
            .map(|i| {
                let c = i
                    .detail
                    .as_ref()
                    .unwrap()
                    .requirements
                    .iter()
                    .find(|r| r.field == "other_trace_id")
                    .unwrap();
                (
                    i.location.as_ref().unwrap().trace_id.clone().unwrap(),
                    c.actual_value.clone().unwrap(),
                )
            })
            .collect();
        assert!(ids.contains(&("a".into(), "dup".into())));
        assert!(ids.contains(&("b".into(), "dup".into())));
        p.board.traces[3].net_name = Some("OTHER".into());
        assert!(
            codes(&issues(&p), "DFM_OVERLAPPING_TRACE").is_empty(),
            "foreign overlap is a short, not a duplicate"
        );
        p.board.traces[3].net_name = Some("N".into());
        p.board.traces[3].layer = "front_copper".into();
        assert!(
            codes(&issues(&p), "DFM_OVERLAPPING_TRACE").is_empty(),
            "other layer"
        );
        p.board.traces[3].layer = "back_copper".into();
        p.board.traces[3].y1 = 2.;
        p.board.traces[3].y2 = 2.;
        assert!(
            codes(&issues(&p), "DFM_OVERLAPPING_TRACE").is_empty(),
            "offset beyond half width is parallel, not duplicate"
        );
        p.board.traces[3].y1 = 0.3;
        p.board.traces[3].y2 = 0.3;
        assert_eq!(
            codes(&issues(&p), "DFM_OVERLAPPING_TRACE").len(),
            2,
            "a 30 um shifted retrace is still duplicate copper"
        );
    }
    fn pad() -> GerberFlash {
        GerberFlash {
            angle: 0.0,
            refdes: "P1".into(),
            component_path: Some("p1".into()),
            pin: "1".into(),
            net: Some("N".into()),
            mechanical: false,
            cx: 10.,
            cy: 4.,
            w: 4.,
            h: 4.,
            shape: "circle".into(),
            roundrect_rratio: 0.,
            plated: false,
            npth: false,
            hole_width: 0.,
            hole_height: 0.,
            hole_angle: 0.,
        }
    }
    #[test]
    fn same_island_does_not_hide_empty_trace_pad_gap_but_filled_gap_clears() {
        let mut p = Project::new("gap");
        p.board.traces = vec![
            trace("a", "front_copper", [0., 0.], [20., 0.]),
            trace("remote", "front_copper", [20., 0.], [20., 4.]),
            trace("pad-link", "front_copper", [20., 4.], [10., 4.]),
        ];
        let pads = vec![(pad(), false)];
        let check = |p: &Project| {
            geometry_issues(p, &HashMap::new(), &pads).iter().any(|i| {
                i.code == "DFM_TRACE_PAD_SPACING"
                    && i.location.as_ref().unwrap().trace_id.as_deref() == Some("a")
            })
        };
        assert!(
            check(&p),
            "a remote same-net connection must not hide the physical gap"
        );
        p.board
            .traces
            .push(trace("fill", "front_copper", [10., 0.], [10., 4.]));
        assert!(!check(&p));
    }
    #[test]
    fn acute_interior_junction_is_order_independent_on_inner_layers() {
        let mut p = Project::new("interior");
        p.board.layer_count = 6;
        p.board.traces = vec![
            trace("trunk", "in3_copper", [0., 0.], [20., 0.]),
            trace("branch", "in3_copper", [10., 0.], [15., 5.]),
        ];
        assert_eq!(
            issues(&p)
                .iter()
                .filter(|i| i.code == "DFM_ACUTE_CORNER")
                .count(),
            1
        );
        p.board.traces.reverse();
        assert_eq!(
            issues(&p)
                .iter()
                .filter(|i| i.code == "DFM_ACUTE_CORNER")
                .count(),
            1
        );
    }
    #[test]
    fn via_and_component_hole_annular_targets_are_distinct() {
        let mut p = Project::new("annular");
        p.board.layer_count = 4;
        p.board.vias.push(BoardVia {
            id: "via".into(),
            x: 50.,
            y: 50.,
            diameter: 4.5,
            drill: 2.5,
            net_name: Some("N".into()),
            stack: None,
        });
        let mut land = pad();
        land.plated = true;
        land.w = 4.5;
        land.h = 4.5;
        land.hole_width = 2.5;
        land.hole_height = 2.5;
        let mut pads = vec![(land, false)];
        let check =
            |p: &Project, pads: &[(GerberFlash, bool)]| geometry_issues(p, &HashMap::new(), pads);
        let findings = check(&p, &pads);
        assert!(!findings.iter().any(|i| i.code == "DFM_VIA_ANNULAR_RING"));
        assert!(findings.iter().any(|i| i.code == "DFM_PTH_ANNULAR_RING"));
        p.board.vias[0].diameter = 3.9;
        assert!(check(&p, &pads)
            .iter()
            .any(|i| i.code == "DFM_VIA_ANNULAR_RING"));
        pads[0].0.w = 6.5;
        pads[0].0.h = 6.5;
        assert!(!check(&p, &pads)
            .iter()
            .any(|i| i.code == "DFM_PTH_ANNULAR_RING"));
    }
    #[test]
    fn pour_filled_gap_and_pour_connected_ends_are_not_defects() {
        let mut p = Project::new("pour");
        p.board.traces = vec![
            trace("a", "front_copper", [0., 0.], [20., 0.]),
            trace("b", "front_copper", [0., 2.], [20., 2.]),
        ];
        p.board.zones.push(core_rs::BoardZone {
            id: "z".into(),
            layer: "front_copper".into(),
            net_name: "N".into(),
            outline: vec![[-10., -10.], [30., -10.], [30., 10.], [-10., 10.]],
            clearance: 0.,
            edge_clearance: 0.,
            thermal_relief: false,
            spoke_width: 0.,
        });
        assert!(!issues(&p)
            .iter()
            .any(|i| i.code == "DFM_TRACE_SPACING" || i.code == "DFM_DANGLING_TRACE"));
    }
    #[test]
    fn pour_entry_is_an_end_whose_only_same_net_copper_is_the_pour() {
        let mut p = Project::new("pour-entry");
        p.board.traces = vec![
            // Enters the pour at (5, 0); the far end is open board.
            trace("entry", "front_copper", [-30., 0.], [5., 0.]),
            // Both ends inside the pour, but one meets a via and one a pad.
            trace("via-end", "front_copper", [0., 5.], [10., 5.]),
            // Interior junction: the end lands on another trace, not the pour.
            trace("tee", "front_copper", [3., -5.], [3., 0.]),
            // Same place, different net: the pour is no destination for it,
            // and its clearance knock-out cuts the pour around it.
            BoardTrace {
                bulge: 0.0,
                net_name: Some("OTHER".into()),
                ..trace("foreign", "front_copper", [-30., 8.], [15., 8.])
            },
            // Ends inside that knock-out: over the pour outline, but on no copper.
            trace("cut", "front_copper", [15., 30.], [15., 8.5]),
            // A pour on the other side does not take a front-copper end.
            trace("wrong-layer", "front_copper", [40., 0.], [60., 0.]),
        ];
        p.board.vias.push(BoardVia {
            id: "v".into(),
            x: 0.,
            y: 5.,
            diameter: 4.,
            drill: 2.,
            net_name: Some("N".into()),
            stack: None,
        });
        let mut land = pad();
        land.cx = 10.;
        land.cy = 5.;
        let pads = vec![(land, false)];
        let zone = |id: &str, layer: &str, x0: f64, x1: f64| core_rs::BoardZone {
            id: id.into(),
            layer: layer.into(),
            net_name: "N".into(),
            outline: vec![[x0, -10.], [x1, -10.], [x1, 10.], [x0, 10.]],
            clearance: 2.,
            edge_clearance: 0.,
            thermal_relief: false,
            spoke_width: 0.,
        };
        p.board.zones = vec![
            zone("z", "front_copper", -10., 20.),
            zone("zb", "back_copper", 30., 70.),
        ];
        let regions = resolved_copper_regions(&p, &HashMap::new());
        let pours = crate::board::build_board_render_model(&p, &HashMap::new()).pours;
        // The editor's local fill and DRC's resolved regions are one answer.
        for t in &p.board.traces {
            for end in ends(t) {
                let local = pours.iter().any(|z| {
                    Some(&z.net) == t.net_name.as_ref()
                        && z.layer == t.layer
                        && pour_contacts_trace(z, &probe(t, end))
                });
                assert_eq!(
                    local,
                    in_pour(&regions, t, end).is_some(),
                    "{} at {:?}",
                    t.id,
                    end
                );
            }
        }
        let traces: Vec<_> = p.board.traces.iter().collect();
        let kind = |id: &str, end: usize| {
            let t = p.board.traces.iter().find(|t| t.id == id).unwrap();
            match endpoint_contact(&p, &pads, &traces, t, ends(t)[end], |t, p| {
                in_pour(&regions, t, p)
            }) {
                EndpointContact::Pad => "pad",
                EndpointContact::Via => "via",
                EndpointContact::Trace => "trace",
                EndpointContact::Pour(_) => "pour",
                EndpointContact::None => "none",
            }
        };
        assert_eq!(kind("entry", 1), "pour");
        assert_eq!(kind("via-end", 0), "via");
        assert_eq!(kind("via-end", 1), "pad");
        assert_eq!(kind("tee", 1), "trace");
        assert_eq!(kind("tee", 0), "pour");
        assert_eq!(kind("foreign", 1), "none");
        assert_eq!(kind("wrong-layer", 0), "none");
        assert_eq!(kind("cut", 1), "none");
        let entries = pour_entries(&p, &pads, &pours);
        assert_eq!(
            entries
                .iter()
                .map(|e| (e.trace_id.as_str(), e.x, e.y))
                .collect::<Vec<_>>(),
            vec![("entry", 5., 0.), ("tee", 3., -5.)],
        );
        assert_eq!(
            (entries[0].net.as_str(), entries[0].layer.as_str()),
            ("N", "front_copper")
        );
        assert_eq!(entries[0].zone_ids, vec!["z".to_string()]);
        // The marker and the DRC finding are one rule: a pour entry is never dangling,
        // and the open far end of the same trace is.
        let dangling: Vec<_> = geometry_issues(&p, &HashMap::new(), &pads)
            .into_iter()
            .filter(|i| i.code == "DFM_DANGLING_TRACE")
            .map(|i| {
                let l = i.location.unwrap();
                (l.trace_id.unwrap(), l.x.unwrap(), l.y.unwrap())
            })
            .collect();
        for e in &entries {
            assert!(!dangling
                .iter()
                .any(|(id, x, y)| id == &e.trace_id && *x == e.x && *y == e.y));
        }
        assert!(dangling
            .iter()
            .any(|(id, x, _)| id == "entry" && *x == -30.));
        // Each editor marker is exactly one DFM_POUR_ONLY_STUB finding.
        let mut stubs: Vec<_> = geometry_issues(&p, &HashMap::new(), &pads)
            .into_iter()
            .filter(|i| i.code == "DFM_POUR_ONLY_STUB")
            .map(|i| {
                let l = i.location.unwrap();
                (l.trace_id.unwrap(), l.x.unwrap(), l.y.unwrap())
            })
            .collect();
        stubs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut marked: Vec<_> = entries
            .iter()
            .map(|e| (e.trace_id.clone(), e.x, e.y))
            .collect();
        marked.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(stubs, marked);
    }
    #[test]
    fn via_land_covering_the_notch_prevents_false_acute_corner() {
        let mut p = Project::new("covered-corner");
        p.board.traces = vec![
            trace("a", "front_copper", [0., 0.], [20., 0.]),
            trace("b", "front_copper", [0., 0.], [20., 20.]),
        ];
        assert!(issues(&p).iter().any(|i| i.code == "DFM_ACUTE_CORNER"));
        p.board.vias.push(BoardVia {
            id: "v".into(),
            x: 0.,
            y: 0.,
            diameter: 4.5,
            drill: 2.5,
            net_name: Some("N".into()),
            stack: None,
        });
        assert!(!issues(&p).iter().any(|i| i.code == "DFM_ACUTE_CORNER"));
        // A small land touching only the centreline vertex must not hide the notch.
        p.board.vias[0].diameter = 2.;
        p.board.vias[0].drill = 1.;
        assert!(issues(&p).iter().any(|i| i.code == "DFM_ACUTE_CORNER"));
    }

    /// The index answers exactly as the linear scan, including touching
    /// within EPS, long and degenerate tracks, rotated lands, unnamed nets
    /// and coordinates far outside the board.
    #[test]
    fn the_contact_index_answers_as_the_linear_scan() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let nets = [Some("A"), Some("B"), Some("GND"), None];
        let layers = ["front_copper", "back_copper", "in1_copper"];
        let mut seen = [0; 5];
        for round in 0..40 {
            let mut p = Project::new("index");
            p.board.layer_count = 4;
            let pick = |n: usize, r: f64| ((r * n as f64) as usize).min(n - 1);
            let span = if round % 5 == 0 { 2000.0 } else { 200.0 };
            let point = |next: &mut dyn FnMut() -> f64| {
                // Snap some coordinates so ends meet exactly.
                let v = [next() * span, next() * span];
                if next() < 0.3 {
                    [(v[0] / 5.0).round() * 5.0, (v[1] / 5.0).round() * 5.0]
                } else {
                    v
                }
            };
            for i in 0..120 {
                let a = point(&mut next);
                let b = match next() {
                    r if r < 0.1 => a,
                    r if r < 0.2 => [a[0] + 3000.0 * next(), a[1]],
                    _ => [a[0] + 30.0 * (next() - 0.5), a[1] + 30.0 * (next() - 0.5)],
                };
                p.board.traces.push(BoardTrace {
                    bulge: 0.0,
                    id: format!("t{i}"),
                    net_name: nets[pick(4, next())].map(Into::into),
                    layer: layers[pick(3, next())].into(),
                    width: 0.5 + 3.0 * next(),
                    x1: a[0],
                    y1: a[1],
                    x2: b[0],
                    y2: b[1],
                });
            }
            if round == 1 {
                p.board.traces[0].x2 = 1e12;
            }
            for i in 0..30 {
                let c = point(&mut next);
                p.board.vias.push(BoardVia {
                    id: format!("v{i}"),
                    x: c[0],
                    y: c[1],
                    diameter: 2.0 + 4.0 * next(),
                    drill: 1.0,
                    net_name: nets[pick(4, next())].map(Into::into),
                    stack: None,
                });
            }
            let shapes = ["circle", "oval", "roundrect", "rect"];
            let pads: Vec<(GerberFlash, bool)> = (0..40)
                .map(|_| {
                    let c = point(&mut next);
                    let mut f = pad();
                    f.cx = c[0];
                    f.cy = c[1];
                    f.w = 1.0 + 20.0 * next();
                    f.h = 1.0 + 20.0 * next();
                    f.angle = 360.0 * next();
                    f.shape = shapes[pick(4, next())].into();
                    f.roundrect_rratio = next();
                    f.plated = next() < 0.3;
                    f.net = nets[pick(4, next())].map(Into::into);
                    (f, next() < 0.5)
                })
                .collect();
            let traces: Vec<_> = p.board.traces.iter().collect();
            let index = ContactIndex::new(&p, &pads, &traces);
            let kind = |c: EndpointContact<()>| match c {
                EndpointContact::Pad => 0,
                EndpointContact::Via => 1,
                EndpointContact::Trace => 2,
                EndpointContact::Pour(()) => 3,
                EndpointContact::None => 4,
            };
            for t in &traces {
                for end in ends(t) {
                    let linear = kind(endpoint_contact(&p, &pads, &traces, t, end, |_, _| None));
                    let indexed = kind(index.contact(t, end, |_, _| None));
                    assert_eq!(linear, indexed, "round {round} trace {} end {end:?}", t.id);
                    seen[linear] += 1;
                }
            }
        }
        assert!(
            seen[0] > 0 && seen[1] > 0 && seen[2] > 0 && seen[4] > 0,
            "{seen:?}"
        );
    }
}
