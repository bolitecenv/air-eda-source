//! A rectilinear (tensor-product) Yee grid with non-uniform lines.
//!
//! Lines are in metres. Field arrays hold one value per node, indexed
//! `(i * ny + j) * nz + k`; an edge or face takes the index of its lowest node.
//! - `Ex(i,j,k)` sits at `(x_i+½, y_j, z_k)`, and `Ey`/`Ez` likewise.
//! - `Hx(i,j,k)` sits at `(x_i, y_j+½, z_k+½)`, and `Hy`/`Hz` likewise.

#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub lines: [Vec<f64>; 3],
}

impl Grid {
    pub fn new(x: Vec<f64>, y: Vec<f64>, z: Vec<f64>) -> Result<Self, String> {
        for (name, l) in ["x", "y", "z"].iter().zip([&x, &y, &z]) {
            if l.len() < 3 {
                return Err(format!("{name}: at least three grid lines are required"));
            }
            if l.windows(2).any(|w| !(w[1] > w[0]) || !w[1].is_finite()) {
                return Err(format!("{name}: grid lines must strictly increase"));
            }
        }
        Ok(Self { lines: [x, y, z] })
    }
    pub fn n(&self) -> [usize; 3] {
        [
            self.lines[0].len(),
            self.lines[1].len(),
            self.lines[2].len(),
        ]
    }
    pub fn len(&self) -> usize {
        let [a, b, c] = self.n();
        a * b * c
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn cells(&self) -> usize {
        let [a, b, c] = self.n();
        (a - 1) * (b - 1) * (c - 1)
    }
    pub fn strides(&self) -> [usize; 3] {
        let [_, ny, nz] = self.n();
        [ny * nz, nz, 1]
    }
    pub fn index(&self, i: usize, j: usize, k: usize) -> usize {
        let [_, ny, nz] = self.n();
        (i * ny + j) * nz + k
    }
    /// Primary spacing `l[i+1] - l[i]` (length n-1).
    pub fn primary(&self, axis: usize) -> Vec<f64> {
        self.lines[axis].windows(2).map(|w| w[1] - w[0]).collect()
    }
    /// Dual spacing at node i: the distance between the neighbouring
    /// half-cell centres (half a cell at the two ends). Length n.
    pub fn dual(&self, axis: usize) -> Vec<f64> {
        let l = &self.lines[axis];
        let n = l.len();
        (0..n)
            .map(|i| {
                let lo = if i == 0 { l[0] } else { (l[i - 1] + l[i]) / 2. };
                let hi = if i + 1 == n {
                    l[n - 1]
                } else {
                    (l[i] + l[i + 1]) / 2.
                };
                hi - lo
            })
            .collect()
    }
    /// Midpoints of the primary cells (length n-1).
    pub fn mids(&self, axis: usize) -> Vec<f64> {
        self.lines[axis]
            .windows(2)
            .map(|w| (w[0] + w[1]) / 2.)
            .collect()
    }
    pub fn min_step(&self) -> f64 {
        (0..3)
            .flat_map(|a| self.primary(a))
            .fold(f64::INFINITY, f64::min)
    }
    /// Index of the line nearest to `v`.
    pub fn nearest(&self, axis: usize, v: f64) -> usize {
        let l = &self.lines[axis];
        let mut best = 0;
        for (i, x) in l.iter().enumerate() {
            if (x - v).abs() < (l[best] - v).abs() {
                best = i;
            }
        }
        best
    }
}
