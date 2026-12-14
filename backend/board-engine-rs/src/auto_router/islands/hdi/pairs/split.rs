//! Local launch alternatives. A stagger moves one complete stack, never
//! individual barrels through the reference plane.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Launch {
    // One bit per end. Both traces rejoin the same offset spine.
    pub ends: u8,
    pub transverse: bool,
    pub shift: Option<(usize, usize, P)>,
}

pub(super) fn choices(pads: &[BoardPad], names: [&str; 2]) -> Vec<Launch> {
    let mut result = Vec::new();
    for transverse in [false, true] {
        for ends in [1, 2, 3] {
            result.push(Launch {
                ends,
                transverse,
                shift: None,
            });
        }
    }
    // Try both directions of the normal at either end. For an edge
    // contact the long-axis lead may only extend further inboard.
    let Some(ends) = terminals(pads, names) else {
        return Vec::new();
    };
    for (end, [pad, mate]) in ends.into_iter().enumerate() {
        let (x, y) = (mate.cx - pad.cx, mate.cy - pad.cy);
        if x.abs().min(y.abs()).min((x.abs() - y.abs()).abs()) > 1e-6 || x.hypot(y) < 1e-6 {
            continue;
        }
        for leg in 0..2 {
            for d in [5., -5., 8., -8.] {
                let shift = Some((end, leg, (-y * d / x.hypot(y), x * d / x.hypot(y))));
                for ends in [0, 1 << end, 1 << (1 - end)] {
                    result.push(Launch {
                        shift,
                        ends,
                        transverse: false,
                    });
                }
            }
        }
    }
    result
}

// Project the land on the tangent of the common trunk. Travel outwards
// first, then converge at 45 degrees. The open end is spliced into the
// original straight so there is no extra joint at the rendezvous.
pub(super) fn join(line: &mut Vec<P>, land: P, transverse: bool) -> Option<()> {
    let next = line.get(1)?;
    let (x, y) = (next.0 - line[0].0, next.1 - line[0].1);
    let d = x.hypot(y);
    if d < 1e-6 {
        return None;
    }
    let (u, v) = (x / d, y / d);
    let (a, b) = (land.0 - line[0].0, land.1 - line[0].1);
    let along = a * u + b * v;
    let side = b * u - a * v;
    if side.abs() < 1e-6 {
        return None;
    }
    let at = |s: f64, t: f64| {
        (
            land.0 + u * s - v * t * side.signum(),
            land.1 + v * s + u * t * side.signum(),
        )
    };
    let (lead, fan) = if transverse { (5., 2.5) } else { (0., 3.5) };
    let wide = lead + fan;
    let join = fan + 4. + wide + side.abs();
    if d - along - join < 3. - 1e-6 {
        return None;
    }
    let mut path = vec![land];
    if transverse {
        path.push(at(0., lead));
    }
    path.extend([at(fan, wide), at(fan + 4., wide), at(join, -side.abs())]);
    line.splice(..1, path);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_needs_room_before_the_next_bend() {
        for length in [0., 10.] {
            let original = vec![(0., 1.), (length, 1.), (length + 5., 6.)];
            let mut line = original.clone();
            assert!(join(&mut line, (0., 2.), false).is_none());
            assert_eq!(line, original);
        }
    }
    #[test]
    fn transverse_launch_returns_to_parallel_lanes_before_the_bend() {
        for sign in [-1., 1.] {
            let mut line = vec![(0., sign), (30., sign), (35., 5. + sign)];
            let land = (0., 2. * sign);
            join(&mut line, land, true).unwrap();
            assert_eq!(line[0], land);
            assert_eq!(line[1], (0., 7. * sign));
            assert_eq!(line[4].1, sign);
            assert_eq!(&line[5..], &[(30., sign), (35., 5. + sign)]);
        }
    }
}
