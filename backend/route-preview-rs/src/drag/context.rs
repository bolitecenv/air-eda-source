use super::{Board, BoardPad, Project};
use crate::geometry::{point_in_polygon, segment_segment_distance};
use crate::interactive::Point as InteractiveRoutePoint;
use crate::layers::layer_index;
use crate::{CopperShape, OwnCopper, Scene, Segment as InteractiveRouteSegment};
use core_rs::{BoardTrace, BoardVia};
use std::collections::BTreeSet;

pub(super) const SEARCH_LIMIT: &str = "browser drag search limit exceeded";
pub(super) const SHORT_SEGMENT: f64 = 3.0;

pub(super) struct ResolvedInteractiveRoute {
    pub start: InteractiveRoutePoint,
    pub end: InteractiveRoutePoint,
    pub endpoint_pad_centres: Vec<(f64, f64)>,
}

/// Same-net pads and vias pre-filtered once per `(net, layer)` so tight candidate
/// scoring and terminal checks never scan the entire board repeatedly.
pub(super) struct TerminalCopper<'a> {
    pub pads: Vec<&'a BoardPad>,
    pub vias: Vec<&'a BoardVia>,
}

impl<'a> TerminalCopper<'a> {
    pub(super) fn new(project: &'a Project, pads: &'a [BoardPad], net: &str, layer: &str) -> Self {
        Self {
            pads: pads
                .iter()
                .filter(|p| p.net.as_deref() == Some(net) && pad_supports_layer(p, layer))
                .collect(),
            vias: project
                .board
                .vias
                .iter()
                .filter(|v| v.net_name.as_deref() == Some(net))
                .collect(),
        }
    }

    /// True when `pt` lies inside same-net pad or via copper (`dfm_geometry::inside_terminal_copper`).
    pub(super) fn point_inside(&self, pt: (f64, f64)) -> bool {
        self.pads
            .iter()
            .any(|p| p.land().point_sdf(pt.0, pt.1) <= 1e-6)
            || self
                .vias
                .iter()
                .any(|v| (v.x - pt.0).hypot(v.y - pt.1) <= v.diameter / 2.0 + 1e-6)
    }

    /// True when the whole centreline `[a, b]` lies inside same-net pad or via copper.
    pub(super) fn segment_inside(&self, a: (f64, f64), b: (f64, f64)) -> bool {
        // Every individual pad land (rect/triangle) and circular via is convex,
        // so both endpoints inside any single primitive suffices immediately.
        if self.pads.iter().any(|p| {
            let land = p.land();
            land.point_sdf(a.0, a.1) <= 1e-6 && land.point_sdf(b.0, b.1) <= 1e-6
        }) || self.vias.iter().any(|v| {
            let r = v.diameter / 2.0 + 1e-6;
            (v.x - a.0).hypot(v.y - a.1) <= r && (v.x - b.0).hypot(v.y - b.1) <= r
        }) {
            return true;
        }
        if !self.point_inside(a) || !self.point_inside(b) {
            return false;
        }
        (1..=7).all(|k| {
            let s = k as f64 / 8.0;
            self.point_inside((a.0 + (b.0 - a.0) * s, a.1 + (b.1 - a.1) * s))
        })
    }

    pub(super) fn point_touches(&self, pt: (f64, f64), width: f64) -> bool {
        let half = width / 2.0 + 1e-6;
        self.pads
            .iter()
            .any(|p| p.land().point_sdf(pt.0, pt.1) <= half)
            || self
                .vias
                .iter()
                .any(|v| (v.x - pt.0).hypot(v.y - pt.1) <= v.diameter / 2.0 + half)
    }

    pub(super) fn same_anchor(&self, a: (f64, f64), b: (f64, f64), width: f64) -> bool {
        let half = width / 2.0 + 1e-6;
        self.pads.iter().any(|p| {
            let land = p.land();
            land.point_sdf(a.0, a.1) <= half && land.point_sdf(b.0, b.1) <= 1e-6
        }) || self.vias.iter().any(|v| {
            let r = v.diameter / 2.0;
            (v.x - a.0).hypot(v.y - a.1) <= r + half && (v.x - b.0).hypot(v.y - b.1) <= r + 1e-6
        })
    }

    pub(super) fn leg_pad_centres(
        &self,
        start: (f64, f64),
        target: (f64, f64),
        width: f64,
    ) -> Vec<(f64, f64)> {
        let half = width / 2.0 + 1e-6;
        self.pads
            .iter()
            .filter(|p| {
                let land = p.land();
                land.point_sdf(start.0, start.1) <= half
                    || land.point_sdf(target.0, target.1) <= half
            })
            .map(|p| (p.cx, p.cy))
            .collect()
    }

    pub(super) fn pads_touching(&self, pt: (f64, f64), width: f64) -> Vec<(f64, f64)> {
        let half = width / 2.0 + 1e-6;
        self.pads
            .iter()
            .filter(|p| p.land().point_sdf(pt.0, pt.1) <= half)
            .map(|p| (p.cx, p.cy))
            .collect()
    }

    /// True when `trace` physically touches a same-net pad or via that also
    /// contains `target`, so omitting a pad-interior stub at `far` cannot
    /// disconnect `trace` from `target`.
    pub(super) fn trace_touches_anchor_of(
        &self,
        trace: &BoardTrace,
        target: (f64, f64),
    ) -> bool {
        let half = trace.width / 2.0 + 1e-6;
        self.pads.iter().any(|p| {
            let land = p.land();
            land.point_sdf(target.0, target.1) <= 1e-6
                && (land.point_sdf(trace.x1, trace.y1) <= half
                    || land.point_sdf(trace.x2, trace.y2) <= half
                    || {
                        let b = p.bounds();
                        crate::geometry::segment_rect_distance(
                            (trace.x1, trace.y1),
                            (trace.x2, trace.y2),
                            p.cx,
                            p.cy,
                            (b[2] - b[0]) / 2.0,
                            (b[3] - b[1]) / 2.0,
                        ) <= half
                    })
        }) || self.vias.iter().any(|v| {
            let r = v.diameter / 2.0;
            (v.x - target.0).hypot(v.y - target.1) <= r + 1e-6
                && crate::geometry::point_segment_distance(
                    v.x, v.y, trace.x1, trace.y1, trace.x2, trace.y2,
                ) <= r + half
        })
    }
}

/// Foreign-copper keepouts are invariant under same-net trace edits because
/// `copper::collect` skips all same-net pads, traces, and vias. Caching by
/// `(net, layer, width)` avoids rebuilding full-board keepouts during drags.
#[derive(Default)]
pub(super) struct KeepoutCache {
    entries: Vec<((String, String, u64), Vec<(CopperShape, f64)>)>,
}

impl KeepoutCache {
    pub(super) fn get_or_collect(
        &mut self,
        project: &Project,
        pads: &[BoardPad],
        net: &str,
        layer: &str,
        width: f64,
    ) -> &[(CopperShape, f64)] {
        let w_bits = width.to_bits();
        if let Some(idx) = self
            .entries
            .iter()
            .position(|((n, l, wb), _)| *wb == w_bits && n == net && l == layer)
        {
            return &self.entries[idx].1;
        }
        let layers = project.board.layer_count.clamp(2, 20);
        let collected = crate::copper::collect(
            pads.iter().map(BoardPad::as_pad_copper),
            &project.board.traces,
            &project.board.vias,
            &project.board.diff_pair_constraints,
            &project.design_rules,
            net,
            layer,
            width,
            &[],
            layer_index(layer, layers),
            layers,
        );
        self.entries
            .push(((net.to_string(), layer.to_string(), w_bits), collected));
        &self.entries.last().unwrap().1
    }
}

pub(super) fn pad_supports_layer(p: &BoardPad, layer: &str) -> bool {
    crate::endpoints::supports_layer(&p.side, p.plated, layer)
}

pub(super) fn board_outline_polygon(b: &Board) -> Option<Vec<[f64; 2]>> {
    b.outline.clone()
}

pub(super) fn unit_vec(dx: f64, dy: f64) -> Option<(f64, f64)> {
    let len = dx.hypot(dy);
    (len > 1e-9).then(|| (dx / len, dy / len))
}

pub(super) fn outside_short_segments(
    terminals: &TerminalCopper<'_>,
    segs: &[InteractiveRouteSegment],
) -> usize {
    segs.iter()
        .filter(|s| {
            (s.x2 - s.x1).hypot(s.y2 - s.y1) < SHORT_SEGMENT - 1e-6
                && !terminals.segment_inside((s.x1, s.y1), (s.x2, s.y2))
        })
        .count()
}

pub(super) fn internal_90_bends(segs: &[InteractiveRouteSegment]) -> usize {
    segs.windows(2)
        .filter(|w| {
            unit_vec(w[0].x2 - w[0].x1, w[0].y2 - w[0].y1)
                .zip(unit_vec(w[1].x2 - w[1].x1, w[1].y2 - w[1].y1))
                .is_some_and(|(a, b)| (a.0 * b.0 + a.1 * b.1).abs() < 1e-3)
        })
        .count()
}

pub(super) fn segments_collinear_overlap(
    a: &InteractiveRouteSegment,
    wa: f64,
    b: &InteractiveRouteSegment,
    wb: f64,
) -> bool {
    let la = (a.x2 - a.x1).hypot(a.y2 - a.y1);
    let lb = (b.x2 - b.x1).hypot(b.y2 - b.y1);
    if la < 1e-6 || lb < 1e-6 {
        return false;
    }
    let (nx, ny) = ((a.x2 - a.x1) / la, (a.y2 - a.y1) / la);
    let tol = (wa.min(wb) / 2.0).max(0.1) + 1e-6;
    let offset = |x: f64, y: f64| ((x - a.x1) * ny - (y - a.y1) * nx).abs();
    if offset(b.x1, b.y1) > tol || offset(b.x2, b.y2) > tol {
        return false;
    }
    let along = |x: f64, y: f64| (x - a.x1) * nx + (y - a.y1) * ny;
    let t1 = along(b.x1, b.y1);
    let t2 = along(b.x2, b.y2);
    let lo = t1.min(t2).max(0.0);
    let hi = t1.max(t2).min(la);
    hi - lo > 1.0 - 1e-6
}

/// True when `t` contacts the interior `inner_a..inner_b` of segment `near..far`,
/// ignoring clean `>= 90°` endpoint continuations attached at `near` or `far`.
pub(super) fn touches_segment_interior(
    near: (f64, f64),
    far: (f64, f64),
    inner_a: (f64, f64),
    inner_b: (f64, f64),
    other_width: f64,
    t: &BoardTrace,
) -> bool {
    let tol = (t.width + other_width) / 2.0;
    let p1 = (t.x1, t.y1);
    let p2 = (t.x2, t.y2);
    let clean_at = |end_pt: (f64, f64), inward: (f64, f64)| -> bool {
        let d1 = (p1.0 - end_pt.0).hypot(p1.1 - end_pt.1);
        let d2 = (p2.0 - end_pt.0).hypot(p2.1 - end_pt.1);
        let (attached, away) = if d1 <= tol + 1e-6 && d1 <= d2 {
            (p1, p2)
        } else if d2 <= tol + 1e-6 {
            (p2, p1)
        } else {
            return false;
        };
        unit_vec(away.0 - attached.0, away.1 - attached.1)
            .zip(unit_vec(inward.0 - end_pt.0, inward.1 - end_pt.1))
            .is_some_and(|(vt, vo)| vt.0 * vo.0 + vt.1 * vo.1 <= 1e-3)
    };
    if clean_at(far, near) || clean_at(near, far) {
        return false;
    }
    segment_segment_distance(inner_a, inner_b, p1, p2) < tol - 1e-6
}

pub(super) fn own_copper_iter<'a>(
    traces: &'a [BoardTrace],
    net: &'a str,
    layer: &'a str,
    width: f64,
) -> impl Iterator<Item = OwnCopper> + 'a {
    traces
        .iter()
        .filter(move |t| t.layer == layer && t.net_name.as_deref() == Some(net))
        .map(move |t| OwnCopper {
            a: (t.x1, t.y1),
            b: (t.x2, t.y2),
            radius: (t.width + width) / 2.0,
        })
}

pub(super) fn build_scene(
    keepouts: &[(CopperShape, f64)],
    project: &Project,
    net: &str,
    layer: &str,
    width: f64,
) -> Scene {
    Scene {
        keepouts: keepouts.to_vec(),
        outline: project.board.outline.clone(),
        edge: width / 2.0 + project.design_rules.min_edge_clearance,
        own_copper: own_copper_iter(&project.board.traces, net, layer, width).collect(),
    }
}

pub(super) fn keepouts_clear_segment(
    keepouts: &[(CopperShape, f64)],
    a: (f64, f64),
    b: (f64, f64),
) -> bool {
    keepouts
        .iter()
        .all(|(shape, gap)| shape.distance_to_segment(a, b) >= gap - 1e-6)
}

pub(super) fn outline_clear_segment(
    outline: Option<&Vec<[f64; 2]>>,
    edge: f64,
    a: (f64, f64),
    b: (f64, f64),
) -> bool {
    let Some(poly) = outline else {
        return true;
    };
    point_in_polygon(a.0, a.1, poly)
        && point_in_polygon(b.0, b.1, poly)
        && (0..poly.len()).all(|i| {
            let p = poly[i];
            let q = poly[(i + 1) % poly.len()];
            segment_segment_distance(a, b, (p[0], p[1]), (q[0], q[1])) >= edge - 1e-6
        })
}

/// Zero-clone straight-segment check combining cached keepouts, outline, and
/// filtered same-net copper.
pub(super) fn straight_leg_is_clear_with<I>(
    keepouts: &[(CopperShape, f64)],
    outline: Option<&Vec<[f64; 2]>>,
    edge: f64,
    own_copper: I,
    start: (f64, f64),
    end: (f64, f64),
) -> bool
where
    I: IntoIterator<Item = OwnCopper>,
{
    if (end.0 - start.0).hypot(end.1 - start.1) < 1e-6 {
        return false;
    }
    keepouts_clear_segment(keepouts, start, end)
        && outline_clear_segment(outline, edge, start, end)
        && crate::segment_clears_own_copper(own_copper, start, end, |_, _, _| (true, true))
}

pub(super) fn quick_interactive_leg_candidates(
    scene: &Scene,
    terminals: &TerminalCopper<'_>,
    start: (f64, f64),
    end: (f64, f64),
) -> Vec<Vec<InteractiveRouteSegment>> {
    crate::quick_leg_candidates_with_exempt(scene, start, end, |a, b| {
        terminals.segment_inside(a, b)
    })
}

pub(super) fn quick_interactive_leg(
    scene: &Scene,
    terminals: &TerminalCopper<'_>,
    start: (f64, f64),
    end: (f64, f64),
) -> Option<Vec<InteractiveRouteSegment>> {
    quick_interactive_leg_candidates(scene, terminals, start, end)
        .into_iter()
        .enumerate()
        .min_by_key(|(idx, c)| {
            (
                outside_short_segments(terminals, c),
                internal_90_bends(c),
                *idx,
            )
        })
        .map(|(_, c)| c)
}

pub(super) fn interactive_route_segments_on(
    scene: &Scene,
    pads: &[BoardPad],
    r: &mut ResolvedInteractiveRoute,
    avoid: bool,
    complete: bool,
    max_cells: Option<usize>,
) -> Result<Option<(Vec<InteractiveRouteSegment>, bool)>, String> {
    let start = (r.start.x, r.start.y);
    let end = (r.end.x, r.end.y);
    let start_is_pad = r
        .endpoint_pad_centres
        .iter()
        .any(|&(x, y)| (x - start.0).hypot(y - start.1) < 1e-6);
    let end_is_pad = r
        .endpoint_pad_centres
        .iter()
        .any(|&(x, y)| (x - end.0).hypot(y - end.1) < 1e-6);
    let rect = start_is_pad
        .then(|| {
            pads.iter()
                .find(|p| (p.cx - start.0).hypot(p.cy - start.1) < 1e-6)
                .map(|p| (p.cx, p.cy, p.w / 2.0, p.h / 2.0))
        })
        .flatten();
    let mut leg = crate::interactive::Leg {
        start: r.start,
        end: r.end,
        start_pad_rect: rect,
        start_is_pad,
        end_is_pad,
        end_on_copper: true,
    };
    if let Some(max) = max_cells {
        let grid = crate::interactive::empty_interactive_grid(scene, &leg);
        if grid.cols.saturating_mul(grid.rows) > max {
            return Err(SEARCH_LIMIT.into());
        }
    }
    let result = crate::interactive::route_on(scene, &mut leg, avoid, complete);
    r.end = leg.end;
    Ok(result)
}

pub fn next_copper_id(traces: &[BoardTrace], vias: &[BoardVia], prefix: &str) -> String {
    let occupied = traces
        .iter()
        .map(|item| item.id.as_str())
        .chain(vias.iter().map(|item| item.id.as_str()))
        .collect::<BTreeSet<_>>();
    let mut index = 1usize;
    loop {
        let id = format!("{prefix}-{index}");
        if !occupied.contains(id.as_str()) {
            return id;
        }
        index += 1;
    }
}

pub(super) fn next_board_id(board: &Board, prefix: &str) -> String {
    next_copper_id(&board.traces, &board.vias, prefix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::land::Land;
    use core_rs::DesignRulesConfig;

    fn rect_pad(cx: f64, cy: f64, w: f64, h: f64) -> BoardPad {
        BoardPad {
            cx,
            cy,
            w,
            h,
            net: Some("SIG".into()),
            side: "front".into(),
            plated: false,
            bounds: [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0],
            land: Land {
                x: cx,
                y: cy,
                hx: w / 2.0,
                hy: h / 2.0,
                r: 0.0,
                angle: 0.0,
                right_triangle: false,
            },
        }
    }

    #[test]
    fn terminal_copper_convex_fast_path_and_keepout_cache_work() {
        let pad = rect_pad(100.0, 100.0, 10.0, 6.0);
        let pad_other = BoardPad {
            net: Some("OTHER".into()),
            ..rect_pad(130.0, 100.0, 6.0, 6.0)
        };
        let project = Project {
            board: Board {
                traces: vec![BoardTrace {
                    id: "t-other".into(),
                    layer: "front_copper".into(),
                    width: 2.0,
                    net_name: Some("OTHER".into()),
                    x1: 120.0,
                    y1: 90.0,
                    x2: 120.0,
                    y2: 110.0,
                }],
                vias: vec![],
                zones: vec![],
                layer_count: 2,
                diff_pair_constraints: vec![],
                outline: None,
            },
            design_rules: DesignRulesConfig::default(),
        };
        let pads = [pad, pad_other];
        let terminals = TerminalCopper::new(&project, &pads, "SIG", "front_copper");
        assert!(terminals.segment_inside((96.0, 98.0), (104.0, 102.0)));
        assert!(!terminals.segment_inside((96.0, 100.0), (108.0, 100.0)));

        let mut cache = KeepoutCache::default();
        let len_first = cache
            .get_or_collect(&project, &pads, "SIG", "front_copper", 2.0)
            .len();
        let len_cached = cache
            .get_or_collect(&project, &pads, "SIG", "front_copper", 2.0)
            .len();
        assert_eq!(len_first, 2);
        assert_eq!(len_cached, 2);
        assert_eq!(cache.entries.len(), 1);
    }
}
