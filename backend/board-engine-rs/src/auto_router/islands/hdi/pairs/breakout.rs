//! Escape an elongated contact along its major axis. Choose the end
//! further inside the board and leave room for a land beyond the contact.
use super::*;
pub(super) fn landing(pad: &BoardPad, outline: &[[f64; 2]]) -> Option<P> {
    let (x, y) = (pad.cx, pad.cy);
    let long = pad.w.max(pad.h);
    if long <= 8. {
        return (pad.land().point_sdf(x, y) <= -1.25 + 1e-6).then_some((x, y));
    }
    if long < 3. * pad.w.min(pad.h) || pad.angle.rem_euclid(90.) > 1e-6 {
        return None;
    }
    let horizontal = (pad.w > pad.h) != (pad.angle.rem_euclid(180.) > 45.);
    let reach = long / 2. + 5.;
    let (dx, dy) = if horizontal { (reach, 0.) } else { (0., reach) };
    let depth = |(a, b): P| point_polygon_boundary_distance(a, b, outline);
    [(x + dx, y + dy), (x - dx, y - dy)]
        .into_iter()
        .filter(|&(a, b)| point_in_polygon(a, b, outline) && pad.land().point_sdf(a, b) > 3.)
        .max_by(|a, b| depth(*a).total_cmp(&depth(*b)))
}

fn add(a: P, b: P, k: f64) -> P {
    (a.0 + b.0 * k, a.1 + b.1 * k)
}
fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn length(a: P) -> f64 {
    a.0.hypot(a.1)
}
fn direction(a: P) -> P {
    let d = length(a);
    (a.0 / d, a.1 / d)
}
fn normal(a: P) -> P {
    (-a.1, a.0)
}
fn cross(a: P, b: P) -> f64 {
    a.0 * b.1 - a.1 * b.0
}
fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn total(v: &[P]) -> f64 {
    v.windows(2).map(|w| length(sub(w[1], w[0]))).sum()
}

// The two package grids can be rotated relative to one another. Fix the
// handedness at both ends, then intersect 45-degree rays between the leads.
pub(super) fn spines(lands: [[P; 2]; 2]) -> Vec<Vec<P>> {
    let [a, b] = lands.map(|[x, y]| add(x, sub(y, x), 0.5));
    let [u, v] = lands.map(|[x, y]| normal(direction(sub(y, x))));
    let mut result = vec![];
    let rays = [
        (1., 0.),
        (1., 1.),
        (0., 1.),
        (-1., 1.),
        (-1., 0.),
        (-1., -1.),
        (0., -1.),
        (1., -1.),
    ]
    .map(direction);
    if [u, v]
        .iter()
        .any(|&q| !rays.iter().any(|&r| dot(q, r) > 1. - 1e-9))
    {
        return result;
    }
    for sign in [-1., 1.] {
        let (f, g) = ((sign * u.0, sign * u.1), (sign * v.0, sign * v.1));
        for l in [10., 19., 26., 36.] {
            for r in [10., 19., 26., 36.] {
                let (x, y) = (add(a, f, l), add(b, g, -r));
                let delta = sub(y, x);
                // Approach a transverse row from either side with a
                // 45-degree chamfer before and after the trunk.
                for h in rays {
                    if dot(g, h).abs() > 0.01 || (dot(f, h).abs() > 0.01 && dot(f, h) < 0.99) {
                        continue;
                    }
                    let i = if dot(f, h) > 0.99 {
                        direction(sub(h, g))
                    } else {
                        direction(add(f, h, 1.))
                    };
                    let j = direction(add(g, h, 1.));
                    let den = cross(h, j);
                    for step in [5., 10., 20., 40., 80.] {
                        let d = sub(delta, (step * i.0, step * i.1));
                        let (s, t) = (cross(d, j) / den, cross(h, d) / den);
                        if s >= 4. && t >= 4. && dot(i, h) > 0.7 && dot(j, h) > 0.7 {
                            result.push(vec![a, x, add(x, i, step), add(y, j, -t), y, b]);
                        }
                    }
                }
                for i in rays {
                    if dot(i, f) < 0.7 {
                        continue;
                    }
                    for j in rays {
                        let den = cross(i, j);
                        if dot(i, j) < 0.7 || dot(j, g) < 0.7 || den.abs() < 0.1 {
                            continue;
                        }
                        let (s, t) = (cross(delta, j) / den, cross(i, delta) / den);
                        if s < 3. || t < 3. {
                            continue;
                        }
                        let mut path = vec![a];
                        if dot(f, i) < 0.99 {
                            path.push(x);
                        }
                        path.push(add(x, i, s));
                        if dot(j, g) < 0.99 {
                            path.push(y);
                        }
                        path.push(b);
                        result.push(path);
                    }
                }
                let h = direction(delta);
                if length(delta) > 3.
                    && dot(h, f) > 0.7
                    && dot(h, g) > 0.7
                    && rays.iter().any(|&i| dot(i, h) > 1. - 1e-9)
                {
                    let mut path = vec![a];
                    if dot(f, h) < 0.99 {
                        path.push(x);
                    }
                    if dot(g, h) < 0.99 {
                        path.push(y);
                    }
                    path.push(b);
                    result.push(path);
                }
            }
        }
    }
    result.sort_by(|a, b| total(a).total_cmp(&total(b)).then(a.len().cmp(&b.len())));
    result.dedup();
    result
}

// Compensate turn skew with one outward 45-degree jog on the longest
// straight. The caller still checks inter-lane spacing and all copper.
pub(super) fn balance(lines: &mut [Vec<P>; 2], limit: f64, swapped: bool) -> Option<()> {
    let [a, b] = lines.each_ref().map(|v| total(v));
    let diff = (a - b).abs();
    if diff <= limit {
        return Some(());
    }
    let line = &mut lines[usize::from(b < a)];
    let (i, w) = line
        .windows(2)
        .enumerate()
        .max_by(|(_, a), (_, b)| length(sub(a[1], a[0])).total_cmp(&length(sub(b[1], b[0]))))?;
    let delta = sub(w[1], w[0]);
    let height = diff / (2. * (2f64.sqrt() - 1.));
    let run = (length(delta) - 2. * height - 5.) / 2.;
    if run < 5. || height > 8. {
        return None;
    }
    let u = direction(delta);
    let n = normal(u);
    let side = if (a < b) != swapped { 1. } else { -1. };
    let x = add(w[0], u, run);
    let y = add(add(x, u, height), n, side * height);
    let z = add(y, u, 5.);
    let end = add(w[1], u, -run);
    line.splice(i + 1..i + 1, [x, y, z, end]);
    Some(())
}

// Bypass a blocked trunk as one pair. The two parallel chamfers at
// each end have opposite turns, so the lane offsets add no net skew.
pub(super) fn detours(lands: [[P; 2]; 2]) -> Vec<Vec<P>> {
    let mut out = vec![];
    for path in spines(lands).into_iter().take(12) {
        let Some((i, w)) = path
            .windows(2)
            .enumerate()
            .max_by(|(_, a), (_, b)| length(sub(a[1], a[0])).total_cmp(&length(sub(b[1], b[0]))))
        else {
            continue;
        };
        let delta = sub(w[1], w[0]);
        let u = direction(delta);
        let n = normal(u);
        for shift in [8., -8., 12., -12., 20., -20., 32., -32.] {
            let run = f64::abs(shift);
            let lead = if i == 0 || i + 2 == path.len() {
                19.
            } else {
                6.
            };
            if length(delta) < 2. * (lead + run) + 12. {
                continue;
            }
            let a = add(w[0], u, lead);
            let b = add(w[1], u, -lead);
            let mut line = path.clone();
            line.splice(
                i + 1..i + 1,
                [
                    a,
                    add(add(a, u, run), n, shift),
                    add(add(b, u, -run), n, shift),
                    b,
                ],
            );
            out.push(line);
        }
    }
    out.sort_by(|a, b| total(a).total_cmp(&total(b)));
    out
}
