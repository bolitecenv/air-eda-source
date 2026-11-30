//! AIR-eda's bare-PCB radiation solver: FDTD on a non-uniform Yee grid with
//! zero-thickness PEC copper, layered dielectrics, plated holes as PEC
//! cylinders, a driven lumped port and optional matched load, CPML, and a near-to-far-field
//! transformation. Pure Rust (rayon for threads); no openEMS, CSXCAD or
//! Python.
// Index loops mirror the grid formulas; negated comparisons reject NaN.
#![allow(
    clippy::needless_range_loop,
    clippy::type_complexity,
    clippy::neg_cmp_op_on_partial_ord
)]
pub mod check;
pub mod geometry;
pub mod grid;
pub mod mesh;
pub mod model;
pub mod nf2ff;
pub mod solver;
pub mod study;
pub mod topology;

pub use grid::Grid;
pub use solver::{Gauss, Material, Outcome, Port, Progress, Setup};

/// Names the solver in results.
pub const ENGINE: &str = "AIR-eda FDTD 1";
/// Hash of the sources, embedded at build time.
pub const BUILD: &str = env!("EMC_FDTD_BUILD");

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C64 {
    pub re: f64,
    pub im: f64,
}

impl C64 {
    pub const fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }
    pub fn conj(self) -> Self {
        Self::new(self.re, -self.im)
    }
    pub fn norm_sqr(self) -> f64 {
        self.re * self.re + self.im * self.im
    }
    pub fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }
}

impl std::ops::Add for C64 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.re + o.re, self.im + o.im)
    }
}
impl std::ops::Sub for C64 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.re - o.re, self.im - o.im)
    }
}
impl std::ops::Mul for C64 {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
}
impl std::ops::Mul<f64> for C64 {
    type Output = Self;
    fn mul(self, o: f64) -> Self {
        Self::new(self.re * o, self.im * o)
    }
}
impl std::ops::Div for C64 {
    type Output = Self;
    fn div(self, o: Self) -> Self {
        let d = o.norm_sqr();
        Self::new(
            (self.re * o.re + self.im * o.im) / d,
            (self.im * o.re - self.re * o.im) / d,
        )
    }
}

