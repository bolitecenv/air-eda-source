//! Adaptive cubic Bézier to tangent circular arcs for interactive and tuned tracks.
use core_rs::BoardTrace;
type P = (f64, f64);
fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn step(a: P, v: P, d: f64) -> P {
    (a.0 + d * v.0, a.1 + d * v.1)
}
fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn cross(a: P, b: P) -> f64 {
    a.0 * b.1 - a.1 * b.0
}
fn norm(a: P) -> f64 {
    dot(a, a).sqrt()
}
fn ends(t: &BoardTrace) -> [P; 2] {
    [(t.x1, t.y1), (t.x2, t.y2)]
}
type Cubic = [P; 4];
fn unit(v: P) -> Option<P> {
    let l = norm(v);
    (l > 1e-9).then(|| step((0., 0.), v, 1. / l))
}
fn mid(a: P, b: P) -> P {
    step(a, sub(b, a), 0.5)
}
fn split([a, b, c, d]: Cubic) -> (Cubic, Cubic) {
    let e = mid(a, b);
    let f = mid(b, c);
    let g = mid(c, d);
    let h = mid(e, f);
    let i = mid(f, g);
    let m = mid(h, i);
    ([a, e, h, m], [m, i, g, d])
}
fn arc(t: &BoardTrace, a: P, b: P, tangent: P, at_end: bool) -> Option<BoardTrace> {
    let v = unit(sub(b, a))?;
    let half = cross(tangent, v).atan2(dot(tangent, v)) * if at_end { -1. } else { 1. };
    if half.abs() > 1.4 {
        return None;
    }
    Some(BoardTrace {
        x1: a.0,
        y1: a.1,
        x2: b.0,
        y2: b.1,
        bulge: if half.abs() < 1e-10 {
            0.
        } else {
            (half / 2.).tan()
        },
        ..t.clone()
    })
}
// Equal tangent distances at the join give two arcs with a common tangent.
// Subdivide the cubic with de Casteljau when the approximation strays.
fn encode(t: &BoardTrace, q: Cubic, depth: u8, out: &mut Vec<BoardTrace>) -> Option<()> {
    let [a, b, c, d] = q;
    let u = unit(sub(b, a))?;
    let v = unit(sub(d, c))?;
    let chord = sub(d, a);
    let l = norm(chord);
    if l < 1e-6 {
        return None;
    }
    let dir = unit(chord)?;
    if dot(dir, u) > 0.
        && dot(dir, v) > 0.
        && cross(dir, u).abs() < 1e-9
        && cross(dir, v).abs() < 1e-9
    {
        out.push(arc(t, a, d, dir, false)?);
        return Some(());
    }
    let (left, right) = split(q);
    if let Some([one, two]) = biarc(t, a, d, u, v) {
        let fit = |s: &BoardTrace, p: P| {
            let [x, y] = ends(s);
            if let Some([cx, cy]) = s.arc_center() {
                (norm(sub(p, (cx, cy))) - norm(sub(x, (cx, cy)))).abs() <= 0.025
            } else {
                crate::geometry::point_segment_distance(p.0, p.1, x.0, x.1, y.0, y.1) <= 0.025
            }
        };
        if fit(&one, split(left).0[3])
            && fit(&two, split(right).0[3])
            && (fit(&one, left[3]) || fit(&two, left[3]))
        {
            out.extend([one, two]);
            return Some(());
        }
    }
    if depth == 0 {
        return None;
    }
    encode(t, left, depth - 1, out)?;
    encode(t, right, depth - 1, out)
}

/// Output order follows the control polygon. Failure never returns a partial path.
pub fn cubic(t: &BoardTrace, controls: [(f64, f64); 4]) -> Option<Vec<BoardTrace>> {
    if controls
        .iter()
        .any(|(x, y)| !x.is_finite() || !y.is_finite())
    {
        return None;
    }
    let mut out = Vec::new();
    encode(t, controls, 6, &mut out)?;
    Some(out)
}

/// Two tangent arcs joining positions a,d with unit tangents u,v.
pub fn biarc(t: &BoardTrace, a: P, d: P, u: P, v: P) -> Option<[BoardTrace; 2]> {
    let chord = sub(d, a);
    let l = norm(chord);
    let proj = dot(chord, step(u, v, 1.));
    let den = proj + (proj * proj + 2. * (1. - dot(u, v)).max(0.) * l * l).sqrt();
    if den <= 1e-8 {
        return None;
    }
    let join = step(mid(a, d), sub(u, v), 0.5 * l * l / den);
    Some([arc(t, a, join, u, false)?, arc(t, join, d, v, true)?])
}
