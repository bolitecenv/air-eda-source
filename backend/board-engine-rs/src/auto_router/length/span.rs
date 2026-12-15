//! Apply an accordion in distance/normal coordinates of a picked track.
//! Original arcs outside the drag are split analytically, never flattened.
use super::*;
type P = (f64, f64);
pub(super) const MAX_TURNS: usize = 128;
const EPS: f64 = 1e-7;
fn start(t: &BoardTrace) -> P {
    (t.x1, t.y1)
}
fn end(t: &BoardTrace) -> P {
    (t.x2, t.y2)
}
fn dist(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}
fn reverse(t: &BoardTrace) -> BoardTrace {
    BoardTrace {
        x1: t.x2,
        y1: t.y2,
        x2: t.x1,
        y2: t.y1,
        bulge: -t.bulge,
        ..t.clone()
    }
}
fn frame(t: &BoardTrace, f: f64) -> (P, f64) {
    let angle = (t.y2 - t.y1).atan2(t.x2 - t.x1) + (f - 0.5) * t.sweep();
    let p = if f <= 0. {
        start(t)
    } else if f >= 1. {
        end(t)
    } else if let Some([x, y]) = t.arc_center() {
        let (s, c) = (f * t.sweep()).sin_cos();
        (
            x + c * (t.x1 - x) - s * (t.y1 - y),
            y + s * (t.x1 - x) + c * (t.y1 - y),
        )
    } else {
        (t.x1 + f * (t.x2 - t.x1), t.y1 + f * (t.y2 - t.y1))
    };
    (p, angle)
}
fn project(t: &BoardTrace, p: P) -> f64 {
    if let Some([x, y]) = t.arc_center() {
        let a = (p.1 - y).atan2(p.0 - x) - (t.y1 - y).atan2(t.x1 - x);
        let f = (a * t.sweep().signum()).rem_euclid(std::f64::consts::TAU) / t.sweep().abs();
        if f <= 1. {
            f
        } else if dist(p, start(t)) < dist(p, end(t)) {
            0.
        } else {
            1.
        }
    } else {
        dist(start(t), closest_point_on_segment(p, start(t), end(t))) / t.length()
    }
}
fn slice(t: &BoardTrace, a: f64, b: f64) -> BoardTrace {
    let (x1, y1) = frame(t, a).0;
    let (x2, y2) = frame(t, b).0;
    BoardTrace {
        x1,
        y1,
        x2,
        y2,
        bulge: ((b - a) * t.sweep() / 4.).tan(),
        ..t.clone()
    }
}

// Walk only unique, tangent, same-width joins. Never choose a branch by proximity.
fn extend(ts: &[BoardTrace], mut t: BoardTrace, seen: &mut BTreeSet<String>) -> Vec<BoardTrace> {
    let mut out = vec![];
    while seen.len() < 512 {
        let mut next = ts.iter().filter(|u| {
            u.id != t.id && u.layer == t.layer && (start(u) == end(&t) || end(u) == end(&t))
        });
        let Some(u) = next.next() else { break };
        if next.next().is_some()
            || u.net_name != t.net_name
            || u.width != t.width
            || u.length() < EPS
            || !u.length().is_finite()
            || seen.contains(&u.id)
        {
            break;
        }
        let n = if start(u) == end(&t) {
            u.clone()
        } else {
            reverse(u)
        };
        if (frame(&n, 0.).1 - frame(&t, 1.).1).cos() < 1. - 1e-8 {
            break;
        }
        seen.insert(n.id.clone());
        t = n;
        out.push(t.clone());
    }
    out
}
struct Path {
    parts: Vec<(f64, BoardTrace)>,
    len: f64,
}
impl Path {
    fn new(ts: Vec<BoardTrace>) -> Self {
        let mut len = 0.;
        let parts = ts
            .into_iter()
            .map(|t| {
                let offset = len;
                len += t.length();
                (offset, t)
            })
            .collect();
        Self { parts, len }
    }
    fn at(&self, s: f64) -> (P, f64) {
        let i = self
            .parts
            .partition_point(|(d, _)| *d <= s)
            .saturating_sub(1);
        let (d, t) = &self.parts[i];
        frame(t, ((s - d) / t.length()).clamp(0., 1.))
    }
    fn nearest(&self, p: P) -> f64 {
        self.parts
            .iter()
            .map(|(d, t)| {
                let f = project(t, p);
                (dist(frame(t, f).0, p), d + t.length() * f)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap()
            .1
    }
    // Map a quarter turn's end tangents to the local track frames. The
    // straight risers stay perpendicular even through a Bézier inflection.
    fn bend(&self, offset: f64, wave: &MeanderGeometry) -> Result<Vec<BoardTrace>, String> {
        let t = &self.parts[0].1;
        let mut out = vec![];
        for (w, &b) in wave.vertices.windows(2).zip(&wave.bulges) {
            let map = |(x, y): P| {
                let (p, h) = self.at(offset + x);
                ((p.0 - y * h.sin(), p.1 + y * h.cos()), h)
            };
            let (a, u) = map(w[0]);
            let (d, v) = map(w[1]);
            let heading = (w[1].1 - w[0].1).atan2(w[1].0 - w[0].0);
            let tangent = |h: f64| (h.cos(), h.sin());
            if (u - v).cos() > 1. - 1e-14 {
                out.push(BoardTrace {
                    x1: a.0,
                    y1: a.1,
                    x2: d.0,
                    y2: d.1,
                    bulge: b,
                    ..t.clone()
                });
            } else {
                out.extend(
                    route_preview_rs::bezier::biarc(
                        t,
                        a,
                        d,
                        tangent(u + heading - 2. * b.atan()),
                        tangent(v + heading + 2. * b.atan()),
                    )
                    .ok_or("Curve too tight for this meander")?,
                );
            }
        }
        Ok(out)
    }
}

#[derive(Debug)]
pub(super) struct Edit {
    removed: Vec<BoardTrace>,
    kept: Vec<BoardTrace>,
    wave: Vec<BoardTrace>,
}
pub(super) fn plan(
    board: &Project,
    mut run: LengthTuneRun,
    click: P,
    pointer: P,
    target: f64,
    tolerance: f64,
    settings: MeanderSettings,
) -> Result<(LengthTuneRun, MeanderGeometry), String> {
    let ts = &board.board.traces;
    let seed = ts
        .iter()
        .find(|t| t.id == run.trace_id)
        .ok_or("Missing trace")?;
    let mut seen = BTreeSet::from([seed.id.clone()]);
    let mut chain = vec![];
    if !run.net.is_empty() {
        chain.extend(
            extend(ts, reverse(seed), &mut seen)
                .iter()
                .rev()
                .map(reverse),
        );
    }
    let mut from =
        chain.iter().map(BoardTrace::length).sum::<f64>() + project(seed, click) * seed.length();
    chain.push(seed.clone());
    if !run.net.is_empty() {
        chain.extend(extend(ts, seed.clone(), &mut seen));
    }
    let mut path = Path::new(chain);
    let mut to = path.nearest(pointer);
    if to < from {
        from = path.len - from;
        to = path.len - to;
        path = Path::new(path.parts.iter().rev().map(|(_, t)| reverse(t)).collect());
    }
    let len = to - from;
    let (a, _) = path.at(from);
    let (b, h) = path.at(to);
    run.run = MeanderRun {
        x0: a.0,
        y0: a.1,
        x1: b.0,
        y1: b.1,
    };
    let base = if run.net.is_empty() {
        path.len
    } else {
        net_total_length(board, &run.net)
    };
    if target > 0. && target <= base + tolerance {
        return Err("Target length already reached".into());
    }
    let normal = (pointer.1 - b.1) * h.cos() - (pointer.0 - b.0) * h.sin();
    let floor = settings.min_amplitude_mm * 10.;
    let drag = if normal.abs() < EPS {
        floor
    } else {
        normal.abs().max(floor).copysign(normal)
    };
    let flat = MeanderRun {
        x0: 0.,
        y0: 0.,
        x1: len,
        y1: 0.,
    };
    let limit = if target > 0. {
        target
    } else {
        base + 2. * MAX_TURNS as f64 * settings.max_amplitude_mm * 10.
    };
    let mut g = styled_wave(base, limit, drag, &flat, settings);
    g.horizontal = (b.0 - a.0).abs() > (b.1 - a.1).abs();
    if g.teeth == 0 {
        g.points = vec![a, b];
        g.delta = if target > 0. { target - base } else { 0. };
        return Ok((run, g));
    }
    // Remove the straight solver's two leads: preserve real baseline there.
    let lead = g.vertices[1].0;
    let lo = from + lead;
    let hi = to - lead;
    let mut anchors = [path.at(lo).0, path.at(hi).0];
    let mut removed = vec![];
    let mut kept = vec![];
    for (s, t) in &path.parts {
        let l = t.length();
        if *s >= hi - EPS || s + l <= lo + EPS {
            continue;
        }
        removed.push(t.clone());
        if *s < lo - EPS {
            let prefix = slice(t, 0., (lo - s) / l);
            anchors[0] = end(&prefix);
            kept.push(prefix);
        } else if removed.len() == 1 {
            anchors[0] = start(t);
        }
        if s + l > hi + EPS {
            let suffix = slice(t, (hi - s) / l, 1.);
            anchors[1] = start(&suffix);
            kept.push(suffix);
        } else {
            anchors[1] = end(t);
        }
    }
    if removed.is_empty() {
        return Err("Select a longer span".into());
    }
    let mut wave = vec![];
    // Correct the planar length estimate using actual tangent arc lengths.
    for iteration in 0..5 {
        let planar_len = g.net_len;
        g.vertices.pop();
        g.vertices.remove(0);
        g.bulges.pop();
        g.bulges.remove(0);
        wave = path.bend(from, &g)?;
        // Share the cut coordinates bit-for-bit with the preserved copper.
        (wave[0].x1, wave[0].y1) = anchors[0];
        let last = wave.last_mut().ok_or("Empty meander")?;
        (last.x2, last.y2) = anchors[1];
        let gain = wave.iter().map(BoardTrace::length).sum::<f64>() - (hi - lo);
        g.full_len = len + gain;
        g.net_len = base + gain;
        g.delta = if target > 0. { target - g.net_len } else { 0. };
        if g.delta.abs() < 1e-6 {
            break;
        }
        let adjusted = styled_wave(base, planar_len + g.delta, drag, &flat, settings);
        if adjusted.teeth != g.teeth
            || (adjusted.amplitude - g.amplitude).abs() < 1e-9
            || iteration == 4
        {
            break;
        }
        g = adjusted;
    }
    g.horizontal = (b.0 - a.0).abs() > (b.1 - a.1).abs();
    g.vertices = std::iter::once(anchors[0])
        .chain(wave.iter().map(end))
        .collect();
    g.bulges = wave.iter().map(|t| t.bulge).collect();
    g.points = vec![start(&wave[0])];
    for t in &wave {
        g.points.extend(t.chords().iter().map(end));
    }
    g.edit = Some(Edit {
        removed,
        kept,
        wave,
    });
    Ok((run, g))
}

impl Edit {
    pub(super) fn commit(
        &self,
        p: &mut Project,
        run: &LengthTuneRun,
        g: &MeanderGeometry,
        library: &HashMap<String, ComponentFootprint>,
    ) -> Result<(), String> {
        let source = &self.removed[0];
        let ids: BTreeSet<_> = self.removed.iter().map(|t| t.id.as_str()).collect();
        let a = g.points[0];
        let b = *g.points.last().unwrap();
        if is_persisted_copper_layer(p, &run.layer) {
            let pads = resolve_board_pads(p, library);
            let clear = reconstruct::clearance(p, source, &g.points, &[], &pads, false);
            if !g.points.windows(2).all(|w| clear(w[0], w[1])) {
                return Err("Meander violates copper or board-edge clearance".into());
            }
            let interior = |pt: P| {
                dist(pt, a) > EPS
                    && dist(pt, b) > EPS
                    && self.removed.iter().any(|t| {
                        let f = project(t, pt);
                        dist(frame(t, f).0, pt) < 1e-5
                            && !self
                                .kept
                                .iter()
                                .any(|k| dist(frame(k, project(k, pt)).0, pt) < 1e-5)
                    })
            };
            if p.board.vias.iter().any(|v| {
                v.net_name == source.net_name
                    && v.connects_layer(&run.layer)
                    && interior((v.x, v.y))
            }) || pads
                .iter()
                .any(|pad| pad.net == source.net_name && interior((pad.cx, pad.cy)))
            {
                return Err("Cannot move an interior pad or via".into());
            }
            for t in p
                .board
                .traces
                .iter()
                .filter(|t| {
                    t.layer == run.layer
                        && t.net_name == source.net_name
                        && !ids.contains(t.id.as_str())
                })
                .chain(&self.kept)
            {
                if interior(start(t)) || interior(end(t)) {
                    return Err("Cannot move a branch".into());
                }
                for chord in t.chords() {
                    if g.points.windows(2).any(|w| {
                        let (u, v) =
                            closest_points_segment_segment(w[0], w[1], start(&chord), end(&chord));
                        dist(u, v) < (t.width + run.width) / 2.
                            && dist(u, a) > run.width
                            && dist(u, b) > run.width
                    }) {
                        return Err("Meander would touch another segment".into());
                    }
                }
            }
            // Compare non-neighbouring bends after mapping onto the curve.
            let gap = run.width + p.design_rules.min_clearance;
            let mut offset = 0.;
            let mut chords = vec![];
            for t in &self.wave {
                if t.bulge != 0. && t.length() / t.sweep().abs() < run.width / 2. - EPS {
                    return Err("Bend radius too small".into());
                }
                for c in t.chords() {
                    let u = start(&c);
                    let v = end(&c);
                    chords.push((offset, u, v));
                    offset += dist(u, v);
                }
            }
            for (i, &(s, u, v)) in chords.iter().enumerate() {
                for &(d, x, y) in &chords[i + 1..] {
                    if d - s - dist(u, v) < gap * 1.6
                        || u.0.min(v.0) > x.0.max(y.0) + gap
                        || x.0.min(y.0) > u.0.max(v.0) + gap
                        || u.1.min(v.1) > x.1.max(y.1) + gap
                        || x.1.min(y.1) > u.1.max(v.1) + gap
                    {
                        continue;
                    }
                    let (l, r) = closest_points_segment_segment(u, v, x, y);
                    if dist(l, r) < gap - EPS {
                        return Err(
                            "Meander folds too close. Increase spacing or reduce amplitude".into(),
                        );
                    }
                }
            }
        }
        let seq = next_length_tune_sequence(p, &run.net);
        let traces = &mut p.board.traces;
        traces.retain(|t| !ids.contains(t.id.as_str()));
        for (i, t) in self.kept.iter().chain(&self.wave).enumerate() {
            traces.push(BoardTrace {
                id: format!("lt-{}-{seq}-{}", run.net, i + 1),
                ..t.clone()
            });
        }
        Ok(())
    }
}
