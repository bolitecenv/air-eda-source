//! Dense LU with partial pivoting, real and complex. Circuits here have tens
//! of unknowns, where a dense factorisation is simple and fast enough.

/// Solve `a x = b` in place (`a` is n x n, row-major). Returns false when the
/// matrix is singular.
pub fn solve_real(a: &mut [f64], b: &mut [f64], n: usize) -> bool {
    for k in 0..n {
        let mut pivot = k;
        let mut best = a[k * n + k].abs();
        for r in k + 1..n {
            let v = a[r * n + k].abs();
            if v > best {
                best = v;
                pivot = r;
            }
        }
        if best < 1e-300 || !best.is_finite() {
            return false;
        }
        if pivot != k {
            for c in 0..n {
                a.swap(k * n + c, pivot * n + c);
            }
            b.swap(k, pivot);
        }
        let d = a[k * n + k];
        for r in k + 1..n {
            let f = a[r * n + k] / d;
            if f == 0.0 {
                continue;
            }
            a[r * n + k] = 0.0;
            for c in k + 1..n {
                a[r * n + c] -= f * a[k * n + c];
            }
            b[r] -= f * b[k];
        }
    }
    for k in (0..n).rev() {
        let mut s = b[k];
        for c in k + 1..n {
            s -= a[k * n + c] * b[c];
        }
        b[k] = s / a[k * n + k];
    }
    b.iter().all(|v| v.is_finite())
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C64 {
    pub re: f64,
    pub im: f64,
}

impl C64 {
    pub fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }
    fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }
    fn mul(self, o: Self) -> Self {
        Self::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
    fn div(self, o: Self) -> Self {
        let d = o.re * o.re + o.im * o.im;
        Self::new(
            (self.re * o.re + self.im * o.im) / d,
            (self.im * o.re - self.re * o.im) / d,
        )
    }
    fn sub(self, o: Self) -> Self {
        Self::new(self.re - o.re, self.im - o.im)
    }
}

pub fn solve_complex(a: &mut [C64], b: &mut [C64], n: usize) -> bool {
    for k in 0..n {
        let mut pivot = k;
        let mut best = a[k * n + k].abs();
        for r in k + 1..n {
            let v = a[r * n + k].abs();
            if v > best {
                best = v;
                pivot = r;
            }
        }
        if best < 1e-300 || !best.is_finite() {
            return false;
        }
        if pivot != k {
            for c in 0..n {
                a.swap(k * n + c, pivot * n + c);
            }
            b.swap(k, pivot);
        }
        let d = a[k * n + k];
        for r in k + 1..n {
            let f = a[r * n + k].div(d);
            if f.re == 0.0 && f.im == 0.0 {
                continue;
            }
            a[r * n + k] = C64::default();
            for c in k + 1..n {
                a[r * n + c] = a[r * n + c].sub(f.mul(a[k * n + c]));
            }
            b[r] = b[r].sub(f.mul(b[k]));
        }
    }
    for k in (0..n).rev() {
        let mut s = b[k];
        for c in k + 1..n {
            s = s.sub(a[k * n + c].mul(b[c]));
        }
        b[k] = s.div(a[k * n + k]);
    }
    b.iter().all(|v| v.re.is_finite() && v.im.is_finite())
}
