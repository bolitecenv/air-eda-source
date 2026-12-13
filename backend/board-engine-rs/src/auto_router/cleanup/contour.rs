//! A 45° approach, a tangent to expanded copper, then a 45° departure.
//! Tangents keep endpoints fixed. Free SMD escapes can shift inside a pad.
//! Support lines suggest routes; the exact board
//! clearance test decides whether those routes are legal.
use super::{
    ends, is_sharp_turn, length, pad_on, short_jogs, BoardPad, BoardTrace, Point, Project, EPS,
};
use std::collections::BTreeSet;

const D: f64 = std::f64::consts::FRAC_1_SQRT_2;
const AXES: [Point; 4] = [(1., 0.), (D, D), (0., 1.), (-D, D)];

fn dot(a: Point, b: Point) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn normal(t: Point) -> Point {
    (-t.1, t.0)
}

fn sharp_turns(pts: &[Point]) -> usize {
    pts.windows(3)
        .filter(|w| {
            is_sharp_turn(
                (w[1].0 - w[0].0, w[1].1 - w[0].1),
                (w[2].0 - w[1].0, w[2].1 - w[1].1),
            )
        })
        .count()
}

/// A fixed pad may be in the middle of a through route. A short diagonal
/// approaching it can reverse the previous turn even on a smooth detour.
pub(super) fn joins_are_smooth(
    old: &[Point],
    new: &[Point],
    neighbor: impl Fn(Point) -> Option<Point>,
) -> bool {
    for reverse in [false, true] {
        let first = if reverse { old[old.len() - 1] } else { old[0] };
        let Some(prev) = neighbor(first) else {
            continue;
        };
        let join = |path: &[Point]| {
            let mut pts = vec![prev];
            if reverse {
                pts.extend(path.iter().rev().take(3).copied());
            } else {
                pts.extend(path.iter().take(3).copied());
            }
            pts
        };
        let (a, b) = (join(old), join(new));
        if a[1] != b[1]
            || short_jogs(&b) > short_jogs(&a)
            || sharp_turns(&b[..3]) > sharp_turns(&a[..3])
        {
            return false;
        }
    }
    true
}

struct Support {
    offset: f64,
    start: f64,
    end: f64,
}

#[derive(Default)]
pub(super) struct Contours {
    offsets: [Vec<Support>; 4],
}

impl Contours {
    // Limit support generation to the chain's bounding box. The clearance
    // callback still checks the entire board, including objects outside it.
    pub(super) fn near_chain(
        project: &Project,
        pads: &[BoardPad],
        traces: &[BoardTrace],
        graphics: &[BoardTrace],
        removed: &BTreeSet<String>,
        t: &BoardTrace,
        points: &[Point],
    ) -> Self {
        let mut bounds = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for &(x, y) in points {
            bounds[0] = bounds[0].min(x);
            bounds[1] = bounds[1].min(y);
            bounds[2] = bounds[2].max(x);
            bounds[3] = bounds[3].max(y);
        }
        let nearby = |a: Point, b: Point, radius: f64| {
            a.0.max(b.0) >= bounds[0] - radius
                && a.0.min(b.0) <= bounds[2] + radius
                && a.1.max(b.1) >= bounds[1] - radius
                && a.1.min(b.1) <= bounds[3] + radius
        };
        let rules = &project.design_rules;
        let mut lines = Self::default();
        for p in pads {
            if p.net == t.net_name || !pad_on(p, &t.layer) {
                continue;
            }
            let r = t.width / 2. + rules.pad_track_clearance(p.plated);
            if nearby((p.cx, p.cy), (p.cx, p.cy), r + p.w.hypot(p.h) / 2.) {
                let land = p.land();
                lines.add(&land.core_corners(), r + land.r);
            }
        }
        for v in &project.board.vias {
            if v.net_name == t.net_name || !v.connects_layer(&t.layer) {
                continue;
            }
            let r = (t.width + v.diameter_on(&t.layer)) / 2. + rules.min_via_track_clearance;
            let center = (v.x, v.y);
            if nearby(center, center, r) {
                lines.add(&[center], r);
            }
        }
        for u in traces.iter().chain(graphics) {
            if u.layer != t.layer || u.net_name == t.net_name || removed.contains(&u.id) {
                continue;
            }
            let r = (t.width + u.width) / 2. + rules.min_clearance;
            let [a, b] = ends(u);
            if nearby(a, b, r) {
                lines.add(&[a, b], r);
            }
        }
        lines
    }
    /// Project the centre of a free SMD terminal onto an octilinear line
    /// through a later bend. Only land where the full track fits on the pad.
    pub(super) fn escape(
        mut pts: Vec<Point>,
        pad: &BoardPad,
        width: f64,
        clear: &impl Fn(Point, Point) -> bool,
    ) -> Vec<Point> {
        let center = (pad.cx, pad.cy);
        let land = pad.land();
        if pad.plated || land.point_sdf(center.0, center.1) > -width / 2. {
            return pts;
        }
        let mut best = None;
        for i in (2..pts.len().min(6)).rev() {
            let b = pts[i];
            for axis in AXES {
                let d = dot(axis, center) - dot(axis, b);
                let a = (b.0 + d * axis.0, b.1 + d * axis.1);
                if d.abs() < 3. - EPS || land.point_sdf(a.0, a.1) > -width / 2. + EPS {
                    continue;
                }
                let mut trial = vec![a];
                trial.extend_from_slice(&pts[i..]);
                let trial = super::merge_collinear_points(trial);
                if trial.len() < 2
                    || length(&trial) > length(&pts) + EPS
                    || short_jogs(&trial) > short_jogs(&pts)
                    || sharp_turns(&trial) > sharp_turns(&pts)
                    || super::has_self_contact(&trial)
                    || !clear(a, b)
                {
                    continue;
                }
                let rank = (short_jogs(&trial), sharp_turns(&trial), trial.len());
                if best.as_ref().is_none_or(|(old, _)| rank < *old) {
                    best = Some((rank, trial));
                }
            }
        }
        if let Some((_, trial)) = best {
            pts = trial;
        }
        pts
    }

    /// Check short windows as well as the whole span. A single tangent
    /// often clears one obstacle but cannot pass two staggered ones.
    pub(super) fn simplify(
        &self,
        mut pts: Vec<Point>,
        clear: &impl Fn(Point, Point) -> bool,
    ) -> Vec<Point> {
        if let Some(path) = self.tighten(&pts, clear) {
            return path;
        }
        let mut i = 0;
        while i + 3 < pts.len() {
            let end = (i + 6).min(pts.len() - 1);
            for j in (i + 3..=end).rev() {
                if i == 0 && j + 1 == pts.len() {
                    continue;
                }
                let Some(replacement) = self.tighten(&pts[i..=j], clear) else {
                    continue;
                };
                let mut trial = pts.clone();
                trial.splice(i..=j, replacement);
                // Include the two boundary turns when judging a local edit.
                if sharp_turns(&trial) <= sharp_turns(&pts)
                    && short_jogs(&trial) <= short_jogs(&pts)
                    && !super::has_self_contact(&trial)
                {
                    pts = trial;
                    break;
                }
            }
            i += 1;
        }
        pts
    }

    // A via is a point, a track is a segment, and a rotated pad is its
    // polygonal core. Expanding by a disk shifts both supports by its radius.
    fn add(&mut self, core: &[Point], radius: f64) {
        for (lines, t) in self.offsets.iter_mut().zip(AXES) {
            let n = normal(t);
            let mut start = f64::INFINITY;
            let mut end = f64::NEG_INFINITY;
            let mut lo = f64::INFINITY;
            let mut hi = f64::NEG_INFINITY;
            for &p in core {
                start = start.min(dot(t, p));
                end = end.max(dot(t, p));
                let d = dot(n, p);
                lo = lo.min(d);
                hi = hi.max(d);
            }
            // Some DRC checks compare strictly. Leave a numerical margin
            // when converting a diagonal support back to board coordinates.
            let margin = 4. * EPS;
            for offset in [lo - radius - margin, hi + radius + margin] {
                lines.push(Support { offset, start, end });
            }
        }
    }

    fn tighten(&self, pts: &[Point], clear: &impl Fn(Point, Point) -> bool) -> Option<Vec<Point>> {
        if pts.len() < 4 {
            return None;
        }
        let a = pts[0];
        let b = *pts.last()?;
        let max_len = length(pts);
        let jogs = short_jogs(pts);
        let sharp = sharp_turns(pts) != 0;
        let mut candidates = vec![];
        for (lines, axis) in self.offsets.iter().zip(AXES) {
            let forward = dot(axis, b) - dot(axis, a);
            let t = if forward >= 0. {
                axis
            } else {
                (-axis.0, -axis.1)
            };
            let n = normal(axis);
            let (na, nb) = (dot(n, a), dot(n, b));
            if forward.abs() < (na - nb).abs() + 3. - EPS {
                continue;
            }
            for line in lines {
                let offset = line.offset;
                // Each 45° ray advances as far along the line as its
                // perpendicular distance to it. No grid rounding is needed.
                let (u, v) = (offset - na, offset - nb);
                let middle = forward.abs() - u.abs() - v.abs();
                if middle < 3. - EPS || u.abs().min(v.abs()) < 3. * D - EPS {
                    continue;
                }
                let len = middle + (u.abs() + v.abs()) / D;
                let jog = usize::from(u * v < 0. && middle <= 10. + EPS);
                if len > max_len + EPS
                    || jog > jogs
                    || (pts.len() == 4 && jog == jogs && !sharp && len >= max_len - EPS)
                {
                    continue;
                }
                let p = (a.0 + n.0 * u + t.0 * u.abs(), a.1 + n.1 * u + t.1 * u.abs());
                let q = (b.0 + n.0 * v - t.0 * v.abs(), b.1 + n.1 * v - t.1 * v.abs());
                let (x, y) = (dot(axis, p), dot(axis, q));
                if x.max(y) < line.start - EPS || x.min(y) > line.end + EPS {
                    continue;
                }
                candidates.push((jog, len, [a, p, q, b]));
            }
        }
        candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        candidates.dedup_by(|x, y| x.2 == y.2);
        candidates.into_iter().find_map(|(_, _, path)| {
            (clear(path[1], path[2]) && clear(path[0], path[1]) && clear(path[2], path[3]))
                .then(|| path.to_vec())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::pad_geometry::Land;

    #[test]
    fn rotated_rounded_pad_supports_follow_its_axes() {
        let land = Land::new(0., 0., 16., 8., "roundrect", 0.25, 45.);
        let mut lines = Contours::default();
        lines.add(&land.core_corners(), land.r + 1.);
        for (axis, distance) in [(1, 5.), (3, 9.)] {
            let offsets = &lines.offsets[axis];
            assert!((offsets[0].offset + distance).abs() < 5. * EPS);
            assert!((offsets[1].offset - distance).abs() < 5. * EPS);
        }
    }

    #[test]
    fn through_pad_reversal_is_visible_from_either_end() {
        let mut original = [(0., 0.), (8., 8.), (30., 8.), (38., 0.)];
        let mut shorter = [(0., 0.), (5.8, 5.8), (32.2, 5.8), (38., 0.)];
        let prev = |p| (p == (0., 0.)).then_some((-28., 0.));
        for _ in 0..2 {
            assert_eq!(short_jogs(&shorter), 0);
            assert!(!joins_are_smooth(&original, &shorter, prev));
            assert!(joins_are_smooth(&original, &shorter, |_| None));
            original.reverse();
            shorter.reverse();
        }
    }

    #[test]
    fn local_shortening_must_not_create_jogs_at_the_joins() {
        let mut lines = Contours::default();
        lines.add(&[(30., 0.)], 6.25);
        let path = vec![
            (-10., 0.),
            (0., 0.),
            (14., 14.),
            (46., 14.),
            (60., 0.),
            (70., 0.),
        ];
        // Only the middle detour is movable. Its new 45° leads would
        // each be under 1 mm between two turns of opposite sign.
        let clear = |a: Point, b: Point| a.0 >= 0. && b.0 <= 60.;
        assert!(lines.tighten(&path[1..5], &clear).is_some());
        assert_eq!(lines.simplify(path.clone(), &clear), path);
    }

    #[test]
    fn distant_support_is_not_a_local_detour() {
        let mut lines = Contours::default();
        lines.add(&[(200., 0.)], 6.);
        let path = vec![(0., 0.), (14., 14.), (46., 14.), (60., 0.)];
        assert_eq!(
            lines.simplify(path.clone(), &|_, _| panic!("irrelevant support")),
            path
        );
    }

    #[test]
    fn check_all_legs_and_preserve_reversed_endpoints() {
        let mut lines = Contours::default();
        lines.add(&[(30., 0.)], 6.25);
        let path = vec![(60., 0.), (50., 10.), (10., 10.), (0., 0.)];
        for blocked in [0, 1, 2] {
            let clear = |a: Point, b: Point| {
                let leg = if a == path[0] {
                    0
                } else if b == path[3] {
                    2
                } else {
                    1
                };
                leg != blocked
            };
            assert_eq!(lines.simplify(path.clone(), &clear), path);
        }
        let shortened = lines.simplify(path.clone(), &|_, _| true);
        assert_eq!(shortened.first(), path.first());
        assert_eq!(shortened.last(), path.last());
        assert!(length(&shortened) < length(&path));
        assert_eq!(lines.simplify(shortened.clone(), &|_, _| true), shortened);
    }
}
