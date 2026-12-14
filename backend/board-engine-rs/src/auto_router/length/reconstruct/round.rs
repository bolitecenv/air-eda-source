//! Tangent fillets on existing tuned chains. Sample only for clearance.
//! Each tangent-to-tangent bend is stored as one signed circular arc.
use super::*;
const MIN_RADIUS: f64 = 0.38;
const MAX_RADIUS: f64 = 4.0;
fn unit(d: P) -> P {
    step((0., 0.), d, 1. / norm(d))
}

fn sample(path: &[P], radii: &[f64], depth: f64) -> (Vec<P>, Vec<usize>) {
    // Translate the entire leg between two like turns outwards. Intersect
    // the offset lines so the straight runs keep their original headings.
    let dirs: Vec<_> = path.windows(2).map(|w| unit(sub(w[1], w[0]))).collect();
    let mut offsets = vec![0.; dirs.len()];
    for i in 1..dirs.len() - 1 {
        let left = cross(dirs[i - 1], dirs[i]);
        let right = cross(dirs[i], dirs[i + 1]);
        if left * right > 1e-5 {
            offsets[i] = -left.signum() * depth * radii[i].min(radii[i + 1]);
        }
    }
    let mut shifted = path.to_vec();
    for i in 1..path.len() - 1 {
        let u = dirs[i - 1];
        let v = dirs[i];
        let det = cross(u, v);
        if det.abs() > 1e-5 {
            shifted[i] = step(step(path[i], v, offsets[i - 1] / det), u, -offsets[i] / det);
        }
    }
    let mut out = vec![path[0]];
    let mut owner = vec![0];
    for i in 1..path.len() - 1 {
        let p = shifted[i];
        let a = sub(p, shifted[i - 1]);
        let b = sub(shifted[i + 1], p);
        let u = unit(a);
        let v = unit(b);
        let angle = cross(u, v).atan2(dot(u, v));
        let tangent = (angle.abs() * 0.5).tan();
        if radii[i] == 0. || tangent < 0.03 {
            out.push(p);
            owner.push(i);
            continue;
        }
        // Reserve half of each adjoining leg for its other corner.
        let cut = (radii[i] * tangent).min(0.49 * norm(a).min(norm(b)));
        let start = step(p, u, -cut);
        let end = step(p, v, cut);
        let center = step(start, (-u.1, u.0), angle.signum() * cut / tangent);
        let count = (angle.abs().to_degrees() / 12.).ceil().max(2.) as usize;
        out.push(start);
        let mut arc = arc_pts(center, start, end, count);
        *arc.last_mut().unwrap() = end;
        out.extend(arc);
        owner.resize(out.len(), i);
    }
    out.push(*path.last().unwrap());
    owner.push(path.len() - 1);
    (out, owner)
}
// Each run of points owned by one corner lies on its circle.
pub(super) fn compact(points: &[P], owner: &[usize]) -> Vec<(P, P, f64)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < points.len() {
        let mut j = i + 1;
        let mut bulge = 0.;
        if owner[i] == owner[j] {
            while j + 1 < points.len() && owner[j + 1] == owner[i] {
                j += 1;
            }
            let u = sub(points[i + 1], points[i]);
            let v = sub(points[j], points[i]);
            bulge =
                (0.5 * cross(u, v).atan2(dot(u, v)) * (j - i) as f64 / (j - i - 1) as f64).tan();
        }
        out.push((points[i], points[j], bulge));
        i = j;
    }
    out
}
fn exact((pts, owner): &(Vec<P>, Vec<usize>)) -> f64 {
    compact(pts, owner)
        .into_iter()
        .map(|(a, b, k)| {
            let h = 2. * k.atan();
            norm(sub(b, a)) * if k == 0. { 1. } else { h / h.sin() }
        })
        .sum()
}
fn fit(path: &[P], radii: &[f64]) -> Option<(Vec<P>, Vec<usize>)> {
    let length = polyline_len(path);
    let mut lo = 0.;
    let mut hi = 1.5;
    if exact(&sample(path, radii, hi)) < length {
        return None;
    }
    for _ in 0..38 {
        let mid = (hi + lo) * 0.5;
        if exact(&sample(path, radii, mid)) < length {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(sample(path, radii, hi))
}
pub(super) fn fillet(
    path: &[P],
    spacing: f64,
    clear: impl Fn(P, P) -> bool,
) -> (Vec<P>, Vec<usize>) {
    if path.windows(2).any(|w| norm(sub(w[1], w[0])) < 1e-5) {
        return (path.to_vec(), (0..path.len()).collect());
    }
    let mut radii = vec![0.; path.len()];
    for (i, w) in path.windows(3).enumerate() {
        let a = sub(w[1], w[0]);
        let b = sub(w[2], w[1]);
        let cosine = dot(unit(a), unit(b));
        if !(-0.001..0.94).contains(&cosine) {
            continue;
        }
        let tangent = ((1. - cosine) / (1. + cosine)).sqrt();
        // Retain more than 1 mm of straight run on longer legs to avoid
        // introducing short reversals between the two tangent points.
        let budget = |d: f64| {
            if d > 10.000001 {
                (d - 10.000001) * 0.49
            } else {
                d * 0.49
            }
        };
        let r = (budget(norm(a)).min(budget(norm(b))) / tangent).min(MAX_RADIUS);
        if r >= MIN_RADIUS {
            radii[i + 1] = r;
        }
    }
    for _ in 0..14 {
        if radii.iter().all(|&r| r == 0.) {
            break;
        }
        let Some((pts, owner)) = fit(path, &radii) else {
            break;
        };
        // Check nonlocal copper, including opposite legs of a U-turn.
        let mut along = vec![0.];
        for w in pts.windows(2) {
            along.push(along.last().unwrap() + norm(sub(w[1], w[0])));
        }
        let mut blocked = BTreeSet::new();
        let mut reject = |i: usize| {
            blocked.insert(owner[i]);
            blocked.insert(owner[i + 1]);
        };
        for (i, w) in pts.windows(2).enumerate() {
            let (a, b) = (w[0], w[1]);
            if a == path[owner[i]] && b == path[owner[i + 1]] {
                continue;
            }
            if !clear(a, b) || dot(sub(b, a), sub(path[owner[i + 1]], path[owner[i]])) < -1e-8 {
                reject(i);
                continue;
            }
            for (j, z) in pts.windows(2).enumerate() {
                // A hairpin can already expose a gap across its inside edge
                // even when both chords are close along the centerline.
                if i.abs_diff(j) < 2
                    || (along[i.max(j)] - along[i.min(j) + 1] < spacing * 1.45
                        && dot(unit(sub(b, a)), unit(sub(z[1], z[0]))) > -0.49)
                {
                    continue;
                }
                if !(Obstacle { a, b, r: spacing }).clear(z[0], z[1]) {
                    reject(i);
                    reject(j);
                    break;
                }
            }
        }
        if blocked.is_empty() {
            return (pts, owner);
        }
        let mut changed = false;
        for i in blocked {
            if radii[i] == 0. {
                continue;
            }
            radii[i] *= 0.62;
            if radii[i] < MIN_RADIUS {
                radii[i] = 0.;
            }
            changed = true;
        }
        if !changed {
            break;
        }
    }
    (path.to_vec(), (0..path.len()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_retains_native_length_in_both_directions() {
        let mut path = [
            (0., 0.),
            (10., 0.),
            (10., 12.),
            (16., 12.),
            (16., 0.),
            (26., 0.),
        ];
        for _ in 0..2 {
            let result = fillet(&path, 1.6, |_, _| true);
            let pts = &result.0;
            assert!(pts.len() > 30);
            assert_eq!(pts.first(), path.first());
            assert_eq!(pts.last(), path.last());
            assert!((exact(&result) - polyline_len(&path)).abs() < 1e-7);
            for w in pts.windows(3) {
                assert!(
                    dot(unit(sub(w[1], w[0])), unit(sub(w[2], w[1])))
                        >= 12.01_f64.to_radians().cos()
                );
            }
            path.reverse();
        }
    }

    #[test]
    fn narrow_hairpin_keeps_clearance_across_the_inside_edge() {
        let path = [
            (0., 0.),
            (6., 0.),
            (6., 8.),
            (7.6, 8.),
            (7.6, 0.),
            (13.6, 0.),
        ];
        let result = fillet(&path, 1.6, |_, _| true);
        let pts = &result.0;
        assert!((polyline_len(&path) - polyline_len(&pts)).abs() < 1e-6);
        for w in pts.windows(2) {
            for z in pts.windows(2) {
                if dot(unit(sub(w[1], w[0])), unit(sub(z[1], z[0]))) < -0.5 {
                    assert!(distance(w[0], w[1], z[0], z[1]) >= 1.6 - 1e-7);
                }
            }
        }
    }

    #[test]
    fn obstructed_wave_keeps_original_copper() {
        let path = [
            (0., 0.),
            (10., 0.),
            (10., 12.),
            (16., 12.),
            (16., 0.),
            (26., 0.),
        ];
        assert_eq!(fillet(&path, 1., |_, _| false).0, path);
    }
}
