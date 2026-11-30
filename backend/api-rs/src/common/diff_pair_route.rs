//! Pure centreline-to-pair offset geometry. Units are board canvas units.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
#[derive(Debug, Clone, PartialEq)]
pub struct DiffPairPolylines {
    pub plus: Vec<Point>,
    pub minus: Vec<Point>,
}

pub fn offset_pair(
    center: &[Point],
    edge_spacing: f64,
    trace_width: f64,
) -> Result<DiffPairPolylines, &'static str> {
    if center.len() < 2 {
        return Err("centerline needs at least two points");
    }
    if !edge_spacing.is_finite()
        || !trace_width.is_finite()
        || edge_spacing < 0.0
        || trace_width < 0.0
    {
        return Err("spacing and width must be finite and non-negative");
    }
    if center.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return Err("points must be finite");
    }
    let half = (edge_spacing + trace_width) / 2.0;
    let mut normals = Vec::new();
    for pair in center.windows(2) {
        let dx = pair[1].x - pair[0].x;
        let dy = pair[1].y - pair[0].y;
        let l = dx.hypot(dy);
        if l <= 1e-9 {
            return Err("consecutive points must differ");
        }
        normals.push((-dy / l, dx / l));
    }
    let build = |sign: f64| -> Result<Vec<Point>, &'static str> {
        let mut out = Vec::with_capacity(center.len());
        out.push(Point {
            x: center[0].x + sign * half * normals[0].0,
            y: center[0].y + sign * half * normals[0].1,
        });
        for i in 1..center.len() - 1 {
            let a = Point {
                x: center[i - 1].x + sign * half * normals[i - 1].0,
                y: center[i - 1].y + sign * half * normals[i - 1].1,
            };
            let b = Point {
                x: center[i].x + sign * half * normals[i - 1].0,
                y: center[i].y + sign * half * normals[i - 1].1,
            };
            let c = Point {
                x: center[i].x + sign * half * normals[i].0,
                y: center[i].y + sign * half * normals[i].1,
            };
            let d = Point {
                x: center[i + 1].x + sign * half * normals[i].0,
                y: center[i + 1].y + sign * half * normals[i].1,
            };
            let r = (b.x - a.x, b.y - a.y);
            let s = (d.x - c.x, d.y - c.y);
            let cross = r.0 * s.1 - r.1 * s.0;
            if cross.abs() < 1e-9 {
                // Preserve a same-direction collinear waypoint so callers can
                // attach branches to its resulting split trace. Antiparallel
                // segments are a true 180-degree reversal and stay invalid.
                if r.0 * s.0 + r.1 * s.1 <= 0.0 {
                    return Err("parallel or 180 degree corner");
                }
                out.push(b);
                continue;
            }
            let t = ((c.x - a.x) * s.1 - (c.y - a.y) * s.0) / cross;
            out.push(Point {
                x: a.x + t * r.0,
                y: a.y + t * r.1,
            });
        }
        let n = *normals.last().unwrap();
        let e = *center.last().unwrap();
        out.push(Point {
            x: e.x + sign * half * n.0,
            y: e.y + sign * half * n.1,
        });
        Ok(out)
    };
    Ok(DiffPairPolylines {
        plus: build(1.0)?,
        minus: build(-1.0)?,
    })
}

