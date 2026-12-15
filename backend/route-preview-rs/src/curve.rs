//! Single-net interactive curves. Both preview and commit use these same checks.
use crate::{outline_clear_segment, Scene, Segment};
use core_rs::BoardTrace;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Curve {
    Arc {
        sweep_deg: f64,
    },
    /// Longitudinal and transverse offsets in units of the snapped chord.
    Bezier {
        handles: [[f64; 2]; 2],
    },
    Rounded {
        radius_mm: f64,
    },
}

type Point = (f64, f64);
fn segment(a: Point, b: Point, bulge: f64) -> Segment {
    Segment {
        x1: a.0,
        y1: a.1,
        x2: b.0,
        y2: b.1,
        bulge,
    }
}

fn clear(scene: &Scene, width: f64, s: &Segment) -> bool {
    let trace = BoardTrace {
        x1: s.x1,
        y1: s.y1,
        x2: s.x2,
        y2: s.y2,
        bulge: s.bulge,
        width,
        id: String::new(),
        layer: String::new(),
        net_name: None,
    };
    let sweep = trace.sweep().abs();
    let r = trace.length() / sweep;
    if !r.is_finite() || r <= width / 2. {
        return false;
    }
    // Cover the space between the checking chords and the true copper arc.
    let chords = trace.chords();
    let margin = 2. * r * (sweep / (4. * chords.len() as f64)).sin().powi(2);
    let sag = (s.x2 - s.x1).hypot(s.y2 - s.y1) * s.bulge.abs() / 2.;
    let nearby: Vec<_> = scene
        .keepouts
        .iter()
        .filter(|(shape, gap)| {
            let (l, t, h, b) = shape.bounds();
            let d = gap + sag + margin;
            l <= s.x1.max(s.x2) + d
                && h >= s.x1.min(s.x2) - d
                && t <= s.y1.max(s.y2) + d
                && b >= s.y1.min(s.y2) - d
        })
        .collect();
    chords.iter().all(|c| {
        let a = (c.x1, c.y1);
        let b = (c.x2, c.y2);
        outline_clear_segment(scene.outline.as_deref(), scene.edge + margin, a, b)
            && nearby
                .iter()
                .all(|(shape, gap)| shape.distance_to_segment(a, b) >= gap + margin - 1e-6)
    })
}

pub fn arc(scene: &Scene, width: f64, a: Point, b: Point, sweep_deg: f64) -> Option<Vec<Segment>> {
    if !(1.0..=180.).contains(&sweep_deg.abs()) || (a.0 - b.0).hypot(a.1 - b.1) < 1e-6 {
        return None;
    }
    let s = segment(a, b, (sweep_deg.to_radians() / 4.).tan());
    clear(scene, width, &s).then(|| vec![s])
}

/// Route from the actual snapped endpoints. Both handles are in the
/// chord frame so a pad snap cannot leave a gap or detach a handle.
/// Ordered longitudinal coordinates prevent loops and cusps.
pub fn bezier(
    scene: &Scene,
    width: f64,
    a: Point,
    b: Point,
    handles: [[f64; 2]; 2],
) -> Option<Vec<Segment>> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    if !width.is_finite()
        || width <= 0.
        || dx.hypot(dy) < 1e-6
        || handles[0][0] > handles[1][0]
        || handles
            .iter()
            .any(|[x, y]| !(0.05..=0.95).contains(x) || !(-1.5..=1.5).contains(y))
    {
        return None;
    }
    let control = |[x, y]: [f64; 2]| (a.0 + x * dx - y * dy, a.1 + x * dy + y * dx);
    let template = BoardTrace {
        id: String::new(),
        layer: String::new(),
        net_name: None,
        width,
        x1: a.0,
        y1: a.1,
        x2: b.0,
        y2: b.1,
        bulge: 0.,
    };
    let arcs = crate::bezier::cubic(&template, [a, control(handles[0]), control(handles[1]), b])?;
    let mut path = Vec::with_capacity(arcs.len());
    for t in arcs {
        let from = (t.x1, t.y1);
        let to = (t.x2, t.y2);
        let s = segment(from, to, t.bulge);
        let legal = if s.bulge == 0. {
            scene.segment_is_clear(from, to) && scene.segment_clears_outline(from, to)
        } else {
            clear(scene, width, &s)
        };
        if !legal {
            return None;
        }
        path.push(s);
    }
    Some(path)
}

/// Keep at least half of each original leg for its other corner. If no
/// legal tangent fillet fits, retain the already checked straight segments.
pub fn finish(
    scene: &Scene,
    width: f64,
    curve: Option<Curve>,
    path: Vec<Segment>,
) -> Option<Vec<Segment>> {
    let Some(Curve::Rounded { radius_mm }) = curve else {
        return Some(path);
    };
    if !radius_mm.is_finite() || radius_mm <= 0. {
        return None;
    }
    let mut out = Vec::new();
    let mut start = (path.first()?.x1, path.first()?.y1);
    for (i, s) in path.iter().enumerate() {
        let p = (s.x2, s.y2);
        let mut fillet = None;
        if let Some(next) = path.get(i + 1) {
            let (x, y) = (p.0 - s.x1, p.1 - s.y1);
            let (u, v) = (next.x2 - p.0, next.y2 - p.1);
            let (l, m) = (x.hypot(y), u.hypot(v));
            let turn = (x * v - y * u).atan2(x * u + y * v);
            if l > 1e-6 && m > 1e-6 && (1e-5..std::f64::consts::PI - 1e-5).contains(&turn.abs()) {
                let k = (turn / 2.).tan().abs();
                let mut trim = (radius_mm * 10. * k).min(0.49 * l.min(m));
                for _ in 0..6 {
                    if trim <= k * width / 2. {
                        break;
                    }
                    let a = (p.0 - x * trim / l, p.1 - y * trim / l);
                    let b = (p.0 + u * trim / m, p.1 + v * trim / m);
                    let arc = segment(a, b, (turn / 4.).tan());
                    if clear(scene, width, &arc) {
                        fillet = Some((a, b, arc));
                        break;
                    }
                    trim *= 0.65;
                }
            }
        }
        if let Some((a, b, arc)) = fillet {
            out.push(segment(start, a, 0.));
            out.push(arc);
            start = b;
        } else {
            out.push(segment(start, p, 0.));
            start = p;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CopperShape;

    fn scene() -> Scene {
        Scene {
            keepouts: vec![],
            outline: None,
            edge: 0.5,
            own_copper: vec![],
        }
    }

    #[test]
    fn bezier_checks_the_curve_and_rejects_crossed_handles() {
        let mut s = scene();
        let handles = [[0.3, 0.4], [0.7, -0.4]];
        let draw = |scene: &Scene, h| bezier(scene, 0.8, (0., 0.), (40., 0.), h);
        let path = draw(&s, handles).unwrap();
        assert!(path.iter().any(|t| t.bulge > 0.) && path.iter().any(|t| t.bulge < 0.));
        assert_eq!((path[0].x1, path.last().unwrap().x2), (0., 40.));
        assert!(draw(&s, [handles[1], handles[0]]).is_none());
        assert!(draw(&s, [[0.3, f64::NAN], handles[1]]).is_none());
        s.keepouts.push((
            CopperShape::Capsule {
                a: (9.625, 4.5),
                b: (9.625, 4.5),
                r: 0.8,
            },
            0.5,
        ));
        assert!(draw(&s, handles).is_none());
        assert!(draw(&s, [[0.3, 0.], [0.7, 0.]]).is_some());
    }

    #[test]
    fn sweep_checks_actual_arc_in_both_directions() {
        let mut s = scene();
        let a = (0., 0.);
        let b = (20., 0.);
        s.keepouts.push((
            CopperShape::Capsule {
                a: (10., -10.),
                b: (10., -10.),
                r: 1.,
            },
            1.,
        ));
        assert!(arc(&s, 1., a, b, 180.).is_none());
        let reverse = arc(&s, 1., a, b, -180.).unwrap();
        assert!((reverse[0].bulge + 1.).abs() < 1e-12);
        s.outline = Some(vec![[-2., -12.], [22., -12.], [22., 5.], [-2., 5.]]);
        assert!(arc(&s, 1., a, b, -180.).is_none());
        assert!(arc(&s, 1., a, b, 0.).is_none());
        assert!(arc(&s, 1., a, b, 181.).is_none());
        assert!(arc(&s, 1., a, a, 45.).is_none());
        assert!(arc(&s, 2., a, (1., 0.), 180.).is_none());
    }

    #[test]
    fn fillets_are_tangent_continuous_and_shrink_around_copper() {
        let mut s = scene();
        let path = vec![
            segment((0., 0.), (20., 0.), 0.),
            segment((20., 0.), (20., 20.), 0.),
            segment((20., 20.), (40., 20.), 0.),
        ];
        let round = |scene: &Scene| {
            finish(
                scene,
                1.,
                Some(Curve::Rounded { radius_mm: 0.5 }),
                path.clone(),
            )
            .unwrap()
        };
        let v = round(&s);
        assert_eq!(v.len(), 5);
        assert_eq!((v[0].x1, v[0].y1, v[4].x2, v[4].y2), (0., 0., 40., 20.));
        assert!((v[1].x1 - 15.).abs() < 1e-8 && (v[1].y2 - 5.).abs() < 1e-8);
        assert!(v[1].bulge > 0. && v[3].bulge == -v[1].bulge);
        assert!(v
            .windows(2)
            .all(|p| (p[0].x2, p[0].y2) == (p[1].x1, p[1].y1)));
        s.keepouts.push((
            CopperShape::Rect {
                cx: 18.535,
                cy: 1.465,
                hw: 0.2,
                hh: 0.2,
            },
            0.6,
        ));
        let shorter = round(&s);
        assert!(shorter[1].x1 > v[1].x1 && shorter[1].bulge > 0.);
    }
}
