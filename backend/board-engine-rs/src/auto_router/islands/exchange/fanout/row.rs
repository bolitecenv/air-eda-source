//! Work in the coordinate system of each package edge. The normal points
//! away from the package and the tangent follows increasing board x or y.
use super::*;
mod patterns;
use crate::common::footprint::BoardPad;
use crate::common::pad_geometry::Land;
pub(super) use patterns::{coupled, Pattern};

#[derive(Clone, Copy)]
struct Frame {
    origin: P,
    normal: P,
}
impl Frame {
    fn local(self, p: P) -> P {
        let (a, b) = self.normal;
        let (x, y) = (p.0 - self.origin.0, p.1 - self.origin.1);
        (b.abs() * x + a.abs() * y, a * x + b * y)
    }
    fn world(self, p: P) -> P {
        let (a, b) = self.normal;
        (
            self.origin.0 + b.abs() * p.0 + a * p.1,
            self.origin.1 + a.abs() * p.0 + b * p.1,
        )
    }
}
struct Pin<'a> {
    pad: &'a BoardPad,
    pos: P,
    open: bool,
}
struct Row<'a> {
    pins: Vec<Pin<'a>>,
    frame: Frame,
}
fn rows<'a>(pads: &'a [BoardPad], opens: &BTreeSet<(&str, &str)>, spacing: f64) -> Vec<Row<'a>> {
    let mut by = BTreeMap::new();
    for p in pads {
        if p.plated || p.net.is_none() {
            continue;
        }
        let (w, h) = p.land().world_half_extents();
        let (dx, dy) = (p.cx - p.part_cx, p.cy - p.part_cy);
        let dir = if w > 1.4 * h {
            (dx.signum() as i8, 0)
        } else if h > 1.4 * w {
            (0, dy.signum() as i8)
        } else {
            continue;
        };
        let normal = (dir.0 as f64, dir.1 as f64);
        let f = Frame {
            origin: (p.cx + normal.0 * w, p.cy + normal.1 * h),
            normal,
        };
        let key = (
            &p.component_id,
            dir,
            ((f.origin.0 * normal.0 + f.origin.1 * normal.1) * 10.).round() as i64,
        );
        let row = by.entry(key).or_insert_with(|| Row {
            pins: vec![],
            frame: f,
        });
        let pos = row.frame.local((p.cx, p.cy));
        row.pins.push(Pin {
            pad: p,
            pos,
            open: opens.contains(&(p.component_id.as_str(), p.pin.as_str())),
        });
    }
    let mut out = vec![];
    for mut r in by.into_values() {
        r.pins.sort_by(|a, b| a.pos.0.total_cmp(&b.pos.0));
        if r.pins.len() < 2 {
            continue;
        }
        let pitch = r
            .pins
            .windows(2)
            .map(|w| w[1].pos.0 - w[0].pos.0)
            .fold(f64::INFINITY, f64::min);
        if pitch > spacing || pitch < 1. {
            continue;
        }
        out.push(r)
    }
    out.sort_by_key(|r| Reverse(r.pins.iter().filter(|q| q.open).count()));
    out
}
fn push(a: P, b: P, limit: f64) -> P {
    let (x, y) = (a.0 - b.0, a.1 - b.1);
    let d2 = x * x + y * y;
    if d2 >= limit * limit {
        return (0., 0.);
    }
    if d2 < 1e-16 {
        return (0., limit);
    }
    let f = limit / d2.sqrt() - 1.;
    (f * x, f * y)
}
fn shift(p: &mut P, q: P, k: f64) {
    p.0 += q.0 * k;
    p.1 += q.1 * k
}
fn proj(a: P, b: P, q: P) -> (P, f64) {
    let (x, y) = (b.0 - a.0, b.1 - a.1);
    let t = (((q.0 - a.0) * x + (q.1 - a.1) * y) / (x * x + y * y).max(1e-10)).clamp(0., 1.);
    ((a.0 + t * x, a.1 + t * y), t)
}
fn against(land: Land, q: P, limit: f64) -> P {
    let x = q.0 - land.x;
    let y = q.1 - land.y;
    let (w, h) = (land.hx, land.hy);
    let gap = limit + land.r;
    if x.abs() > w + gap || y.abs() > h + gap {
        return (0., 0.);
    }
    let (u, v) = (x.clamp(-w, w), y.clamp(-h, h));
    if u == x && v == y {
        if w - x.abs() < h - y.abs() {
            ((w + gap) * x.signum() - x, 0.)
        } else {
            (0., (h + gap) * y.signum() - y)
        }
    } else {
        push((x, y), (u, v), gap)
    }
}
// Alternate between near/far via seeds. Project overlapping barrels,
// traces and pad keepouts apart with the first point pinned inside each
// pad. Exact physical checks are still required (e.g. segment crossings).
fn solve(
    row: &Row,
    pads: &[BoardPad],
    rules: &DesignRulesConfig,
    via: ViaSpec,
    progress: &ProgressReporter,
) -> Option<Vec<[P; 4]>> {
    let f = row.frame;
    let w = rules.min_track_width;
    let tr = w / 2. + rules.pad_track_clearance(false);
    let vr = via.diameter / 2. + rules.min_via_pad_clearance;
    let gap = (w + via.diameter) / 2. + rules.min_via_track_clearance;
    let pitch = ripup::via_spacing(rules, (via.diameter, via.drill), (via.diameter, via.drill));
    let width = w + rules.min_clearance;
    let mut lands = vec![];
    let pins = &row.pins;
    let n = pins.len();
    let center = (pins[0].pos.0 + pins[n - 1].pos.0) * 0.5;
    let pad_pitch = (pins[n - 1].pos.0 - pins[0].pos.0) / (n - 1) as f64;
    for p in pads {
        let mut land = p.land();
        let (x, y) = f.local((p.cx, p.cy));
        let (a, b) = land.world_half_extents();
        let (hx, hy) = if f.normal.0 == 0. { (a, b) } else { (b, a) };
        if x + hx < pins[0].pos.0 - 3. * pitch
            || x - hx > pins[n - 1].pos.0 + 3. * pitch
            || y + hy < -pitch
            || y - hy > 4. * pitch
        {
            continue;
        }
        land.x = x;
        land.y = y;
        land.hx = hx - land.r;
        land.hy = hy - land.r;
        land.angle = 0.;
        lands.push((land, p.net.as_ref(), p.side == pins[0].pad.side || p.plated));
    }
    let mut rng = 109u64; // reproducible jitter for congested rows
    let mut rand = || {
        rng = rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((rng >> 32) as u32) as f64 / u32::MAX as f64
    };

    for k in 0..48 {
        if progress.is_cancelled() {
            return None;
        }
        let ends = k % 3 != 1 && n > 6 && pad_pitch < gap * 0.9;
        let mut paths = vec![];
        for (i, p) in pins.iter().enumerate() {
            let x = p.pos.0;
            if ends && (i == 0 || i == n - 1) {
                let a = p.pos;
                let b = (x + (x - center).signum() * (tr + vr), a.1);
                paths.push([a, a, b, b]);
                continue;
            }
            let far = if k < 6 {
                (i + k) % 2 == 0
            } else {
                rand() < 0.5
            };
            let spread = gap.max(pad_pitch);
            let u = center
                + (i as f64 - (n - 1) as f64 * 0.5) * spread
                + if k < 6 { 0. } else { (rand() - 0.5) * 2. };
            let y = if far { vr + pitch * 0.83 } else { vr + 0.1 };
            paths.push([(x, (-0.8f64).max(p.pos.1)), (x, 0.5), (u, vr + 0.1), (u, y)]);
        }
        for iter in 0..320 {
            let mut err: f64 = 0.;
            for i in 0..n {
                let net = pins[i].pad.net.as_ref();
                let v = paths[i][3];
                for &(land, owner, same) in &lands {
                    let q = against(land, v, vr + 0.03);
                    err = err.max(q.0.abs() + q.1.abs());
                    shift(&mut paths[i][3], q, 0.75);
                    if !same || owner == net {
                        continue;
                    }
                    for j in 0..3 {
                        let a = paths[i][j];
                        let b = paths[i][j + 1];
                        if (land.x - a.0.max(b.0)).max(a.0.min(b.0) - land.x)
                            > land.hx + land.r + tr + 0.1
                            || (land.y - a.1.max(b.1)).max(a.1.min(b.1) - land.y)
                                > land.hy + land.r + tr + 0.1
                        {
                            continue;
                        }
                        let (p, _) =
                            closest_points_segment_rect(a, b, land.x, land.y, land.hx, land.hy);
                        let q = against(land, p, tr + 0.03);
                        let t = proj(a, b, p).1;
                        err = err.max(q.0.abs() + q.1.abs());
                        if j > 0 {
                            shift(&mut paths[i][j], q, 1. - t);
                        }
                        shift(&mut paths[i][j + 1], q, t);
                    }
                }
                for h in 0..n {
                    if i == h {
                        continue;
                    }
                    if i < h {
                        let q = push(paths[i][3], paths[h][3], pitch + 0.03);
                        err = err.max(q.0.abs() + q.1.abs());
                        shift(&mut paths[i][3], q, 0.5);
                        shift(&mut paths[h][3], q, -0.5);
                    }
                    if net == pins[h].pad.net.as_ref() {
                        continue;
                    }
                    for j in 0..4 {
                        for l in 0..3 {
                            let (p, t) = proj(paths[h][l], paths[h][l + 1], paths[i][j]);
                            let q = push(paths[i][j], p, if j == 3 { gap } else { width } + 0.03);
                            err = err.max(q.0.abs() + q.1.abs());
                            if j > 0 {
                                shift(&mut paths[i][j], q, 0.48);
                            }
                            if l > 0 {
                                shift(&mut paths[h][l], q, -0.48 * (1. - t));
                            }
                            shift(&mut paths[h][l + 1], q, -0.48 * t);
                        }
                    }
                }
            }
            if err < 0.018 {
                let ans: Vec<_> = paths.iter().map(|a| a.map(|p| f.world(p))).collect();
                return Some(ans);
            }
            if iter > 100 && err > 0.65 {
                break;
            }
        }
    }
    None
}
pub(super) fn bundles(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    progress: &ProgressReporter,
) -> Vec<Bundle> {
    let c = board_connectivity(p, lib);
    let opens = c
        .open_connections
        .iter()
        .flat_map(|a| [&a.from, &a.to])
        .filter_map(|id| id.rsplit('/').next()?.split_once(':'))
        .collect();
    let pads = resolve_board_pads(p, lib);
    let (routes, _, _) = collect_net_routes(p, lib, None);
    let via = ripup::via_spec_for_routes(p, &routes);
    let r = &p.design_rules;
    let pitch = ripup::via_spacing(r, (via.diameter, via.drill), (via.diameter, via.drill));
    let mut res = vec![];
    for mut row in rows(&pads, &opens, pitch) {
        if progress.is_cancelled() {
            break;
        }
        while row.pins.len() > 1 && row.pins.iter().any(|a| a.open) {
            if row.pins.len() <= 12 {
                if let Some(paths) = solve(&row, &pads, r, via, progress) {
                    let mut ts = vec![];
                    let mut vs = vec![];
                    for (pin, path) in row.pins.iter().zip(paths) {
                        let pad = pin.pad;
                        let net_name = pad.net.clone();
                        let (x, y) = path[3];
                        vs.push(BoardVia {
                            id: String::new(),
                            net_name: net_name.clone(),
                            diameter: via.diameter,
                            drill: via.drill,
                            x,
                            y,
                            stack: None,
                        });
                        for w in path.windows(2) {
                            let [(x1, y1), (x2, y2)] = [w[0], w[1]];
                            if (x1 - x2).hypot(y1 - y2) < 1e-8 {
                                continue;
                            }
                            ts.push(BoardTrace {
                                bulge: 0.0,
                                id: String::new(),
                                layer: format!("{}_copper", pad.side),
                                net_name: net_name.clone(),
                                width: r.min_track_width,
                                x1,
                                y1,
                                x2,
                                y2,
                            });
                        }
                    }
                    res.push((ts, vs));
                    break;
                }
            }
            if row.pins.iter().take_while(|a| !a.open).count()
                > row.pins.iter().rev().take_while(|a| !a.open).count()
            {
                row.pins.remove(0);
            } else {
                row.pins.pop();
            }
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_frame_is_invertible_on_all_four_package_edges() {
        for normal in [(0., 1.), (0., -1.), (1., 0.), (-1., 0.)] {
            let f = Frame {
                normal,
                origin: (13., 22.),
            };
            let point = (3., -1.);
            assert_eq!(f.local(f.world(point)), point);
            assert_eq!(
                f.world((0., 2.)),
                (13. + 2. * normal.0, 22. + 2. * normal.1)
            );
        }
    }

    #[test]
    fn a_dense_row_with_one_open_pin_escapes_as_a_group() {
        let pads: Vec<_> = (0..6)
            .map(|i| BoardPad {
                component_id: "package".into(),
                pin: i.to_string(),
                net: Some(format!("signal-{i}")),
                side: "front".into(),
                shape: "rect".into(),
                w: 2.,
                h: 8.,
                cx: 100. + 5. * i as f64,
                cy: 20.,
                part_cx: 112.5,
                part_cy: 40.,
                component_path: None,
                angle: 0.,
                refdes: "U1".into(),
                roundrect_rratio: 0.,
                plated: false,
                round: false,
            })
            .collect();
        let rules = DesignRulesConfig {
            min_clearance: 1.5,
            min_track_width: 1.5,
            min_via_pad_clearance: 2.,
            min_via_track_clearance: 2.,
            min_via_clearance: 2.,
            ..Default::default()
        };
        let spec = ViaSpec {
            diameter: 6.,
            drill: 3.,
            ..Default::default()
        };
        let pitch = ripup::via_spacing(&rules, (6., 3.), (6., 3.));
        assert!(rows(&pads, &BTreeSet::new(), pitch)[0]
            .pins
            .iter()
            .all(|p| !p.open));
        let found = rows(&pads, &BTreeSet::from([("package", "3")]), pitch);
        assert_eq!(found.len(), 1);
        let progress = ProgressReporter::new(None, String::new());
        let paths = solve(&found[0], &pads, &rules, spec, &progress).unwrap();
        assert_eq!(paths.len(), pads.len());
        for (i, path) in paths.iter().enumerate() {
            assert!(pads[i].land().point_sdf(path[0].0, path[0].1) <= 0.);
            let (x, y) = path[3];
            assert!(pads.iter().all(|p| p.land().point_sdf(x, y) >= 5.));
            assert!(paths[..i]
                .iter()
                .all(|q| (x - q[3].0).hypot(y - q[3].1) >= pitch));
        }
    }
}
