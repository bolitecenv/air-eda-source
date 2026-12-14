//! Positive pour geometry shared by manufacturing export and PCB connectivity.
use crate::board::{PourKnockout, RenderPour};
use crate::common::footprint::GerberFlash;
use crate::ComponentFootprint;
use core_rs::{BoardTrace, BoardVia, Project};
use i_overlay::{
    core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule},
    i_float::int::point::IntPoint,
    i_shape::int::shape::{IntContour, IntShapes},
};
use std::collections::{BTreeMap, HashMap};

pub fn output_coord(mm: f64) -> i64 {
    (mm * 10000.0).round() as i64
}

// Resolve each pour's positive copper on the output integer grid BEFORE
// emitting G36 regions. Independently rounding a dark outline and a clipped
// clear region leaves conductive slivers along diagonal shared boundaries.
pub fn contour_area2(points: &[IntPoint<i64>]) -> i128 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
        .map(|(a, b)| a.x as i128 * b.y as i128 - b.x as i128 * a.y as i128)
        .sum()
}

fn knockout_polygon(knockout: &PourKnockout) -> Vec<[f64; 2]> {
    const N: usize = 64;
    let grow = 1.0 / (std::f64::consts::PI / N as f64).cos();
    let arc = |x: f64, y: f64, r: f64, start: f64, steps: usize| {
        (0..=steps)
            .map(|i| {
                let a = start + std::f64::consts::TAU * i as f64 / N as f64;
                [x + r * grow * a.cos(), y + r * grow * a.sin()]
            })
            .collect::<Vec<_>>()
    };
    match *knockout {
        PourKnockout::Rect { x, y, w, h } => vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
        PourKnockout::Disc { x, y, r } => {
            let mut p = arc(x, y, r, 0.0, N);
            p.pop();
            p
        }
        PourKnockout::Track {
            x1,
            y1,
            x2,
            y2,
            width,
        } => {
            let heading = (y2 - y1).atan2(x2 - x1);
            let quarter = std::f64::consts::FRAC_PI_2;
            let mut p = arc(x2, y2, width / 2.0, heading - quarter, N / 2);
            p.extend(arc(x1, y1, width / 2.0, heading + quarter, N / 2));
            p
        }
    }
}

pub fn filled_pour_shapes(
    pour: &RenderPour,
    tx: &impl Fn(f64) -> f64,
    ty: &impl Fn(f64) -> f64,
) -> IntShapes<i64> {
    filled_pour_shapes_within(pour, tx, ty, None)
}

fn polygon_bounds(points: &[[f64; 2]]) -> [f64; 4] {
    points
        .iter()
        .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
            [
                b[0].min(p[0]),
                b[1].min(p[1]),
                b[2].max(p[0]),
                b[3].max(p[1]),
            ]
        })
}

fn bounds_meet(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] <= b[2] && a[2] >= b[0] && a[1] <= b[3] && a[3] >= b[1]
}

/// `ring` cut to the rectangle `[x0, y0, x1, y1]` (Sutherland-Hodgman). The
/// result can run along the rectangle's edge twice where the ring left and
/// re-entered, but every point inside the rectangle keeps its winding.
fn clip_ring(ring: &[[f64; 2]], rect: [f64; 4]) -> Vec<[f64; 2]> {
    let mut out = ring.to_vec();
    for side in 0..4 {
        let input = std::mem::take(&mut out);
        let Some(&last) = input.last() else { break };
        let inside = |p: [f64; 2]| match side {
            0 => p[0] >= rect[0],
            1 => p[0] <= rect[2],
            2 => p[1] >= rect[1],
            _ => p[1] <= rect[3],
        };
        let cross = |a: [f64; 2], b: [f64; 2]| {
            if side < 2 {
                let x = if side == 0 { rect[0] } else { rect[2] };
                [x, a[1] + (x - a[0]) / (b[0] - a[0]) * (b[1] - a[1])]
            } else {
                let y = if side == 2 { rect[1] } else { rect[3] };
                [a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]), y]
            }
        };
        let mut prev = last;
        for &cur in &input {
            match (inside(prev), inside(cur)) {
                (true, true) => out.push(cur),
                (false, true) => {
                    out.push(cross(prev, cur));
                    out.push(cur);
                }
                (true, false) => out.push(cross(prev, cur)),
                (false, false) => {}
            }
            prev = cur;
        }
    }
    out
}

/// The pour's positive copper, optionally resolved only inside `window`
/// (canvas units). Fill has no island removal, so a knockout or spoke whose
/// bounds miss the window cannot change the copper inside it: the result is
/// exact there and much cheaper than subtracting every knockout on the board.
fn filled_pour_shapes_within(
    pour: &RenderPour,
    tx: &impl Fn(f64) -> f64,
    ty: &impl Fn(f64) -> f64,
    window: Option<[f64; 4]>,
) -> IntShapes<i64> {
    let near = |points: &[[f64; 2]]| window.is_none_or(|w| bounds_meet(polygon_bounds(points), w));
    let contour = |points: &[[f64; 2]]| -> IntContour<i64> {
        let mut p: Vec<_> = points
            .iter()
            .map(|p| IntPoint::new(output_coord(tx(p[0])), output_coord(ty(p[1]))))
            .collect();
        p.dedup();
        if contour_area2(&p) < 0 {
            p.reverse();
        }
        p
    };
    if let Some(regions) = &pour.regions {
        // A region lies within its outline's bounds, holes included, so one
        // whose outline misses the window adds no winding inside it: leaving
        // it out changes nothing there, and spares normalising the whole fill.
        // Each ring is also cut to the window, grown by its own size so a
        // probe's polygonal ends stay well inside: cutting a ring to a
        // rectangle keeps its winding at every point inside the rectangle,
        // and a large fill is not normalised whole for every small probe.
        let clip = window.map(|w| {
            let grow = (w[2] - w[0]) + (w[3] - w[1]);
            [w[0] - grow, w[1] - grow, w[2] + grow, w[3] + grow]
        });
        let ring = |points: &[[f64; 2]]| match clip {
            Some(rect) => contour(&clip_ring(points, rect)),
            None => contour(points),
        };
        let shapes: IntShapes<i64> = regions
            .iter()
            .filter(|s| clip.is_none_or(|c| bounds_meet(polygon_bounds(&s.outline), c)))
            .map(|s| {
                let mut rings = vec![ring(&s.outline)];
                rings.extend(s.holes.iter().map(|hole| {
                    let mut r = ring(hole);
                    r.reverse();
                    r
                }));
                if clip.is_some() {
                    // A ring wholly outside the window is cut to nothing.
                    rings.retain(|r| r.len() >= 3);
                }
                rings
            })
            .filter(|rings| !rings.is_empty())
            .collect();
        let mut overlay = Overlay::from_subj(&shapes);
        overlay.options.ogc = true;
        return overlay.overlay(OverlayRule::Subject, FillRule::NonZero);
    }
    let subject = contour(&pour.outline);
    let mut clips: Vec<_> = pour
        .knockouts
        .iter()
        .map(knockout_polygon)
        .filter(|k| near(k))
        .map(|k| contour(&k))
        .collect();
    if pour.edge_clearance > 0.0 {
        for (a, b) in pour
            .outline
            .iter()
            .zip(pour.outline.iter().cycle().skip(1))
            .take(pour.outline.len())
        {
            let edge = knockout_polygon(&PourKnockout::Track {
                x1: a[0],
                y1: a[1],
                x2: b[0],
                y2: b[1],
                width: 2.0 * pour.edge_clearance,
            });
            if near(&edge) {
                clips.push(contour(&edge));
            }
        }
    }
    let mut overlay = Overlay::from_subj_and_clip(&subject, &clips);
    overlay.options.ogc = true;
    let mut shapes = overlay.overlay(OverlayRule::Difference, FillRule::NonZero);
    for spoke in &pour.spokes {
        let rect = [
            [spoke.x, spoke.y],
            [spoke.x + spoke.w, spoke.y],
            [spoke.x + spoke.w, spoke.y + spoke.h],
            [spoke.x, spoke.y + spoke.h],
        ];
        if near(&rect) {
            shapes.push(vec![contour(&rect)]);
        }
    }
    shapes
}

/// Whether `trace` has positive-area contact with this pour's copper: the
/// answer `CopperRegion::contacts_trace` gives on the resolved regions of the
/// pour's (net, layer) group, which is the union of its pours' fills.
/// Resolves only the fill under the trace, so a caller testing a few points
/// does not pay for every pour's full knockout subtraction.
pub fn pour_contacts_trace(pour: &RenderPour, trace: &BoardTrace) -> bool {
    if pour.outline.len() < 3 {
        return false;
    }
    let r = trace.width / 2.0 + 0.01;
    let window = [
        trace.x1.min(trace.x2) - r,
        trace.y1.min(trace.y2) - r,
        trace.x1.max(trace.x2) + r,
        trace.y1.max(trace.y2) + r,
    ];
    if pour.regions.is_none() && !bounds_meet(polygon_bounds(&pour.outline), window) {
        return false;
    }
    let shapes = filled_pour_shapes_within(pour, &|x| x / 10.0, &|y| y / 10.0, Some(window));
    let body = vec![trace_contour(trace)];
    let shape_bounds = bounds(&shapes.iter().flatten().cloned().collect::<Vec<_>>());
    if shapes.is_empty() || !overlaps(shape_bounds, bounds(&body)) {
        return false;
    }
    let mut overlay = Overlay::from_subj_and_clip(&shapes, &body);
    overlay.options.ogc = true;
    !overlay
        .overlay(OverlayRule::Intersect, FillRule::NonZero)
        .is_empty()
}

/// A region's edges by horizontal band. Any edge whose y-span meets a band's
/// rows is listed in that band, so the edges meeting given rows are all in
/// the bands those rows fall in (some in several of them).
#[derive(Clone)]
struct EdgeBands {
    edges: Vec<(IntPoint<i64>, IntPoint<i64>)>,
    bands: Vec<Vec<u32>>,
    y0: i64,
    height: i64,
}

impl EdgeBands {
    fn band_of(&self, y: i64) -> usize {
        ((y - self.y0) / self.height) as usize
    }
}

/// One connected positive-copper region, after clearances and thermal spokes.
/// Holes stay holes; an authored polygon may produce several independent nodes.
#[derive(Clone)]
pub struct CopperRegion {
    pub net_name: String,
    pub layer: String,
    pub zone_ids: Vec<String>,
    shape: Vec<Vec<IntPoint<i64>>>,
    bounds: [i64; 4],
    /// Built on the first edge query of a large region.
    index: std::sync::OnceLock<EdgeBands>,
}

fn bounds(contours: &[Vec<IntPoint<i64>>]) -> [i64; 4] {
    let mut b = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
    for p in contours.iter().flatten() {
        b[0] = b[0].min(p.x);
        b[1] = b[1].min(p.y);
        b[2] = b[2].max(p.x);
        b[3] = b[3].max(p.y);
    }
    b
}

fn overlaps(a: [i64; 4], b: [i64; 4]) -> bool {
    a[0] <= b[2] && a[2] >= b[0] && a[1] <= b[3] && a[3] >= b[1]
}

fn contains_bounds(outer: [i64; 4], inner: [i64; 4]) -> bool {
    outer[0] <= inner[0] && outer[1] <= inner[1] && outer[2] >= inner[2] && outer[3] >= inner[3]
}

/// A valid shape (outer contour, holes inside it) encloses positive area.
fn positive_area(shape: &[Vec<IntPoint<i64>>]) -> bool {
    let Some((outer, holes)) = shape.split_first() else {
        return false;
    };
    outer.len() >= 3
        && contour_area2(outer).abs() > holes.iter().map(|h| contour_area2(h).abs()).sum::<i128>()
}

fn area_intersection(a: &[Vec<IntPoint<i64>>], b: &[Vec<IntPoint<i64>>]) -> bool {
    if !overlaps(bounds(a), bounds(b)) {
        return false;
    }
    let mut overlay = Overlay::from_subj_and_clip(a, b);
    overlay.options.ogc = true;
    !overlay
        .overlay(OverlayRule::Intersect, FillRule::NonZero)
        .is_empty()
}

pub fn resolved_copper_regions(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<CopperRegion> {
    resolved_copper_regions_with_fill_validity(project, library, None)
}

/// See `build_board_pours_with_fill_validity`.
pub fn resolved_copper_regions_with_fill_validity(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    known_fill_validity: Option<bool>,
) -> Vec<CopperRegion> {
    let pours =
        crate::board::build_board_pours_with_fill_validity(project, library, known_fill_validity);
    grouped_pours(pours)
        .into_iter()
        .flat_map(|((net_name, layer), pours)| group_cache::regions(net_name, layer, &pours))
        .collect()
}

/// The pours that make regions, by (net, layer) in that order, each group in
/// board order.
fn grouped_pours(pours: Vec<RenderPour>) -> BTreeMap<(String, String), Vec<RenderPour>> {
    let mut groups = BTreeMap::<(String, String), Vec<RenderPour>>::new();
    for pour in pours {
        if pour.outline.len() < 3 {
            continue;
        }
        groups
            .entry((pour.net.clone(), pour.layer.clone()))
            .or_default()
            .push(pour);
    }
    groups
}

/// The regions of one (net, layer) group depend on nothing but its pours,
/// and the board checks resolve the same pours over and over: once per check
/// source, on both sides of a preview, and on every trial clone that differs
/// from the board in a few tracks. Recent groups are kept by their exact
/// serialized pours (bytes, so -0.0 and 0.0 differ); a hit must match those
/// bytes in full, so a hash collision can never return another group's copper.
mod group_cache {
    use super::{group_regions, CopperRegion, RenderPour};
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    /// Upper bound on cached bytes (keys plus region points), roughly.
    const BUDGET: usize = 256 << 20;

    struct Entry {
        pours: Vec<u8>,
        regions: Arc<Vec<CopperRegion>>,
        size: usize,
        used: u64,
    }

    #[derive(Default)]
    struct Cache {
        entries: HashMap<[u8; 32], Entry>,
        size: usize,
        clock: u64,
    }

    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

    pub(super) fn regions(
        net_name: String,
        layer: String,
        pours: &[RenderPour],
    ) -> Vec<CopperRegion> {
        let bytes = serde_json::to_vec(pours).unwrap();
        let key: [u8; 32] = Sha256::digest(&bytes).into();
        {
            let mut guard = CACHE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let cache = guard.get_or_insert_with(Cache::default);
            cache.clock += 1;
            let clock = cache.clock;
            if let Some(entry) = cache.entries.get_mut(&key) {
                if entry.pours == bytes {
                    entry.used = clock;
                    return entry.regions.as_ref().clone();
                }
            }
        }
        let regions = group_regions(net_name, layer, pours, true);
        let size = bytes.len()
            + regions
                .iter()
                .map(|r| r.shape.iter().map(|c| c.len() * 16).sum::<usize>() + 64)
                .sum::<usize>();
        if size <= BUDGET / 4 {
            let mut guard = CACHE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let cache = guard.get_or_insert_with(Cache::default);
            cache.clock += 1;
            let entry = Entry {
                pours: bytes,
                regions: Arc::new(regions.clone()),
                size,
                used: cache.clock,
            };
            if let Some(old) = cache.entries.insert(key, entry) {
                cache.size -= old.size;
            }
            cache.size += size;
            while cache.size > BUDGET {
                let Some(oldest) = cache
                    .entries
                    .iter()
                    .min_by_key(|(_, e)| e.used)
                    .map(|(k, _)| *k)
                else {
                    break;
                };
                let removed = cache.entries.remove(&oldest).unwrap();
                cache.size -= removed.size;
            }
        }
        regions
    }
}

/// Trial connectivity only needs the copper union. In particular, don't
/// intersect every island again to attribute it to its source zone(s).
/// Never use this variant for reporting or exporting zone identities.
pub(crate) fn trial_regions(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<CopperRegion> {
    grouped_pours(crate::board::build_board_pours(project, library))
        .into_iter()
        .flat_map(|((net, layer), pours)| group_regions(net, layer, &pours, false))
        .collect()
}

/// The regions of one (net, layer) group of pours.
fn group_regions(
    net_name: String,
    layer: String,
    pours: &[RenderPour],
    attribute: bool,
) -> Vec<CopperRegion> {
    // One integer unit is 0.0001 mm, exactly the Gerber output grid.
    let sources: Vec<(String, IntShapes<i64>)> = pours
        .iter()
        .map(|pour| {
            (
                pour.id.clone(),
                filled_pour_shapes(pour, &|x| x / 10.0, &|y| y / 10.0),
            )
        })
        .collect();
    let mut regions = Vec::new();
    let pieces: IntShapes<i64> = sources.iter().flat_map(|(_, s)| s.clone()).collect();
    let mut overlay = Overlay::from_subj(&pieces);
    overlay.options.ogc = true;
    let shapes = overlay.overlay(OverlayRule::Subject, FillRule::NonZero);
    let shape_bounds: Vec<[i64; 4]> = shapes.iter().map(|shape| bounds(shape)).collect();
    // Which pours each region came from. A piece with positive area has a
    // connected interior inside the union, so it lies in exactly one
    // region, and that region's bounds contain the piece's. Only regions
    // whose bounds contain the piece are candidates: a lone candidate is
    // the answer without an overlay, otherwise the first candidate it
    // shares area with (smallest bounds first). A piece without area, or
    // one no candidate takes, is tested against every region.
    // Every connected component of a single pour belongs to that pour.
    // Avoid intersecting each island with a board-sized polygon with holes.
    let single = attribute && sources.len() == 1;
    let mut sources_of = vec![if single { vec![0usize] } else { vec![] }; shapes.len()];
    let bounds_area = |b: [i64; 4]| (b[2] - b[0]) as i128 * (b[3] - b[1]) as i128;
    for (source, (_, parts)) in sources.iter().enumerate().filter(|_| attribute && !single) {
        for part in parts {
            let part_bounds = bounds(part);
            let mut containing: Vec<usize> = (0..shapes.len())
                .filter(|&k| contains_bounds(shape_bounds[k], part_bounds))
                .collect();
            containing.sort_by_key(|&k| bounds_area(shape_bounds[k]));
            let unique = if !positive_area(part) {
                None
            } else if containing.len() == 1 {
                Some(containing[0])
            } else {
                containing
                    .into_iter()
                    .find(|&k| area_intersection(&shapes[k], part))
            };
            let matched: Vec<usize> = match unique {
                Some(k) => vec![k],
                None => (0..shapes.len())
                    .filter(|&k| area_intersection(&shapes[k], part))
                    .collect(),
            };
            for k in matched {
                if sources_of[k].last() != Some(&source) {
                    sources_of[k].push(source);
                }
            }
        }
    }
    for (shape, (shape_bounds, source_indices)) in shapes
        .into_iter()
        .zip(shape_bounds.into_iter().zip(sources_of))
    {
        regions.push(CopperRegion {
            index: Default::default(),
            bounds: shape_bounds,
            shape,
            net_name: net_name.clone(),
            layer: layer.clone(),
            zone_ids: source_indices
                .into_iter()
                .map(|i| sources[i].0.clone())
                .collect(),
        });
    }
    regions
}

/// Union emitted pads/tracks/via lands with resolved pours. This is used to
/// distinguish an empty same-net slit from a gap already filled by a third feature.
pub fn with_board_copper(
    project: &Project,
    pads: &[(GerberFlash, bool)],
    pours: &[CopperRegion],
) -> Vec<CopperRegion> {
    let linear = project.linear_copper();
    let project = linear.as_ref();
    let mut groups = BTreeMap::<(String, String), IntShapes<i64>>::new();
    for r in pours {
        groups
            .entry((r.net_name.clone(), r.layer.clone()))
            .or_default()
            .push(r.shape.clone());
    }
    let layers = crate::auto_router::copper_layers(project.board.layer_count);
    for t in &project.board.traces {
        if layers.contains(&t.layer) {
            if let Some(net) = &t.net_name {
                groups
                    .entry((net.clone(), t.layer.clone()))
                    .or_default()
                    .push(vec![trace_contour(t)]);
            }
        }
    }
    for (p, back) in pads {
        if p.npth {
            continue;
        }
        if let Some(net) = &p.net {
            for layer in &layers {
                if p.plated || *layer == if *back { "back_copper" } else { "front_copper" } {
                    groups
                        .entry((net.clone(), layer.to_string()))
                        .or_default()
                        .push(vec![land_contour(p)]);
                }
            }
        }
    }
    for v in &project.board.vias {
        if let Some(net) = &v.net_name {
            for layer in &layers {
                let diameter = v.diameter_on(layer);
                if diameter <= 0.0 {
                    continue;
                }
                let circle = body_contour((0..128).map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / 128.0;
                    [
                        v.x + diameter / 2.0 * a.cos(),
                        v.y + diameter / 2.0 * a.sin(),
                    ]
                }));
                groups
                    .entry((net.clone(), layer.to_string()))
                    .or_default()
                    .push(vec![circle]);
            }
        }
    }
    groups
        .into_iter()
        .flat_map(|((net_name, layer), shapes)| {
            let mut overlay = Overlay::from_subj(&shapes);
            overlay.options.ogc = true;
            overlay
                .overlay(OverlayRule::Subject, FillRule::NonZero)
                .into_iter()
                .map(move |shape| CopperRegion {
                    index: Default::default(),
                    bounds: bounds(&shape),
                    shape,
                    net_name: net_name.clone(),
                    layer: layer.clone(),
                    zone_ids: vec![],
                })
        })
        .collect()
}

fn body_contour(points: impl IntoIterator<Item = [f64; 2]>) -> Vec<IntPoint<i64>> {
    let mut p: Vec<_> = points
        .into_iter()
        .map(|p| IntPoint::new(output_coord(p[0] / 10.0), output_coord(p[1] / 10.0)))
        .collect();
    p.dedup();
    if contour_area2(&p) < 0 {
        p.reverse();
    }
    p
}

pub fn land_contour(f: &GerberFlash) -> Vec<IntPoint<i64>> {
    expanded_land_contour(f, 0.)
}

pub fn expanded_land_contour(f: &GerberFlash, expansion: f64) -> Vec<IntPoint<i64>> {
    body_contour(super::pad_geometry::Land::from_pad(f).contour(expansion))
}

impl CopperRegion {
    pub(crate) fn canvas_bounds(&self) -> [f64; 4] {
        self.bounds.map(|v| v as f64 / 1000.0)
    }

    /// Sample the positive overlap of two fills, including narrow diagonal
    /// windows that a Cartesian grid over their combined extent can miss.
    pub(crate) fn overlap_interior_points(&self, other: &Self) -> Vec<[f64; 2]> {
        let mut overlay = Overlay::from_subj_and_clip(&self.shape, &other.shape);
        overlay.options.ogc = true;
        let mut points = Vec::new();
        for shape in overlay.overlay(OverlayRule::Intersect, FillRule::NonZero) {
            let [_, bottom, _, top] = bounds(&shape);
            for fraction in [0.5, 0.25, 0.75, 0.125, 0.875] {
                let y = bottom as f64 + (top - bottom) as f64 * fraction;
                let mut crossings = Vec::new();
                for ring in &shape {
                    for (a, b) in ring
                        .iter()
                        .zip(ring.iter().cycle().skip(1))
                        .take(ring.len())
                    {
                        if (a.y as f64 > y) != (b.y as f64 > y) {
                            let t = (y - a.y as f64) / (b.y - a.y) as f64;
                            crossings.push(a.x as f64 + t * (b.x - a.x) as f64);
                        }
                    }
                }
                // All rings participate, so a hole splits the interval into
                // two positive spans instead of supplying a drill position.
                crossings.sort_unstable_by(f64::total_cmp);
                for pair in crossings.as_chunks::<2>().0 {
                    if pair[1] > pair[0] {
                        for f in [0.5, 0.25, 0.75] {
                            points.push([(pair[0] + (pair[1] - pair[0]) * f) / 1000.0, y / 1000.0]);
                        }
                    }
                }
            }
        }
        points
    }

    /// Positive conductor contours on the 0.0001 mm fabrication grid.
    pub fn dc_contours(&self) -> &Vec<Vec<IntPoint<i64>>> {
        &self.shape
    }

    /// Erode on the Gerber integer grid. Normalize overlay winding explicitly:
    /// the offset API requires CCW outer contours and CW holes.
    pub fn eroded(&self, radius_mm: f64) -> Result<Vec<Self>, String> {
        use i_overlay::i_float::int::angle::Angle;
        use i_overlay::mesh::int::{
            arc::ArcOptions,
            outline::offset::IntOutlineOffset,
            style::{IntLineJoin, IntOutlineStyle},
        };
        let mut shape = self.shape.clone();
        for (i, contour) in shape.iter_mut().enumerate() {
            if (contour_area2(contour) > 0) != (i == 0) {
                contour.reverse();
            }
        }
        let style = IntOutlineStyle::new(-output_coord(radius_mm)).line_join(IntLineJoin::Round(
            ArcOptions {
                max_step: Angle::from_bits(1 << 25),
                rotation_precision: 32,
            },
        ));
        shape.validate_outline(&style).map_err(|e| e.to_string())?;
        Ok(shape
            .outline(&style)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|shape| Self {
                index: Default::default(),
                bounds: bounds(&shape),
                shape,
                net_name: self.net_name.clone(),
                layer: self.layer.clone(),
                zone_ids: self.zone_ids.clone(),
            })
            .collect())
    }

    /// A tiny area probe avoids treating a point on a touching boundary as a
    /// surviving finite-width connection. Inputs use board canvas coordinates.
    pub fn contains_anchor(&self, x: f64, y: f64) -> bool {
        let x = output_coord(x / 10.0);
        let y = output_coord(y / 10.0);
        if x <= self.bounds[0] || y <= self.bounds[1] || x >= self.bounds[2] || y >= self.bounds[3]
        {
            return false;
        }
        self.covers(vec![
            IntPoint::new(x - 1, y - 1),
            IntPoint::new(x + 1, y - 1),
            IntPoint::new(x + 1, y + 1),
            IntPoint::new(x - 1, y + 1),
        ])
    }

    /// Boundary clearance for an external land; intersecting/embedded lands are
    /// intentionally excluded. A connected trace does not fill the lateral slit.
    pub fn external_land_gap(
        &self,
        p: &GerberFlash,
        search: f64,
        edge_gap: impl Fn([f64; 2], [f64; 2]) -> f64,
    ) -> Option<f64> {
        let (s, c) = p.angle.to_radians().sin_cos();
        let (w, h) = (
            (p.w * c.abs() + p.h * s.abs()) / 2.,
            (p.w * s.abs() + p.h * c.abs()) / 2.,
        );
        let b = [
            output_coord((p.cx - w - search) / 10.0),
            output_coord((p.cy - h - search) / 10.0),
            output_coord((p.cx + w + search) / 10.0),
            output_coord((p.cy + h + search) / 10.0),
        ];
        if !overlaps(self.bounds, b) || self.contacts_land(p) {
            return None;
        }
        Some(
            self.shape
                .iter()
                .flat_map(|c| c.iter().zip(c.iter().cycle().skip(1)).take(c.len()))
                .map(|(a, b)| {
                    edge_gap(
                        [a.x as f64 / 1000.0, a.y as f64 / 1000.0],
                        [b.x as f64 / 1000.0, b.y as f64 / 1000.0],
                    )
                })
                .fold(f64::INFINITY, f64::min),
        )
    }
    /// Regions this small are scanned whole; an index would not pay for itself.
    const INDEXED_EDGES: usize = 64;

    fn edge_count(&self) -> usize {
        self.shape.iter().map(Vec::len).sum()
    }

    /// The edge index, built on first use.
    fn bands(&self) -> &EdgeBands {
        self.index.get_or_init(|| {
            let edges: Vec<(IntPoint<i64>, IntPoint<i64>)> = self
                .shape
                .iter()
                .flat_map(|c| c.iter().zip(c.iter().cycle().skip(1)).take(c.len()))
                .map(|(a, b)| (*a, *b))
                .collect();
            let y0 = self.bounds[1];
            let span = (self.bounds[3] - y0).max(0) as i128 + 1;
            let count = (edges.len() / 8).clamp(1, 4096) as i128;
            let height = ((span + count - 1) / count).max(1) as i64;
            let mut index = EdgeBands {
                edges: Vec::new(),
                bands: Vec::new(),
                y0,
                height,
            };
            index.bands = vec![Vec::new(); index.band_of(self.bounds[3].max(y0)) + 1];
            for (i, (a, b)) in edges.iter().enumerate() {
                for band in index.band_of(a.y.min(b.y))..=index.band_of(a.y.max(b.y)) {
                    index.bands[band].push(i as u32);
                }
            }
            index.edges = edges;
            index
        })
    }

    /// Visit every edge whose y-span meets rows `lo..=hi` (some edges more
    /// than once, and possibly others too) until `visit` returns true.
    fn visit_edges_in_rows(
        &self,
        lo: i64,
        hi: i64,
        mut visit: impl FnMut(&IntPoint<i64>, &IntPoint<i64>) -> bool,
    ) {
        if self.edge_count() < Self::INDEXED_EDGES {
            for contour in &self.shape {
                for (a, b) in contour
                    .iter()
                    .zip(contour.iter().cycle().skip(1))
                    .take(contour.len())
                {
                    if visit(a, b) {
                        return;
                    }
                }
            }
            return;
        }
        let (lo, hi) = (lo.max(self.bounds[1]), hi.min(self.bounds[3]));
        if lo > hi {
            return;
        }
        let index = self.bands();
        for band in index.band_of(lo)..=index.band_of(hi) {
            for &e in &index.bands[band] {
                let (a, b) = &index.edges[e as usize];
                if visit(a, b) {
                    return;
                }
            }
        }
    }

    /// `inside_by_parity(&self.shape, p)`: only edges spanning row `p.y` can
    /// cross its ray, and each is listed once in that row's band.
    fn parity(&self, p: IntPoint<i64>) -> bool {
        if self.edge_count() < Self::INDEXED_EDGES {
            return inside_by_parity(&self.shape, p);
        }
        if p.y < self.bounds[1] || p.y > self.bounds[3] {
            return false;
        }
        let index = self.bands();
        let mut inside = false;
        for &e in &index.bands[index.band_of(p.y)] {
            let (a, b) = index.edges[e as usize];
            if crosses_ray(a, b, p) {
                inside = !inside;
            }
        }
        inside
    }

    /// Edge gap from this copper to a round body (a drilled hole) at `center`;
    /// zero or less when the body overlaps the copper. `None` beyond `search`.
    /// Canvas units in and out.
    ///
    /// The parity test reads only the band holding the centre, and the
    /// nearest-edge search widens band by band until no unread band can be
    /// nearer; every edge a full scan would count or measure is still read.
    pub fn round_gap(&self, center: [f64; 2], diameter: f64, search: f64) -> Option<f64> {
        let reach = diameter / 2.0 + search;
        let b = [
            output_coord((center[0] - reach) / 10.0),
            output_coord((center[1] - reach) / 10.0),
            output_coord((center[0] + reach) / 10.0),
            output_coord((center[1] + reach) / 10.0),
        ];
        if !overlaps(self.bounds, b) {
            return None;
        }
        if self.edge_count() < Self::INDEXED_EDGES
            || !center[0].is_finite()
            || !center[1].is_finite()
        {
            return Some(self.round_gap_scan(center, diameter));
        }
        let index = self.bands();
        let (x, y) = (center[0] * 1000.0, center[1] * 1000.0);
        let last = index.bands.len() as i64 - 1;
        // The band holding y, as a real number: an edge that straddles y
        // spans it, so it is listed there.
        let at = ((y - index.y0 as f64) / index.height as f64).floor();
        let mut inside = false;
        if at >= 0.0 && at <= last as f64 {
            for &e in &index.bands[at as usize] {
                let (a, b) = index.edges[e as usize];
                let (ax, ay, bx, by) = (a.x as f64, a.y as f64, b.x as f64, b.y as f64);
                if (ay > y) != (by > y) && x < ax + (y - ay) * (bx - ax) / (by - ay) {
                    inside = !inside;
                }
            }
        }
        let gap_to = |band: i64| {
            let lo = (index.y0 + band * index.height) as f64;
            let hi = (index.y0 + (band + 1) * index.height) as f64;
            (lo - y).max(y - hi).max(0.0) / 1000.0
        };
        let measure = |band: i64, best: &mut f64| {
            for &e in &index.bands[band as usize] {
                let (a, b) = index.edges[e as usize];
                *best = best.min(super::geometry::point_segment_distance(
                    center[0],
                    center[1],
                    a.x as f64 / 1000.0,
                    a.y as f64 / 1000.0,
                    b.x as f64 / 1000.0,
                    b.y as f64 / 1000.0,
                ));
            }
        };
        let start = (at.max(0.0) as i64).min(last);
        let mut edge = f64::INFINITY;
        measure(start, &mut edge);
        let (mut below, mut above) = (start - 1, start + 1);
        loop {
            let next = match (below >= 0, above <= last) {
                (false, false) => break,
                (true, false) => below,
                (false, true) => above,
                (true, true) => {
                    if gap_to(below) <= gap_to(above) {
                        below
                    } else {
                        above
                    }
                }
            };
            // Every unread edge lies only in bands at least this far away.
            if gap_to(next) > edge + 1e-9 * (1.0 + edge) {
                break;
            }
            measure(next, &mut edge);
            if next == below {
                below -= 1;
            } else {
                above += 1;
            }
        }
        Some(if inside { -edge } else { edge } - diameter / 2.0)
    }

    /// `round_gap` past its bounds test, by a scan of every edge.
    fn round_gap_scan(&self, center: [f64; 2], diameter: f64) -> f64 {
        let inside = {
            let (x, y) = (center[0] * 1000.0, center[1] * 1000.0);
            // Even-odd over every contour: outer boundaries and their holes.
            self.shape.iter().fold(false, |inside, c| {
                c.iter().zip(c.iter().cycle().skip(1)).take(c.len()).fold(
                    inside,
                    |inside, (a, b)| {
                        let (ax, ay, bx, by) = (a.x as f64, a.y as f64, b.x as f64, b.y as f64);
                        if (ay > y) != (by > y) && x < ax + (y - ay) * (bx - ax) / (by - ay) {
                            !inside
                        } else {
                            inside
                        }
                    },
                )
            })
        };
        let edge = self
            .shape
            .iter()
            .flat_map(|c| c.iter().zip(c.iter().cycle().skip(1)).take(c.len()))
            .map(|(a, b)| {
                super::geometry::point_segment_distance(
                    center[0],
                    center[1],
                    a.x as f64 / 1000.0,
                    a.y as f64 / 1000.0,
                    b.x as f64 / 1000.0,
                    b.y as f64 / 1000.0,
                )
            })
            .fold(f64::INFINITY, f64::min);
        (if inside { -edge } else { edge }) - diameter / 2.0
    }

    /// `round_gap` by a scan of every edge: the reference the indexed
    /// answer is tested against.
    #[cfg(test)]
    fn round_gap_full_scan(&self, center: [f64; 2], diameter: f64, search: f64) -> Option<f64> {
        let reach = diameter / 2.0 + search;
        let b = [
            output_coord((center[0] - reach) / 10.0),
            output_coord((center[1] - reach) / 10.0),
            output_coord((center[0] + reach) / 10.0),
            output_coord((center[1] + reach) / 10.0),
        ];
        if !overlaps(self.bounds, b) {
            return None;
        }
        let inside = {
            let (x, y) = (center[0] * 1000.0, center[1] * 1000.0);
            // Even-odd over every contour: outer boundaries and their holes.
            self.shape.iter().fold(false, |inside, c| {
                c.iter().zip(c.iter().cycle().skip(1)).take(c.len()).fold(
                    inside,
                    |inside, (a, b)| {
                        let (ax, ay, bx, by) = (a.x as f64, a.y as f64, b.x as f64, b.y as f64);
                        if (ay > y) != (by > y) && x < ax + (y - ay) * (bx - ax) / (by - ay) {
                            !inside
                        } else {
                            inside
                        }
                    },
                )
            })
        };
        let edge = self
            .shape
            .iter()
            .flat_map(|c| c.iter().zip(c.iter().cycle().skip(1)).take(c.len()))
            .map(|(a, b)| {
                super::geometry::point_segment_distance(
                    center[0],
                    center[1],
                    a.x as f64 / 1000.0,
                    a.y as f64 / 1000.0,
                    b.x as f64 / 1000.0,
                    b.y as f64 / 1000.0,
                )
            })
            .fold(f64::INFINITY, f64::min);
        Some(if inside { -edge } else { edge } - diameter / 2.0)
    }

    /// Cheap necessary condition for any `contacts_*` answer: a body whose
    /// canvas-unit bounds miss this region's bounds cannot touch it. Rounding
    /// to the integer grid is covered by a two-unit margin, so this only
    /// skips work and never changes a contact result.
    pub fn may_contact(&self, canvas_bounds: &[f64; 4]) -> bool {
        let lo = |v: f64| output_coord(v / 10.0) - 2;
        let hi = |v: f64| output_coord(v / 10.0) + 2;
        overlaps(
            self.bounds,
            [
                lo(canvas_bounds[0]),
                lo(canvas_bounds[1]),
                hi(canvas_bounds[2]),
                hi(canvas_bounds[3]),
            ],
        )
    }
    fn contacts(&self, body: Vec<IntPoint<i64>>) -> bool {
        let contours = vec![body];
        let body_bounds = bounds(&contours);
        if !overlaps(self.bounds, body_bounds) {
            return false;
        }
        if let Some(answer) = self.decided_contact(&contours[0], body_bounds) {
            return answer;
        }
        area_intersection(&self.shape, &contours)
    }

    /// Exact answers to "does this region cover all of `body`?" that need no
    /// polygon overlay; `None` leaves the case to the overlay. A body with
    /// area outside the region's bounds is not covered. When no region edge
    /// meets the body's bounds, those bounds lie within one face of the
    /// region, so one body vertex decides inside (covered) or outside.
    fn decided_cover(&self, body: &[IntPoint<i64>]) -> Option<bool> {
        if body.len() < 3 || contour_area2(body) == 0 {
            return None;
        }
        let body_bounds = bounds(std::slice::from_ref(&body.to_vec()));
        if !contains_bounds(self.bounds, body_bounds) {
            return Some(false);
        }
        let mut near_boundary = false;
        self.visit_edges_in_rows(body_bounds[1], body_bounds[3], |a, b| {
            let edge = [a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)];
            near_boundary = overlaps(edge, body_bounds);
            near_boundary
        });
        if near_boundary {
            return None;
        }
        Some(self.parity(body[0]))
    }

    /// Exact answers to "does `body` share positive area with this region?"
    /// that need no polygon overlay. `None` leaves the case to the overlay.
    ///
    /// - No region edge meets the body's bounds: the bounds lie within one
    ///   face of the region, so one body vertex decides inside or outside.
    /// - A region vertex lies strictly inside the body: region copper is
    ///   adjacent to each of its vertices, so the two share area.
    /// - A region edge properly crosses a body edge: of the four sectors
    ///   around that crossing point, one lies inside both.
    ///
    /// Bodies are the convex capsules, discs and lands built in this module;
    /// the strict test against every edge's left side holds only for points
    /// inside the body, even where grid rounding dents the outline.
    fn decided_contact(&self, body: &[IntPoint<i64>], body_bounds: [i64; 4]) -> Option<bool> {
        if body.len() < 3 || contour_area2(body) <= 0 {
            return None;
        }
        // Whether any edge meeting the body's bounds proves contact does not
        // depend on the order edges are read in.
        let (mut near_boundary, mut contact) = (false, false);
        self.visit_edges_in_rows(body_bounds[1], body_bounds[3], |a, b| {
            let edge = [a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)];
            if !overlaps(edge, body_bounds) {
                return false;
            }
            near_boundary = true;
            contact = strictly_inside_ccw(body, a) || crosses_contour(body, a, b);
            contact
        });
        if contact {
            return Some(true);
        }
        if near_boundary {
            return None;
        }
        Some(self.parity(body[0]))
    }
    fn covers(&self, body: Vec<IntPoint<i64>>) -> bool {
        if let Some(answer) = self.decided_cover(&body) {
            return answer;
        }
        self.covers_by_overlay(body)
    }
    fn covers_by_overlay(&self, body: Vec<IntPoint<i64>>) -> bool {
        let mut overlay = Overlay::from_subj_and_clip(&vec![body], &self.shape);
        overlay.options.ogc = true;
        overlay
            .overlay(OverlayRule::Difference, FillRule::NonZero)
            .is_empty()
    }
    pub fn covers_land(&self, flash: &GerberFlash) -> bool {
        !flash.npth && self.covers(land_contour(flash))
    }
    pub fn extends_beyond_via(&self, via: &BoardVia) -> bool {
        self.shape.iter().flatten().any(|p| {
            (p.x as f64 / 1000.0 - via.x).hypot(p.y as f64 / 1000.0 - via.y)
                > via.diameter_on(&self.layer) / 2.0 + 0.002
        })
    }
    pub fn covers_trace(&self, trace: &BoardTrace) -> bool {
        self.covers(trace_contour(trace))
    }
    pub fn contacts_land(&self, flash: &GerberFlash) -> bool {
        !flash.npth && self.contacts_pad_land(super::pad_geometry::Land::from_pad(flash))
    }
    pub(crate) fn contacts_pad_land(&self, land: super::pad_geometry::Land) -> bool {
        self.contacts(body_contour(land.contour(0.0)))
    }
    pub fn contacts_via(&self, via: &BoardVia) -> bool {
        // Only a layer the via barrel reaches carries its land.
        let diameter = via.diameter_on(&self.layer);
        if diameter <= 0.0 {
            return false;
        }
        // The land's outline lies within these bounds; `contacts` would
        // reject it on bounds anyway, after building 128 points.
        let r = diameter / 2.0;
        let bounds = [via.x - r, via.y - r, via.x + r, via.y + r];
        if bounds.iter().all(|v| v.is_finite()) && !self.may_contact(&bounds) {
            return false;
        }
        self.contacts(body_contour((0..128).map(|i| {
            let a = std::f64::consts::TAU * i as f64 / 128.0;
            [
                via.x + diameter / 2.0 * a.cos(),
                via.y + diameter / 2.0 * a.sin(),
            ]
        })))
    }
    pub fn contacts_trace(&self, trace: &BoardTrace) -> bool {
        // The capsule lies within its centreline's bounds grown by half its
        // width; `contacts` would reject it on bounds after building it.
        let r = trace.width.abs() / 2.0;
        let bounds = [
            trace.x1.min(trace.x2) - r,
            trace.y1.min(trace.y2) - r,
            trace.x1.max(trace.x2) + r,
            trace.y1.max(trace.y2) + r,
        ];
        if bounds.iter().all(|v| v.is_finite()) && !self.may_contact(&bounds) {
            return false;
        }
        self.contacts(trace_contour(trace))
    }
}

/// Is `p` strictly left of every edge of the counter-clockwise `contour`?
fn strictly_inside_ccw(contour: &[IntPoint<i64>], p: &IntPoint<i64>) -> bool {
    contour
        .iter()
        .zip(contour.iter().cycle().skip(1))
        .take(contour.len())
        .all(|(a, b)| {
            let cross = (b.x - a.x) as i128 * (p.y - a.y) as i128
                - (b.y - a.y) as i128 * (p.x - a.x) as i128;
            cross > 0
        })
}

fn orientation(a: &IntPoint<i64>, b: &IntPoint<i64>, c: &IntPoint<i64>) -> i128 {
    (b.x - a.x) as i128 * (c.y - a.y) as i128 - (b.y - a.y) as i128 * (c.x - a.x) as i128
}

/// Does segment `a`-`b` cross an edge of `contour` at a single interior point
/// of both (no shared endpoint, no collinear overlap)?
fn crosses_contour(contour: &[IntPoint<i64>], a: &IntPoint<i64>, b: &IntPoint<i64>) -> bool {
    contour
        .iter()
        .zip(contour.iter().cycle().skip(1))
        .take(contour.len())
        .any(|(c, d)| {
            let (o1, o2) = (orientation(a, b, c).signum(), orientation(a, b, d).signum());
            let (o3, o4) = (orientation(c, d, a).signum(), orientation(c, d, b).signum());
            o1 * o2 < 0 && o3 * o4 < 0
        })
}

/// Even-odd membership of a point that lies on no edge of `shape`: an outer
/// contour and its holes, as the overlay emits them.
fn inside_by_parity(shape: &[Vec<IntPoint<i64>>], p: IntPoint<i64>) -> bool {
    let mut inside = false;
    for contour in shape {
        for (a, b) in contour
            .iter()
            .zip(contour.iter().cycle().skip(1))
            .take(contour.len())
        {
            if crosses_ray(*a, *b, p) {
                inside = !inside;
            }
        }
    }
    inside
}

/// Does edge `a`-`b` cross the ray from `p` towards +x? Exact.
fn crosses_ray(a: IntPoint<i64>, b: IntPoint<i64>, p: IntPoint<i64>) -> bool {
    if (a.y > p.y) == (b.y > p.y) {
        return false;
    }
    // x of the edge at p.y, compared exactly: p.x < a.x + (p.y-a.y)(b.x-a.x)/(b.y-a.y)
    let lhs = (p.x - a.x) as i128 * (b.y - a.y) as i128;
    let rhs = (p.y - a.y) as i128 * (b.x - a.x) as i128;
    (b.y > a.y && lhs < rhs) || (b.y < a.y && lhs > rhs)
}

fn trace_contour(trace: &BoardTrace) -> Vec<IntPoint<i64>> {
    let heading = (trace.y2 - trace.y1).atan2(trace.x2 - trace.x1);
    let mut points = Vec::new();
    for (x, y, angle) in [
        (trace.x2, trace.y2, heading - std::f64::consts::FRAC_PI_2),
        (trace.x1, trace.y1, heading + std::f64::consts::FRAC_PI_2),
    ] {
        for i in 0..=64 {
            let a = angle + std::f64::consts::PI * i as f64 / 64.0;
            points.push([
                x + trace.width / 2.0 * a.cos(),
                y + trace.width / 2.0 * a.sin(),
            ]);
        }
    }
    body_contour(points)
}

#[cfg(test)]
mod contact_fast_path_tests {
    use super::*;

    fn square(x0: i64, y0: i64, x1: i64, y1: i64) -> Vec<IntPoint<i64>> {
        vec![
            IntPoint::new(x0, y0),
            IntPoint::new(x1, y0),
            IntPoint::new(x1, y1),
            IntPoint::new(x0, y1),
        ]
    }

    /// The overlay-free answers must agree with the overlay on every body,
    /// including ones grazing edges, crossing holes and sitting in them.
    #[test]
    fn decided_contacts_match_the_overlay() {
        // A 20 x 20 mm pour (canvas 0..200) with a 6 x 6 mm hole and a notch.
        let mut hole = square(70_000, 70_000, 130_000, 130_000);
        hole.reverse();
        let outer = vec![
            IntPoint::new(0, 0),
            IntPoint::new(200_000, 0),
            IntPoint::new(200_000, 200_000),
            IntPoint::new(110_000, 200_000),
            IntPoint::new(100_000, 160_000),
            IntPoint::new(90_000, 200_000),
            IntPoint::new(0, 200_000),
        ];
        let mut overlay = Overlay::from_subj(&vec![vec![outer, hole]]);
        overlay.options.ogc = true;
        let shape = overlay
            .overlay(OverlayRule::Subject, FillRule::NonZero)
            .remove(0);
        let region = CopperRegion {
            index: Default::default(),
            bounds: bounds(&shape),
            shape,
            net_name: "GND".into(),
            layer: "front_copper".into(),
            zone_ids: vec![],
        };
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 2_400) as f64 / 10.0 - 20.0
        };
        let mut decided = 0;
        for i in 0..4_000 {
            let (x1, y1) = (next(), next());
            let (x2, y2) = if i % 3 == 0 {
                (x1, y1)
            } else {
                (x1 + next() / 8.0, y1 + next() / 8.0)
            };
            let trace = BoardTrace {
                bulge: 0.0,
                id: format!("t{i}"),
                net_name: Some("GND".into()),
                layer: "front_copper".into(),
                width: 0.5 + (i % 5) as f64,
                x1,
                y1,
                x2,
                y2,
            };
            let body = trace_contour(&trace);
            let expected = area_intersection(&region.shape, std::slice::from_ref(&body));
            if let Some(answer) = region.decided_contact(&body, bounds(std::slice::from_ref(&body)))
            {
                decided += 1;
                assert_eq!(answer, expected, "trace {trace:?}");
            }
            assert_eq!(region.contacts_trace(&trace), expected, "trace {trace:?}");
        }
        assert!(
            decided > 3_000,
            "fast paths should decide most bodies, decided {decided}"
        );
        // Covering, as asked by pour-neck anchors and land/track coverage.
        let mut decided = 0;
        for i in 0..4_000 {
            let (x, y) = (next(), next());
            let body = if i % 2 == 0 {
                let (x, y) = (output_coord(x / 10.0), output_coord(y / 10.0));
                square(x - 1, y - 1, x + 1, y + 1)
            } else {
                trace_contour(&BoardTrace {
                    bulge: 0.0,
                    id: format!("c{i}"),
                    net_name: Some("GND".into()),
                    layer: "front_copper".into(),
                    width: 0.5 + (i % 7) as f64,
                    x1: x,
                    y1: y,
                    x2: x + next() / 10.0,
                    y2: y + next() / 10.0,
                })
            };
            let expected = region.covers_by_overlay(body.clone());
            if let Some(answer) = region.decided_cover(&body) {
                decided += 1;
                assert_eq!(answer, expected, "body {body:?}");
            }
            assert_eq!(region.covers(body.clone()), expected, "body {body:?}");
        }
        assert!(decided > 3_000, "cover fast path decided only {decided}");
        // Indexed round gaps equal the full scan, inside, outside and in the hole.
        assert!(region.edge_count() < CopperRegion::INDEXED_EDGES);
        for i in 0..4_000 {
            let center = [next() * 1.1, next() * 1.1];
            let diameter = (i % 9) as f64;
            let full = region.round_gap_full_scan(center, diameter, 3.0);
            let banded = region.round_gap(center, diameter, 3.0);
            assert_eq!(
                full.map(f64::to_bits),
                banded.map(f64::to_bits),
                "{center:?}"
            );
        }
    }
}

#[cfg(test)]
mod edge_index_tests {
    use super::*;

    /// A large region, so every query goes through the edge index: a
    /// 720-gon with a 240-gon hole and a deep notch.
    fn large_region() -> CopperRegion {
        let ring = |cx: f64, cy: f64, r: f64, n: usize| -> Vec<[f64; 2]> {
            (0..n)
                .map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / n as f64;
                    [cx + r * a.cos(), cy + r * a.sin()]
                })
                .collect()
        };
        let mut outer = ring(100.0, 100.0, 90.0, 720);
        outer.splice(0..2, [[190.0, 100.0], [120.0, 101.0], [190.0, 102.0]]);
        let mut hole = body_contour(ring(80.0, 90.0, 25.0, 240));
        hole.reverse();
        let mut overlay = Overlay::from_subj(&vec![vec![body_contour(outer), hole]]);
        overlay.options.ogc = true;
        let shape = overlay
            .overlay(OverlayRule::Subject, FillRule::NonZero)
            .remove(0);
        CopperRegion {
            index: Default::default(),
            bounds: bounds(&shape),
            shape,
            net_name: "GND".into(),
            layer: "front_copper".into(),
            zone_ids: vec![],
        }
    }

    #[test]
    fn indexed_queries_match_the_full_scan_and_the_overlay() {
        let region = large_region();
        assert!(region.edge_count() >= CopperRegion::INDEXED_EDGES);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 2_200) as f64 / 10.0 - 10.0
        };
        for i in 0..3_000 {
            let (x, y) = (next(), next());
            let p = IntPoint::new(output_coord(x / 10.0), output_coord(y / 10.0));
            assert_eq!(
                region.parity(p),
                inside_by_parity(&region.shape, p),
                "{p:?}"
            );
            let diameter = (i % 7) as f64;
            assert_eq!(
                region.round_gap([x, y], diameter, 3.0).map(f64::to_bits),
                region
                    .round_gap_full_scan([x, y], diameter, 3.0)
                    .map(f64::to_bits),
                "{x} {y}"
            );
            let trace = BoardTrace {
                bulge: 0.0,
                id: format!("t{i}"),
                net_name: Some("GND".into()),
                layer: "front_copper".into(),
                width: 0.5 + (i % 5) as f64,
                x1: x,
                y1: y,
                x2: x + next() / 20.0,
                y2: y + next() / 20.0,
            };
            let body = trace_contour(&trace);
            assert_eq!(
                region.contacts_trace(&trace),
                area_intersection(&region.shape, std::slice::from_ref(&body)),
                "{trace:?}"
            );
            assert_eq!(
                region.covers(body.clone()),
                region.covers_by_overlay(body),
                "{trace:?}"
            );
            assert_eq!(
                region.contains_anchor(x, y),
                region.covers_by_overlay(vec![
                    IntPoint::new(p.x - 1, p.y - 1),
                    IntPoint::new(p.x + 1, p.y - 1),
                    IntPoint::new(p.x + 1, p.y + 1),
                    IntPoint::new(p.x - 1, p.y + 1),
                ]) && p.x > region.bounds[0]
                    && p.y > region.bounds[1]
                    && p.x < region.bounds[2]
                    && p.y < region.bounds[3],
                "{x} {y}"
            );
        }
    }
}

#[cfg(test)]
mod neck_tests {
    use super::*;
    fn shape(points: &[[f64; 2]]) -> CopperRegion {
        let shape = vec![body_contour(points.iter().copied())];
        CopperRegion {
            index: Default::default(),
            bounds: bounds(&shape),
            shape,
            net_name: "GND".into(),
            layer: "front_copper".into(),
            zone_ids: vec!["zone".into()],
        }
    }
    fn dumbbell(width: f64) -> CopperRegion {
        shape(&[
            [0., 0.],
            [20., 0.],
            [20., 10. - width / 2.],
            [40., 10. - width / 2.],
            [40., 0.],
            [60., 0.],
            [60., 20.],
            [40., 20.],
            [40., 10. + width / 2.],
            [20., 10. + width / 2.],
            [20., 20.],
            [0., 20.],
        ])
    }
    fn joined(regions: &[CopperRegion]) -> bool {
        regions
            .iter()
            .any(|r| r.contains_anchor(10., 10.) && r.contains_anchor(50., 10.))
    }
    #[test]
    fn pour_neck_threshold_rotation_and_same_net_reinforcement() {
        for width in [1.0, 1.5, 2.0] {
            let region = dumbbell(width);
            assert_eq!(joined(&region.eroded(0.0748).unwrap()), width >= 1.5);
        }
        let mut region = dumbbell(1.0);
        // Same-net trace restores sufficient *actual* width before erosion.
        let mut p = Project::default();
        p.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "reinforcement".into(),
            net_name: Some("GND".into()),
            layer: "front_copper".into(),
            x1: 10.,
            y1: 10.,
            x2: 50.,
            y2: 10.,
            width: 2.0,
        });
        let merged = with_board_copper(&p, &[], &[region]);
        assert!(merged.iter().any(|r| joined(&r.eroded(0.0748).unwrap())));
        region = dumbbell(1.0);
        for c in &mut region.shape {
            for pt in c {
                let x = pt.x;
                pt.x = -pt.y;
                pt.y = x;
            }
        }
        region.bounds = bounds(&region.shape);
        assert!(!region
            .eroded(0.0748)
            .unwrap()
            .iter()
            .any(|r| r.contains_anchor(-10., 10.) && r.contains_anchor(-10., 50.)));
    }
    #[test]
    fn pour_neck_hole_winding_preserves_alternate_wide_path() {
        let mut region = shape(&[[0., 0.], [60., 0.], [60., 20.], [0., 20.]]);
        let mut hole = body_contour([[20., 5.], [40., 5.], [40., 15.], [20., 15.]]);
        hole.reverse();
        region.shape.push(hole);
        let eroded = region.eroded(0.0748).unwrap();
        assert!(
            joined(&eroded),
            "wide routes above and below hole remain connected"
        );
        assert!(
            !eroded.iter().any(|r| r.contains_anchor(30., 10.)),
            "hole must not fill"
        );
    }
}

#[cfg(test)]
mod trial_tests {
    use super::*;
    #[test]
    fn trial_union_matches_attributed_regions() {
        let pour = |id: &str, x: f64| RenderPour {
            net: "A".into(),
            layer: "front_copper".into(),
            id: id.into(),
            outline: vec![[x, 0.], [x + 10., 0.], [x + 10., 10.], [x, 10.]],
            edge_clearance: 0.,
            knockouts: vec![],
            spokes: vec![],
            fill_stale: false,
            regions: None,
        };
        let pours = [pour("a", 0.), pour("b", 5.), pour("c", 30.)];
        for n in 1..=3 {
            let regions = |attribute| {
                group_regions("A".into(), "front_copper".into(), &pours[..n], attribute)
            };
            let full = regions(true);
            let trial = regions(false);
            assert_eq!(full.len(), if n == 3 { 2 } else { 1 });
            for (a, b) in full.iter().zip(&trial) {
                assert_eq!(a.shape, b.shape);
                assert_eq!(a.bounds, b.bounds);
                assert!(!a.zone_ids.is_empty());
                assert!(b.zone_ids.is_empty());
            }
        }
    }
}
