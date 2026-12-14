//! Translate a selected part of a rounded run. Only the lengths of straight
//! supports may vary. Fixed ends and constant total length are hard constraints.
use super::*;
type P = (f64, f64);
fn start(t: &BoardTrace) -> P {
    (t.x1, t.y1)
}
fn end(t: &BoardTrace) -> P {
    (t.x2, t.y2)
}
pub(super) fn reverse(t: &mut BoardTrace) {
    std::mem::swap(&mut t.x1, &mut t.x2);
    std::mem::swap(&mut t.y1, &mut t.y2);
    t.bulge = -t.bulge;
}
fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn reject(v: &mut [f64], axis: &[f64]) {
    let d = dot(axis, axis);
    if d < 1e-12 {
        return;
    }
    let k = dot(v, axis) / d;
    for (x, y) in v.iter_mut().zip(axis) {
        *x -= k * y
    }
}

// Project the mouse delta onto feasible motion. A single available axis
// gives a slide; two independent axes let a neighbouring lobe compensate.
fn solve(chain: &[BoardTrace], lo: usize, hi: usize, delta: P) -> Option<Vec<P>> {
    let n = chain.len();
    let mut dirs = vec![(0., 0.); n];
    let mut rows = vec![vec![0.; n]; 5];
    for (i, t) in chain.iter().enumerate() {
        if (lo..=hi).contains(&i) || t.bulge != 0. || t.length() < 1e-6 {
            continue;
        }
        let u = ((t.x2 - t.x1) / t.length(), (t.y2 - t.y1) / t.length());
        dirs[i] = u;
        // Weight by length so very short tangent stubs change less.
        let w = t.length().sqrt();
        rows[0][i] = w;
        rows[1][i] = u.0 * w;
        rows[2][i] = u.1 * w;
        if i < lo {
            rows[3][i] = u.0 * w;
            rows[4][i] = u.1 * w;
        }
    }
    for i in 0..3 {
        let (prev, next) = rows.split_at_mut(i + 1);
        for r in next {
            reject(r, &prev[i]);
        }
    }
    let (x, y) = (&rows[3], &rows[4]);
    let (a, b, c) = (dot(x, x), dot(x, y), dot(y, y));
    let det = a * c - b * b;
    if a + c < 1e-10 {
        return None;
    }
    let (kx, ky) = if det > 1e-10 * (a + c).powi(2) {
        (
            (c * delta.0 - b * delta.1) / det,
            (a * delta.1 - b * delta.0) / det,
        )
    } else {
        (delta.0 / (a + c), delta.1 / (a + c))
    };
    let mut offsets = vec![(0., 0.)];
    for i in 0..n {
        let d = (kx * x[i] + ky * y[i]) * chain[i].length().sqrt();
        let p = offsets[i];
        offsets.push((p.0 + d * dirs[i].0, p.1 + d * dirs[i].1));
    }
    offsets[n] = (0., 0.);
    (offsets[lo].0.hypot(offsets[lo].1) > 1e-6).then_some(offsets)
}

pub(super) fn touches_arc(p: &Project, r: &DragRouteRequest) -> bool {
    r.traces.iter().any(|t| {
        t.bulge != 0.
            || p.board.traces.iter().any(|a| {
                a.bulge != 0.
                    && a.layer == t.layer
                    && a.net_name == t.net_name
                    && [start(a), end(a)]
                        .iter()
                        .any(|&q| q == start(t) || q == end(t))
            })
    })
}

pub(super) fn chain(
    pick: &BoardTrace,
    same: &[&BoardTrace],
    terms: &TerminalCopper,
) -> (Vec<BoardTrace>, BTreeSet<String>) {
    let mut chain = vec![pick.clone()];
    let mut reversed = BTreeSet::new();
    for front in [false, true] {
        loop {
            let at = if front {
                start(&chain[0])
            } else {
                end(chain.last().unwrap())
            };
            if terms.point_touches(at, pick.width) {
                break;
            }
            let mut adjacent = same
                .iter()
                .copied()
                .filter(|t| start(t) == at || end(t) == at);
            let (Some(a), Some(b), None) = (adjacent.next(), adjacent.next(), adjacent.next())
            else {
                break;
            };
            let last = if front {
                &chain[0]
            } else {
                chain.last().unwrap()
            };
            let other = if last.id == a.id { b } else { a };
            if other.width != pick.width || chain.iter().any(|t| t.id == other.id) {
                break;
            }
            let mut t = other.clone();
            if (start(&t) == at) == front {
                reversed.insert(t.id.clone());
                reverse(&mut t);
            }
            if front {
                chain.insert(0, t)
            } else {
                chain.push(t)
            }
        }
    }
    (chain, reversed)
}

pub(super) fn drag(
    p: &Project,
    pads: &[BoardPad],
    r: &DragRouteRequest,
    pick: &BoardTrace,
    delta: P,
) -> Result<Candidate, String> {
    let net = pick.net_name.as_deref().unwrap();
    let terms = TerminalCopper::new(p, pads, net, &pick.layer);
    let same: Vec<_> = p
        .board
        .traces
        .iter()
        .filter(|t| t.net_name == pick.net_name && t.layer == pick.layer)
        .collect();
    let (chain, reversed) = chain(pick, &same, &terms);
    let mut lo = chain.len();
    let mut hi = 0;
    for t in &r.traces {
        let i = chain
            .iter()
            .position(|s| s.id == t.id)
            .ok_or("select a single unbranched arc chain")?;
        lo = lo.min(i);
        hi = hi.max(i);
    }
    let mut cache = KeepoutCache::default();
    let obs = cache.get_or_collect(p, pads, net, &pick.layer, pick.width);
    // Prefer a local edit. Expand only when the adjacent legs cannot
    // accommodate the displacement without changing total length.
    let mut last_window = None;
    for radius in [2, 4, 8, 16, chain.len()] {
        let left = lo.saturating_sub(radius);
        let right = (hi + radius + 1).min(chain.len());
        if last_window == Some((left, right)) {
            break;
        }
        last_window = Some((left, right));
        let run = &chain[left..right];
        let Some(offsets) = solve(run, lo - left, hi - left, delta) else {
            continue;
        };
        for power in 0..7 {
            let scale = 0.5f64.powi(power);
            let mut traces = Vec::new();
            let mut valid = true;
            for (i, t) in run.iter().enumerate() {
                let mut u = t.clone();
                u.x1 += scale * offsets[i].0;
                u.y1 += scale * offsets[i].1;
                u.x2 += scale * offsets[i + 1].0;
                u.y2 += scale * offsets[i + 1].1;
                if (u.x2 - u.x1) * (t.x2 - t.x1) + (u.y2 - u.y1) * (t.y2 - t.y1) <= 1e-10
                    || u.chords().iter().any(|s| {
                        !keepouts_clear_segment(obs, start(s), end(s))
                            || !outline_clear_segment(
                                p.board.outline.as_ref(),
                                p.design_rules.min_edge_clearance + s.width / 2.,
                                start(s),
                                end(s),
                            )
                    })
                {
                    valid = false;
                    break;
                }
                if reversed.contains(&u.id) {
                    reverse(&mut u);
                }
                traces.push(u);
            }
            if !valid
                || (traces.iter().map(BoardTrace::length).sum::<f64>()
                    - run.iter().map(BoardTrace::length).sum::<f64>())
                .abs()
                    > 1e-7
            {
                continue;
            }
            // Do not bridge separate turns or detach interior branch contacts.
            if !safe_contacts(run, &traces, &same, &terms, p.design_rules.min_clearance) {
                continue;
            }
            let removed_trace_ids: Vec<_> = traces.iter().map(|t| t.id.clone()).collect();
            let operations = removed_trace_ids
                .iter()
                .map(|id| ChangeSetOperation::RemoveTrace {
                    trace_id: id.clone(),
                })
                .chain(
                    traces
                        .iter()
                        .cloned()
                        .map(|trace| ChangeSetOperation::AddTrace { trace }),
                )
                .collect();
            return Ok(Candidate {
                anchored: false,
                traces,
                removed_trace_ids,
                operations,
                quick_legs: 0,
            });
        }
    }
    Err("no length-preserving arc movement between fixed contacts".into())
}

pub(super) fn distance(t: &BoardTrace, u: &BoardTrace) -> f64 {
    let a = t.chords();
    let b = u.chords();
    a.iter()
        .flat_map(|x| {
            b.iter().map(move |y| {
                crate::geometry::segment_segment_distance(start(x), end(x), start(y), end(y))
            })
        })
        .fold(f64::INFINITY, f64::min)
}
pub(super) fn safe_contacts(
    old: &[BoardTrace],
    new: &[BoardTrace],
    same: &[&BoardTrace],
    terms: &TerminalCopper,
    gap: f64,
) -> bool {
    for (i, t) in new.iter().enumerate() {
        let before = &old[i];
        if i > 0 && terms.point_touches(start(before), before.width) {
            return false;
        }
        // A tee may land in the middle of a long support, without a
        // shared endpoint. Retain terminal copper on both sides of the edit.
        let contacts = |u: &BoardTrace| {
            let parts = u.chords();
            let half = u.width * 0.5 + 1e-6;
            let vias = terms.vias.iter().map(|v| {
                parts.iter().any(|a| {
                    point_segment_distance(v.x, v.y, a) <= v.diameter_on(terms.layer) * 0.5 + half
                })
            });
            let pads = terms.pads.iter().map(|p| {
                parts.iter().any(|a| {
                    let b = p.bounds();
                    crate::geometry::segment_rect_distance(
                        start(a),
                        end(a),
                        p.cx,
                        p.cy,
                        (b[2] - b[0]) / 2.,
                        (b[3] - b[1]) / 2.,
                    ) <= half
                })
            });
            vias.chain(pads).collect::<Vec<_>>()
        };
        if contacts(before) != contacts(t) {
            return false;
        }
        for s in same {
            if s.id == t.id {
                continue;
            }
            let j = old.iter().position(|u| u.id == s.id);
            if j.is_some_and(|k| k.abs_diff(i) <= 1) {
                continue;
            }
            let other = j.map_or(*s, |k| &new[k]);
            let r = (t.width + s.width) / 2.;
            let d = distance(t, other);
            let prior = distance(before, s);
            if d + 1e-6 < prior.min(r + gap) || (prior <= r && d > r + 1e-6) {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Project, DragRouteRequest) {
        let quarter = (std::f64::consts::PI / 8.).tan();
        let points = [
            (0., 0.),
            (10., 0.),
            (12., 2.),
            (12., 8.),
            (14., 10.),
            (24., 10.),
        ];
        let traces: Vec<_> = points
            .windows(2)
            .enumerate()
            .map(|(i, w)| BoardTrace {
                id: i.to_string(),
                layer: "front_copper".into(),
                width: 0.8,
                net_name: Some("D".into()),
                x1: w[0].0,
                y1: w[0].1,
                x2: w[1].0,
                y2: w[1].1,
                bulge: [0., quarter, 0., -quarter, 0.][i],
            })
            .collect();
        let req = DragRouteRequest {
            traces: vec![traces[1].clone()],
            picked_id: "1".into(),
            grab_x: 11.,
            grab_y: 1.,
            cursor_x: 14.,
            cursor_y: 1.,
            drag_endpoint: None,
        };
        let p = Project {
            board: Board {
                traces,
                vias: vec![],
                zones: vec![],
                layer_count: 2,
                diff_pair_constraints: vec![],
                outline: None,
            },
            design_rules: Default::default(),
        };
        (p, req)
    }

    #[test]
    fn arc_body_handle_and_mixed_selection_preserve_tangents_and_length() {
        let (p, mut req) = fixture();
        for i in 0..4 {
            if i == 1 {
                req.drag_endpoint = Some("end".into())
            }
            if i == 2 {
                req.drag_endpoint = None;
                req.traces = p.board.traces[1..4].to_vec()
            }
            if i == 3 {
                req.traces = vec![p.board.traces[2].clone()];
                req.picked_id = "2".into()
            }
            let c = compute(&p, &[], &req, None).unwrap();
            assert_eq!(c.traces.len(), 5);
            assert_eq!(start(&c.traces[0]), (0., 0.));
            assert_eq!(end(&c.traces[4]), (24., 10.));
            assert!(c.traces.windows(2).all(|w| end(&w[0]) == start(&w[1])));
            assert!((c.traces[1].x1 - 13.).abs() < 1e-8);
            let length = |ts: &[BoardTrace]| ts.iter().map(BoardTrace::length).sum::<f64>();
            assert!((length(&c.traces) - length(&p.board.traces)).abs() < 1e-8);
            for (a, b) in c.traces.iter().zip(&p.board.traces) {
                assert_eq!(a.bulge, b.bulge);
                assert_eq!(a.id, b.id);
                if a.bulge != 0. {
                    assert!((a.length() - b.length()).abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn reversed_arc_keeps_signed_sweep_and_stale_requests_fail() {
        let (mut p, req) = fixture();
        reverse(&mut p.board.traces[3]);
        let c = compute(&p, &[], &req, None).unwrap();
        assert_eq!(c.traces[3].bulge, p.board.traces[3].bulge);
        assert_eq!(end(&c.traces[3]), end(&c.traces[2]));
        p.board.traces[1].bulge *= -1.;
        assert!(compute(&p, &[], &req, None).is_err());
    }

    #[test]
    fn constrained_motion_never_moves_a_branch_or_crosses_foreign_copper() {
        let (mut p, req) = fixture();
        let mut branch = p.board.traces[0].clone();
        branch.id = "tee".into();
        branch.x1 = 10.;
        branch.y1 = -10.;
        p.board.traces.push(branch);
        assert!(compute(&p, &[], &req, None).is_err());
        let barrier = p.board.traces.last_mut().unwrap();
        barrier.net_name = Some("B".into());
        barrier.x1 = 15.;
        barrier.x2 = 15.;
        barrier.y1 = 3.;
        barrier.y2 = 7.;
        if let Ok(c) = compute(&p, &[], &req, None) {
            assert!(
                distance(&c.traces[2], &p.board.traces[5])
                    >= 0.8 + p.design_rules.min_clearance - 1e-6
            );
        }
    }
}
