use crate::{BoardTrace, Project};
use std::borrow::Cow;

impl BoardTrace {
    pub(crate) fn straight(b: &f64) -> bool {
        *b == 0.
    }
    pub fn sweep(&self) -> f64 {
        4. * self.bulge.atan()
    }
    pub fn arc_center(&self) -> Option<[f64; 2]> {
        if self.bulge == 0. {
            return None;
        }
        let k = (1. / self.bulge - self.bulge) * 0.25;
        Some([
            (self.x1 + self.x2) * 0.5 - k * (self.y2 - self.y1),
            (self.y1 + self.y2) * 0.5 + k * (self.x2 - self.x1),
        ])
    }
    pub fn length(&self) -> f64 {
        let chord = (self.x2 - self.x1).hypot(self.y2 - self.y1);
        let a = self.sweep() * 0.5;
        if a == 0. {
            chord
        } else {
            chord * a / a.sin()
        }
    }
    /// Disposable geometry for linear kernels. Keep the original endpoints exact.
    pub fn chords(&self) -> Vec<Self> {
        let Some([cx, cy]) = self.arc_center() else {
            return vec![self.clone()];
        };
        let theta = self.sweep();
        let r = (self.x1 - cx).hypot(self.y1 - cy);
        // At most 9 degrees per chord and 0.0005 mm sagitta on normal board arcs.
        let step = (8. * 0.005 / r).sqrt().min(9_f64.to_radians());
        let n = (theta.abs() / step).ceil().clamp(2., 4096.) as usize;
        let mut a = (self.x1, self.y1);
        (1..=n)
            .map(|i| {
                let (s, c) = (theta * i as f64 / n as f64).sin_cos();
                let b = if i == n {
                    (self.x2, self.y2)
                } else {
                    (
                        cx + c * (self.x1 - cx) - s * (self.y1 - cy),
                        cy + s * (self.x1 - cx) + c * (self.y1 - cy),
                    )
                };
                let t = Self {
                    id: format!("{}:arc:{i}", self.id),
                    bulge: 0.,
                    x1: a.0,
                    y1: a.1,
                    x2: b.0,
                    y2: b.1,
                    ..self.clone()
                };
                a = b;
                t
            })
            .collect()
    }
}
impl Project {
    pub fn linear_copper(&self) -> Cow<'_, Self> {
        if self.board.traces.iter().all(|t| t.bulge == 0.) {
            return Cow::Borrowed(self);
        }
        let mut p = self.clone();
        p.board.traces = self
            .board
            .traces
            .iter()
            .flat_map(BoardTrace::chords)
            .collect();
        Cow::Owned(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_arc_roundtrip_and_legacy_line() {
        let line = serde_json::json!({"id":"a","layer":"front_copper","width":1.,"x1":0.,"y1":0.,"x2":10.,"y2":0.});
        let mut t: BoardTrace = serde_json::from_value(line.clone()).unwrap();
        assert_eq!(serde_json::to_value(&t).unwrap(), line);
        assert_eq!(t.length(), 10.);
        for sign in [-1., 1.] {
            t.bulge = sign;
            let arc: BoardTrace =
                serde_json::from_value(serde_json::to_value(&t).unwrap()).unwrap();
            assert_eq!(arc.arc_center(), Some([5., 0.]));
            assert!((arc.length() - 5. * std::f64::consts::PI).abs() < 1e-9);
            let parts = arc.chords();
            assert!(parts.iter().all(|p| p.bulge == 0. && p.y1 * sign <= 1e-9));
            assert!(parts
                .windows(2)
                .all(|w| (w[0].x2, w[0].y2) == (w[1].x1, w[1].y1)));
            assert_eq!(parts.last().unwrap().x2, 10.);
        }
    }
}
