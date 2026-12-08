//! The time-domain solver: Yee updates on a non-uniform grid, conductive
//! dielectrics, PEC edges, CPML on all six sides, resistive lumped ports
//! along z, and a Gaussian-modulated excitation.
//!
//! Fields are single precision (as in openEMS); spectra are accumulated in
//! double precision.
use crate::grid::Grid;
use crate::nf2ff::{NfBox, NfRecorder, NfSpectra};
use crate::C64;
use rayon::prelude::*;
use std::collections::HashMap;
use std::f64::consts::PI;

pub const C0: f64 = 299_792_458.0;
pub const MU0: f64 = 4e-7 * PI;
pub const EPS0: f64 = 1. / (MU0 * C0 * C0);
pub const Z0: f64 = MU0 * C0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub eps_r: f64,
    /// Conductivity in S/m.
    pub kappa: f64,
}

pub const VACUUM: Material = Material {
    eps_r: 1.,
    kappa: 0.,
};

/// openEMS's Gaussian pulse: a cosine at `f0` under a Gaussian envelope
/// whose spectrum falls by 20 dB at `f0 ± fc`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gauss {
    pub f0: f64,
    pub fc: f64,
}

impl Gauss {
    fn delay(&self) -> f64 {
        9. / (2. * PI * self.fc)
    }
    pub fn value(&self, t: f64) -> f64 {
        let t0 = self.delay();
        let tau = 3. / (2. * PI * self.fc);
        (2. * PI * self.f0 * (t - t0)).cos() * (-((t - t0) / tau).powi(2)).exp()
    }
    /// Duration of the pulse (it is negligible afterwards).
    pub fn length(&self) -> f64 {
        2. * self.delay()
    }
    /// Highest frequency with significant content.
    pub fn max_frequency(&self) -> f64 {
        self.f0 + self.fc
    }
}

/// A resistive voltage source between two z planes over a rectangle of
/// nodes. Its edges carry a conductance that makes the whole port the
/// stated resistance, and a source current that drives the signal end
/// positive.
#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    /// Node index ranges (inclusive) in x and y.
    pub x: [usize; 2],
    pub y: [usize; 2],
    /// z node indices of the reference and the signal end.
    pub reference: usize,
    pub signal: usize,
    pub resistance: f64,
    /// Current contours: H plane index k (at z_k+½) and its weight. The
    /// contour runs on the dual lines just outside the node rectangle.
    pub current_planes: Vec<(usize, f64)>,
}

impl Port {
    fn direction(&self) -> f64 {
        if self.signal > self.reference {
            1.
        } else {
            -1.
        }
    }
    fn z_range(&self) -> std::ops::Range<usize> {
        self.reference.min(self.signal)..self.reference.max(self.signal)
    }
    fn center(&self) -> (usize, usize) {
        ((self.x[0] + self.x[1]) / 2, (self.y[0] + self.y[1]) / 2)
    }
}

#[derive(Clone, Debug)]
pub struct Setup {
    pub grid: Grid,
    /// Index 0 is used for cells no material covers.
    pub materials: Vec<Material>,
    /// One entry per cell, `((i * (ny-1)) + j) * (nz-1) + k`.
    pub cell_material: Vec<u8>,
    /// Perfectly conducting edges, per component, indexed like the fields.
    pub pec: [Vec<bool>; 3],
    pub port: Port,
    pub load: Option<Port>,
    /// Ez Yee edges sampled in the dielectric, in display row order.
    pub field_nodes: Vec<usize>,
    pub excitation: Gauss,
    /// CPML thickness in cells on every side.
    pub pml: usize,
    pub max_steps: usize,
    /// Stop when the field energy falls below this fraction of its maximum.
    pub end_criteria: f64,
    pub frequencies: Vec<f64>,
    pub nf2ff: Option<NfBox>,
    pub threads: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub step: usize,
    pub max_steps: usize,
    /// Field energy relative to its maximum so far, in dB.
    pub energy_db: f64,
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub timestep: f64,
    pub steps: usize,
    /// The energy criterion was met before `max_steps`.
    pub decayed: bool,
    pub last_energy_db: Option<f64>,
    /// Port voltage (signal minus reference) and current (into the signal
    /// end) spectra, `2·Δt·Σ x(t)·e^(−jωt)` as openEMS computes them.
    pub voltage: Vec<C64>,
    pub load_voltage: Vec<C64>,
    pub load_current: Vec<C64>,
    pub field_ez: Vec<Vec<C64>>,
    pub current: Vec<C64>,
    pub nf2ff: Option<NfSpectra>,
}

pub(crate) struct Fields {
    pub e: [Vec<f32>; 3],
    pub h: [Vec<f32>; 3],
}

/// The CFL limit for the grid, with a safety factor.
pub fn timestep(grid: &Grid) -> f64 {
    let mut s = 0.;
    for a in 0..3 {
        let m = grid.primary(a).into_iter().fold(f64::INFINITY, f64::min);
        s += 1. / (m * m);
    }
    0.95 / (C0 * s.sqrt())
}

struct AxisPml {
    /// E positions (node indices) and H positions (cell indices) in the PML,
    /// with their CPML coefficients.
    e: Vec<(usize, f32, f32)>,
    h: Vec<(usize, f32, f32)>,
}

fn pml_axis(lines: &[f64], p: usize, dt: f64) -> AxisPml {
    let n = lines.len();
    let profile = |x: f64| -> (f32, f32) {
        let (lo, hi) = (lines[p], lines[n - 1 - p]);
        let (depth, width) = if x < lo {
            ((lo - x) / (lo - lines[0]), (lo - lines[0]) / p as f64)
        } else if x > hi {
            (
                (x - hi) / (lines[n - 1] - hi),
                (lines[n - 1] - hi) / p as f64,
            )
        } else {
            return (1., 0.);
        };
        let m = 3.;
        let sigma = 0.8 * (m + 1.) / (Z0 * width) * depth.powf(m);
        let b = (-sigma * dt / EPS0).exp();
        let a = if sigma > 0. { b - 1. } else { 0. };
        (b as f32, a as f32)
    };
    let mut e = Vec::new();
    let mut h = Vec::new();
    for i in 0..n {
        // Positions without conductivity keep ψ = 0 and are skipped.
        if i <= p || i >= n - 1 - p {
            let (b, a) = profile(lines[i]);
            if a != 0. {
                e.push((i, b, a));
            }
        }
        if i + 1 < n && (i < p || i >= n - 1 - p) {
            let (b, a) = profile((lines[i] + lines[i + 1]) / 2.);
            if a != 0. {
                h.push((i, b, a));
            }
        }
    }
    AxisPml { e, h }
}

pub(crate) struct Solver {
    pub grid: Grid,
    n: [usize; 3],
    pub dt: f64,
    /// Per-edge update coefficients: E ← ca·E + cb·(curl H). Zero on PEC
    /// and on boundary edges, which are never updated.
    ca: [Vec<f32>; 3],
    cb: [Vec<f32>; 3],
    pub fields: Fields,
    inv_primary: [Vec<f32>; 3],
    inv_dual: [Vec<f32>; 3],
    pml: [AxisPml; 3],
    /// ψ for (axis, term): E terms then H terms, two each.
    psi_e: [[Vec<f32>; 2]; 3],
    psi_h: [[Vec<f32>; 2]; 3],
    /// Port edges: (Ez index, source coefficient cb·G/A).
    source: Vec<(usize, f64)>,
    /// Seconds spent in: H, H PML, E, E PML (for `EMC_FDTD_PROFILE`).
    pub times: [f64; 4],
}

impl Solver {
    pub fn new(setup: &Setup) -> Result<Self, String> {
        let grid = setup.grid.clone();
        let n = grid.n();
        let [nx, ny, nz] = n;
        if setup.cell_material.len() != (nx - 1) * (ny - 1) * (nz - 1) {
            return Err("cell material size does not match the grid".into());
        }
        if setup.pec.iter().any(|p| p.len() != grid.len()) {
            return Err("PEC edge size does not match the grid".into());
        }
        if n.iter().any(|&m| m < 2 * setup.pml + 3) {
            return Err("grid is too small for its absorbing boundary".into());
        }
        let dt = timestep(&grid);
        let d: Vec<Vec<f64>> = (0..3).map(|a| grid.primary(a)).collect();
        let dd: Vec<Vec<f64>> = (0..3).map(|a| grid.dual(a)).collect();
        let cell = |i: usize, j: usize, k: usize| -> Material {
            let i = i.min(nx - 2);
            let j = j.min(ny - 2);
            let k = k.min(nz - 2);
            setup.materials[setup.cell_material[(i * (ny - 1) + j) * (nz - 1) + k] as usize]
        };
        // Conductance of each lumped edge: Ns edges in series per column,
        // Np columns in parallel, totalling the port resistance.
        let mut lumped = HashMap::new();
        let mut driven = 0;
        for (port, active) in
            std::iter::once((&setup.port, true)).chain(setup.load.iter().map(|q| (q, false)))
        {
            let z_range = port.z_range();
            if port.x[0] > port.x[1]
                || port.y[0] > port.y[1]
                || port.x[1] >= nx
                || port.y[1] >= ny
                || z_range.is_empty()
                || z_range.end >= nz
                || !(port.resistance > 0.)
            {
                return Err("invalid lumped port".into());
            }
            let np = ((port.x[1] - port.x[0] + 1) * (port.y[1] - port.y[0] + 1)) as f64;
            let ns = z_range.len() as f64;
            let g_edge = ns / (port.resistance * np);

            for i in port.x[0]..=port.x[1] {
                for j in port.y[0]..=port.y[1] {
                    for k in z_range.clone() {
                        if lumped
                            .insert(grid.index(i, j, k), (g_edge, active))
                            .is_some()
                        {
                            return Err("port apertures overlap".into());
                        }
                        if active {
                            driven += 1;
                        }
                    }
                }
            }
        }
        let mut ca_all: [Vec<f32>; 3] = [
            vec![0.; grid.len()],
            vec![0.; grid.len()],
            vec![0.; grid.len()],
        ];
        let mut cb_all: [Vec<f32>; 3] = [
            vec![0.; grid.len()],
            vec![0.; grid.len()],
            vec![0.; grid.len()],
        ];
        let mut source = Vec::new();
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for i in 0..nx {
                for j in 0..ny {
                    for k in 0..nz {
                        let pos = [i, j, k];
                        // Edges on the outer boundary or past the last line
                        // are never updated.
                        if pos[axis] + 1 >= n[axis]
                            || pos[u] == 0
                            || pos[u] + 1 >= n[u]
                            || pos[v] == 0
                            || pos[v] + 1 >= n[v]
                        {
                            continue;
                        }
                        let g = grid.index(i, j, k);
                        if setup.pec[axis][g] {
                            if axis == 2 && lumped.contains_key(&g) {
                                return Err("port intersects PEC".into());
                            }
                            continue;
                        }
                        // Average over the four cells around the edge,
                        // weighted by their share of its dual face.
                        let (mut w, mut e, mut s) = (0., 0., 0.);
                        for du in 0..2 {
                            for dv in 0..2 {
                                let mut c = pos;
                                c[u] = pos[u] + du - 1;
                                c[v] = pos[v] + dv - 1;
                                let weight = d[u][c[u]] * d[v][c[v]];
                                let m = cell(c[0], c[1], c[2]);
                                w += weight;
                                e += weight * m.eps_r;
                                s += weight * m.kappa;
                            }
                        }
                        let eps = EPS0 * e / w;
                        let mut kappa = s / w;
                        let area = dd[u][pos[u]] * dd[v][pos[v]];
                        let length = d[axis][pos[axis]];
                        let lumped_g = if axis == 2 {
                            lumped.get(&g).copied()
                        } else {
                            None
                        };
                        if let Some((gl, _)) = lumped_g {
                            kappa += gl * length / area;
                        }
                        let x = kappa * dt / (2. * eps);
                        let ca = (1. - x) / (1. + x);
                        let cb = (dt / eps) / (1. + x);
                        if let Some((gl, true)) = lumped_g {
                            source.push((g, cb * gl / area));
                        }
                        ca_all[axis][g] = ca as f32;
                        cb_all[axis][g] = cb as f32;
                    }
                }
            }
        }
        if source.len() != driven {
            return Err("the lumped port overlaps a perfect conductor".into());
        }
        let inv = |v: &Vec<f64>, len: usize| -> Vec<f32> {
            (0..len)
                .map(|i| v.get(i).map_or(0., |x| (1. / x) as f32))
                .collect()
        };
        let pml = [
            pml_axis(&grid.lines[0], setup.pml, dt),
            pml_axis(&grid.lines[1], setup.pml, dt),
            pml_axis(&grid.lines[2], setup.pml, dt),
        ];
        let other = |a: usize| -> usize { n[(a + 1) % 3] * n[(a + 2) % 3] };
        let psi_e = std::array::from_fn(|a| {
            let len = pml[a].e.len() * other(a);
            [vec![0f32; len], vec![0f32; len]]
        });
        let psi_h = std::array::from_fn(|a| {
            let len = pml[a].h.len() * other(a);
            [vec![0f32; len], vec![0f32; len]]
        });
        let len = grid.len();
        Ok(Self {
            n,
            dt,
            ca: ca_all,
            cb: cb_all,
            fields: Fields {
                e: [vec![0.; len], vec![0.; len], vec![0.; len]],
                h: [vec![0.; len], vec![0.; len], vec![0.; len]],
            },
            inv_primary: std::array::from_fn(|a| inv(&d[a], n[a])),
            inv_dual: std::array::from_fn(|a| inv(&dd[a], n[a])),
            pml,
            psi_e,
            psi_h,
            source,
            grid,
            times: [0.; 4],
        })
    }

    fn update_h(&mut self) {
        let [nx, ny, nz] = self.n;
        let sx = ny * nz;
        let ch = (self.dt / MU0) as f32;
        let [ex, ey, ez] = &self.fields.e;
        let [idx, idy, idz] = &self.inv_primary;
        let started = std::time::Instant::now();
        let [hx, hy, hz] = &mut self.fields.h;
        let m = nz - 1;
        let idz = &idz[..m];
        hx.par_chunks_mut(sx)
            .zip(hy.par_chunks_mut(sx))
            .zip(hz.par_chunks_mut(sx))
            .enumerate()
            .for_each(|(i, ((hx, hy), hz))| {
                let base = i * sx;
                for j in 0..ny - 1 {
                    let (r, g) = (j * nz, base + j * nz);
                    let dy = idy[j];
                    // Hx -= ch·((Ez(j+1) − Ez(j))/dy − (Ey(k+1) − Ey(k))/dz)
                    let h = &mut hx[r..r + m];
                    let (ez1, ez0) = (&ez[g + nz..g + nz + m], &ez[g..g + m]);
                    let (ey1, ey0) = (&ey[g + 1..g + 1 + m], &ey[g..g + m]);
                    for k in 0..m {
                        h[k] -= ch * ((ez1[k] - ez0[k]) * dy - (ey1[k] - ey0[k]) * idz[k]);
                    }
                    if i + 1 < nx {
                        // Hz -= ch·((Ey(i+1) − Ey(i))/dx − (Ex(j+1) − Ex(j))/dy)
                        let dx = idx[i];
                        let h = &mut hz[r..r + nz];
                        let (ey1, ey0) = (&ey[g + sx..g + sx + nz], &ey[g..g + nz]);
                        let (ex1, ex0) = (&ex[g + nz..g + 2 * nz], &ex[g..g + nz]);
                        for k in 0..nz {
                            h[k] -= ch * ((ey1[k] - ey0[k]) * dx - (ex1[k] - ex0[k]) * dy);
                        }
                    }
                }
                if i + 1 < nx {
                    let dx = idx[i];
                    for j in 0..ny {
                        let (r, g) = (j * nz, base + j * nz);
                        // Hy -= ch·((Ex(k+1) − Ex(k))/dz − (Ez(i+1) − Ez(i))/dx)
                        let h = &mut hy[r..r + m];
                        let (ex1, ex0) = (&ex[g + 1..g + 1 + m], &ex[g..g + m]);
                        let (ez1, ez0) = (&ez[g + sx..g + sx + m], &ez[g..g + m]);
                        for k in 0..m {
                            h[k] -= ch * ((ex1[k] - ex0[k]) * idz[k] - (ez1[k] - ez0[k]) * dx);
                        }
                    }
                }
            });
        let mid = std::time::Instant::now();
        self.pml_h(ch);
        self.times[0] += (mid - started).as_secs_f64();
        self.times[1] += mid.elapsed().as_secs_f64();
    }

    fn update_e(&mut self, t: f64, excitation: &Gauss, direction: f64, series: f64) {
        let [nx, ny, nz] = self.n;
        let sx = ny * nz;
        let [hx, hy, hz] = &self.fields.h;
        let [idx, idy, idz] = &self.inv_dual;
        let [cax, cay, caz] = &self.ca;
        let [cbx, cby, cbz] = &self.cb;
        let started = std::time::Instant::now();
        let [ex, ey, ez] = &mut self.fields.e;
        // Interior k range 1..nz−1 (length m2) and full edge range 0..nz−1 (m1).
        let (m1, m2) = (nz - 1, nz - 2);
        let idz2 = &idz[1..1 + m2];
        ex.par_chunks_mut(sx)
            .zip(ey.par_chunks_mut(sx))
            .zip(ez.par_chunks_mut(sx))
            .enumerate()
            .for_each(|(i, ((ex, ey), ez))| {
                let base = i * sx;
                if i + 1 < nx {
                    for j in 1..ny - 1 {
                        let (r, g) = (j * nz, base + j * nz);
                        let dy = idy[j];
                        // Ex: (Hz(j) − Hz(j−1))/dy − (Hy(k) − Hy(k−1))/dz
                        let e = &mut ex[r + 1..r + 1 + m2];
                        let (a, b) = (&cax[g + 1..g + 1 + m2], &cbx[g + 1..g + 1 + m2]);
                        let (hz0, hzm) = (&hz[g + 1..g + 1 + m2], &hz[g + 1 - nz..g + 1 - nz + m2]);
                        let (hy0, hym) = (&hy[g + 1..g + 1 + m2], &hy[g..g + m2]);
                        for k in 0..m2 {
                            let curl = (hz0[k] - hzm[k]) * dy - (hy0[k] - hym[k]) * idz2[k];
                            e[k] = a[k] * e[k] + b[k] * curl;
                        }
                    }
                }
                if i == 0 || i + 1 >= nx {
                    return;
                }
                let dx = idx[i];
                for j in 0..ny - 1 {
                    let (r, g) = (j * nz, base + j * nz);
                    // Ey: (Hx(k) − Hx(k−1))/dz − (Hz(i) − Hz(i−1))/dx
                    let e = &mut ey[r + 1..r + 1 + m2];
                    let (a, b) = (&cay[g + 1..g + 1 + m2], &cby[g + 1..g + 1 + m2]);
                    let (hx0, hxm) = (&hx[g + 1..g + 1 + m2], &hx[g..g + m2]);
                    let (hz0, hzm) = (&hz[g + 1..g + 1 + m2], &hz[g + 1 - sx..g + 1 - sx + m2]);
                    for k in 0..m2 {
                        let curl = (hx0[k] - hxm[k]) * idz2[k] - (hz0[k] - hzm[k]) * dx;
                        e[k] = a[k] * e[k] + b[k] * curl;
                    }
                }
                for j in 1..ny - 1 {
                    let (r, g) = (j * nz, base + j * nz);
                    let dy = idy[j];
                    // Ez: (Hy(i) − Hy(i−1))/dx − (Hx(j) − Hx(j−1))/dy
                    let e = &mut ez[r..r + m1];
                    let (a, b) = (&caz[g..g + m1], &cbz[g..g + m1]);
                    let (hy0, hym) = (&hy[g..g + m1], &hy[g - sx..g - sx + m1]);
                    let (hx0, hxm) = (&hx[g..g + m1], &hx[g - nz..g - nz + m1]);
                    for k in 0..m1 {
                        let curl = (hy0[k] - hym[k]) * dx - (hx0[k] - hxm[k]) * dy;
                        e[k] = a[k] * e[k] + b[k] * curl;
                    }
                }
            });
        let mid = std::time::Instant::now();
        self.pml_e();
        self.times[2] += (mid - started).as_secs_f64();
        self.times[3] += mid.elapsed().as_secs_f64();
        // Each series edge carries its share of the source voltage.
        let v = -direction * excitation.value(t) / series;
        for &(g, c) in &self.source {
            self.fields.e[2][g] += (c * v) as f32;
        }
    }

    /// CPML corrections for the E update: E += cb·ψ, with ψ the recursive
    /// convolution of the spatial derivative across the PML.
    fn pml_e(&mut self) {
        let n = self.n;
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            // Targets: E_u gets −∂H_v/∂axis, E_v gets +∂H_u/∂axis.
            for (term, target, source, sign) in [(0, u, v, -1f32), (1, v, u, 1f32)] {
                let fields = &mut self.fields;
                let (e, h) = (&mut fields.e, &fields.h);
                pml_term(
                    n,
                    axis,
                    target,
                    &mut e[target],
                    &h[source],
                    &mut self.psi_e[axis][term],
                    &self.pml[axis].e,
                    &self.inv_dual[axis],
                    false,
                    sign,
                    Some(&self.cb[target]),
                );
            }
        }
    }

    fn pml_h(&mut self, ch: f32) {
        let n = self.n;
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            // H -= ch·curl E: H_u gets +ch·∂E_v/∂axis, H_v gets −ch·∂E_u/∂axis.
            for (term, target, source, sign) in [(0, u, v, ch), (1, v, u, -ch)] {
                let fields = &mut self.fields;
                let (h, e) = (&mut fields.h, &fields.e);
                pml_term(
                    n,
                    axis,
                    target,
                    &mut h[target],
                    &e[source],
                    &mut self.psi_h[axis][term],
                    &self.pml[axis].h,
                    &self.inv_primary[axis],
                    true,
                    sign,
                    None,
                );
            }
        }
    }

    /// Electric and magnetic field energy (J).
    fn energy(&self) -> f64 {
        let [nx, ny, nz] = self.n;
        let sx = ny * nz;
        let d: Vec<Vec<f64>> = (0..3).map(|a| self.grid.primary(a)).collect();
        let dd: Vec<Vec<f64>> = (0..3).map(|a| self.grid.dual(a)).collect();
        (0..nx)
            .into_par_iter()
            .map(|i| {
                let mut total = 0.;
                for j in 0..ny {
                    for k in 0..nz {
                        let g = i * sx + j * nz + k;
                        let pos = [i, j, k];
                        for axis in 0..3 {
                            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                            if pos[axis] + 1 < self.n[axis] {
                                let e = self.fields.e[axis][g] as f64;
                                if e != 0. {
                                    let vol = d[axis][pos[axis]] * dd[u][pos[u]] * dd[v][pos[v]];
                                    let (ca, cb) =
                                        (self.ca[axis][g] as f64, self.cb[axis][g] as f64);
                                    if cb > 0. {
                                        let eps = self.dt * (1. + ca) / (2. * cb);
                                        total += 0.5 * eps * e * e * vol;
                                    }
                                }
                            }
                            if pos[u] + 1 < self.n[u] && pos[v] + 1 < self.n[v] {
                                let h = self.fields.h[axis][g] as f64;
                                if h != 0. {
                                    let vol = dd[axis][pos[axis]] * d[u][pos[u]] * d[v][pos[v]];
                                    total += 0.5 * MU0 * h * h * vol;
                                }
                            }
                        }
                    }
                }
                total
            })
            .sum()
    }

    fn port_voltage(&self, port: &Port) -> f64 {
        let (i, j) = port.center();
        let d = self.grid.primary(2);
        let sum: f64 = port
            .z_range()
            .map(|k| self.fields.e[2][self.grid.index(i, j, k)] as f64 * d[k])
            .sum();
        -port.direction() * sum
    }

    fn port_current(&self, port: &Port) -> f64 {
        let ddx = self.grid.dual(0);
        let ddy = self.grid.dual(1);
        let [hx, hy, _] = &self.fields.h;
        let (i0, i1, j0, j1) = (port.x[0], port.x[1], port.y[0], port.y[1]);
        let mut total = 0.;
        for &(k, w) in &port.current_planes {
            let at = |f: &Vec<f32>, i: usize, j: usize| f[self.grid.index(i, j, k)] as f64;
            let mut loop_sum = 0.;
            for i in i0..=i1 {
                loop_sum += at(hx, i, j0 - 1) * ddx[i];
                loop_sum -= at(hx, i, j1) * ddx[i];
            }
            for j in j0..=j1 {
                loop_sum += at(hy, i1, j) * ddy[j];
                loop_sum -= at(hy, i0 - 1, j) * ddy[j];
            }
            total += w * loop_sum;
        }
        port.direction() * total
    }
}

/// One CPML term for every PML position on `axis`, in parallel over x.
#[allow(clippy::too_many_arguments)]
fn pml_term(
    n: [usize; 3],
    axis: usize,
    target_axis: usize,
    target: &mut [f32],
    source: &[f32],
    psi: &mut [f32],
    positions: &[(usize, f32, f32)],
    inv_spacing: &[f32],
    forward: bool,
    sign: f32,
    coef: Option<&[f32]>,
) {
    if positions.is_empty() {
        return;
    }
    let [nx, ny, nz] = n;
    let sx = ny * nz;
    let strides = [sx, nz, 1];
    let stride = strides[axis];
    // Valid ranges of the target component (interior, as in the main update).
    let range = |a: usize| -> std::ops::Range<usize> {
        let is_e = !forward;
        if is_e {
            if a == target_axis {
                0..n[a] - 1
            } else {
                1..n[a] - 1
            }
        } else if a == target_axis {
            0..n[a]
        } else {
            0..n[a] - 1
        }
    };
    let slots = positions.len();
    let mut slot_of = vec![usize::MAX; n[axis]];
    for (s, p) in positions.iter().enumerate() {
        slot_of[p.0] = s;
    }
    // ψ layout: x: [slot][j][k]; y: [i][slot][k]; z: [i][j][slot].
    let psi_len_per_i = match axis {
        0 => sx,
        1 => slots * nz,
        _ => ny * slots,
    };
    let mut work: Vec<(usize, &mut [f32], &mut [f32])> = Vec::new();
    let mut psi_chunks = psi.chunks_mut(psi_len_per_i);
    for (i, chunk) in target.chunks_mut(sx).enumerate() {
        let wanted = if axis == 0 {
            slot_of[i] != usize::MAX
        } else {
            true
        };
        if wanted {
            let p = psi_chunks.next().unwrap();
            if range(0).contains(&i) {
                work.push((i, chunk, p));
            }
        }
    }
    let (ry, rz) = (range(1), range(2));
    let (k0, m) = (rz.start, rz.len());
    work.into_par_iter().for_each(|(i, t, p)| {
        let base = i * sx;
        match axis {
            0 | 1 => {
                // Whole contiguous k rows.
                let rows: Vec<(usize, usize, f32, f32, f32)> = if axis == 0 {
                    let (_, b, a) = positions[slot_of[i]];
                    ry.clone()
                        .map(|j| (j, j * nz, b, a, inv_spacing[i]))
                        .collect()
                } else {
                    positions
                        .iter()
                        .enumerate()
                        .filter(|(_, q)| ry.contains(&q.0))
                        .map(|(s, &(j, b, a))| (j, s * nz, b, a, inv_spacing[j]))
                        .collect()
                };
                for (j, prow, b, a, inv) in rows {
                    let g = base + j * nz + k0;
                    let tr = &mut t[j * nz + k0..j * nz + k0 + m];
                    let pr = &mut p[prow + k0..prow + k0 + m];
                    let (s1, s0) = if forward {
                        (&source[g + stride..g + stride + m], &source[g..g + m])
                    } else {
                        (&source[g..g + m], &source[g - stride..g - stride + m])
                    };
                    let ai = a * inv;
                    match coef {
                        Some(c) => {
                            let c = &c[g..g + m];
                            for k in 0..m {
                                pr[k] = b * pr[k] + ai * (s1[k] - s0[k]);
                                tr[k] += sign * c[k] * pr[k];
                            }
                        }
                        None => {
                            for k in 0..m {
                                pr[k] = b * pr[k] + ai * (s1[k] - s0[k]);
                                tr[k] += sign * pr[k];
                            }
                        }
                    }
                }
            }
            _ => {
                for j in ry.clone() {
                    for (s, &(k, b, a)) in positions.iter().enumerate() {
                        if !rz.contains(&k) {
                            continue;
                        }
                        let g = base + j * nz + k;
                        let diff = if forward {
                            source[g + 1] - source[g]
                        } else {
                            source[g] - source[g - 1]
                        };
                        let ps = j * slots + s;
                        p[ps] = b * p[ps] + a * inv_spacing[k] * diff;
                        let c = coef.map_or(1., |c| c[g]);
                        t[j * nz + k] += sign * c * p[ps];
                    }
                }
            }
        }
    });
    let _ = nx;
}

/// Run the setup until the energy criterion or the step limit. `progress`
/// is called about every 2000 steps; returning false stops the run.
pub fn run(
    setup: &Setup,
    progress: &mut (dyn FnMut(Progress) -> bool + Send),
) -> Result<Outcome, String> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(setup.threads.max(1))
        .build()
        .map_err(|e| e.to_string())?;
    pool.install(|| run_in_pool(setup, progress))
}

fn run_in_pool(
    setup: &Setup,
    progress: &mut (dyn FnMut(Progress) -> bool + Send),
) -> Result<Outcome, String> {
    let mut solver = Solver::new(setup)?;
    let dt = solver.dt;
    let port = &setup.port;
    let direction = port.direction();
    let series = port.z_range().len() as f64;
    let freqs = &setup.frequencies;
    let mut voltage = vec![C64::default(); freqs.len()];
    let mut current = vec![C64::default(); freqs.len()];
    let mut load_voltage = vec![C64::default(); freqs.len()];
    let mut load_current = vec![C64::default(); freqs.len()];
    let mut field_ez = vec![vec![C64::default(); setup.field_nodes.len()]; freqs.len()];
    let mut recorder = match &setup.nf2ff {
        Some(b) => Some(NfRecorder::new(&solver.grid, b, freqs)?),
        None => None,
    };
    // Sample the surface fields at about eight points per period of the
    // highest frequency in the pulse.
    let interval = ((1. / (8. * setup.excitation.max_frequency() * dt)).floor() as usize).max(1);
    let pulse_steps = (setup.excitation.length() / dt).ceil() as usize;
    let check = 64usize;
    let mut max_energy: f64 = 0.;
    let mut last_db = None;
    let mut decayed = false;
    let mut steps = 0;
    let dft = |acc: &mut [C64], x: f64, t: f64| {
        for (a, f) in acc.iter_mut().zip(freqs) {
            let w = 2. * PI * f * t;
            *a = C64::new(a.re + x * w.cos() * 2. * dt, a.im - x * w.sin() * 2. * dt);
        }
    };
    for step in 0..setup.max_steps {
        solver.update_h();
        let th = (step as f64 + 0.5) * dt;
        dft(&mut current, solver.port_current(port), th);
        if let Some(load) = &setup.load {
            dft(&mut load_current, solver.port_current(load), th);
        }
        if let Some(r) = recorder.as_mut() {
            if step % interval == 0 {
                r.record_h(&solver.fields, th, interval as f64 * dt);
            }
        }
        solver.update_e(th, &setup.excitation, direction, series);
        let te = (step as f64 + 1.) * dt;
        dft(&mut voltage, solver.port_voltage(port), te);
        if let Some(load) = &setup.load {
            dft(&mut load_voltage, solver.port_voltage(load), te);
            if step % interval == 0 {
                for (spectrum, frequency) in field_ez.iter_mut().zip(freqs) {
                    let phase = -2. * PI * frequency * te;
                    let weight = C64::new(phase.cos(), phase.sin()) * (2. * interval as f64 * dt);
                    for (sum, node) in spectrum.iter_mut().zip(&setup.field_nodes) {
                        *sum = *sum + weight * solver.fields.e[2][*node] as f64;
                    }
                }
            }
        }
        if let Some(r) = recorder.as_mut() {
            if step % interval == 0 {
                r.record_e(&solver.fields, te, interval as f64 * dt);
            }
        }
        steps = step + 1;
        if steps % check == 0 {
            let energy = solver.energy();
            if !energy.is_finite() {
                return Err("the time-domain solution diverged".into());
            }
            max_energy = max_energy.max(energy);
            if max_energy > 0. {
                let db = 10. * (energy.max(1e-300) / max_energy).log10();
                last_db = Some(db);
                if steps > pulse_steps && energy < setup.end_criteria * max_energy {
                    decayed = true;
                    break;
                }
            }
            if steps % (check * 32) == 0
                && !progress(Progress {
                    step: steps,
                    max_steps: setup.max_steps,
                    energy_db: last_db.unwrap_or(0.),
                })
            {
                return Err("stopped".into());
            }
        }
    }
    if std::env::var_os("EMC_FDTD_PROFILE").is_some() {
        eprintln!(
            "profile: {} steps on {} nodes; H {:.2}s, H PML {:.2}s, E {:.2}s, E PML {:.2}s",
            steps,
            solver.grid.len(),
            solver.times[0],
            solver.times[1],
            solver.times[2],
            solver.times[3]
        );
    }
    Ok(Outcome {
        timestep: dt,
        steps,
        decayed,
        last_energy_db: last_db,
        voltage,
        load_voltage,
        load_current,
        field_ez,
        current,
        nf2ff: recorder.map(|r| r.finish()),
    })
}

#[cfg(test)]
mod pml_tests {
    use super::*;

    /// Uniform 1 mm over ±12 mm, then `outer` (spacing, count) per side.
    fn axis(outer: &[f64]) -> Vec<f64> {
        let mut pos: Vec<f64> = (0..=12).map(|i| i as f64 * 1e-3).collect();
        for &step in outer {
            pos.push(pos.last().unwrap() + step);
        }
        let mut out: Vec<f64> = pos.iter().skip(1).rev().map(|v| -v).collect();
        out.extend(pos);
        out
    }

    /// Ez at each probe (offset in nodes from the source) after every step.
    fn probe(lines: Vec<f64>, probes: &[[i64; 3]], steps: usize) -> Vec<Vec<f32>> {
        let grid = Grid::new(lines.clone(), lines.clone(), lines).unwrap();
        let c = grid.nearest(0, 0.);
        let setup = Setup {
            materials: vec![VACUUM],
            cell_material: vec![0; grid.cells()],
            pec: [
                vec![false; grid.len()],
                vec![false; grid.len()],
                vec![false; grid.len()],
            ],
            load: None,
            field_nodes: vec![],
            port: Port {
                x: [c, c],
                y: [c, c],
                reference: c,
                signal: c + 1,
                resistance: 50.,
                current_planes: vec![(c, 1.)],
            },
            excitation: Gauss { f0: 10e9, fc: 10e9 },
            pml: 8,
            max_steps: steps,
            end_criteria: 0.,
            frequencies: vec![],
            nf2ff: None,
            threads: 1,
            grid: grid.clone(),
        };
        let mut solver = Solver::new(&setup).unwrap();
        let at = |p: &[i64; 3]| {
            let o = |d: i64| (c as i64 + d) as usize;
            grid.index(o(p[0]), o(p[1]), o(p[2]))
        };
        let idx: Vec<usize> = probes.iter().map(at).collect();
        let mut out = vec![Vec::with_capacity(steps); probes.len()];
        for step in 0..steps {
            solver.update_h();
            solver.update_e((step as f64 + 0.5) * solver.dt, &setup.excitation, 1., 1.);
            for (o, &g) in out.iter_mut().zip(&idx) {
                o.push(solver.fields.e[2][g]);
            }
        }
        out
    }

    /// The CPML's reflection, measured alone: a small source radiates in a
    /// box whose PML starts 3 mm past the probes, and in a large box whose
    /// walls are too far for any reflection to return within the window.
    /// Both share the same 1 mm cells near the source, so the difference at
    /// a probe is what the near PML sends back (normal, edge and corner
    /// incidence). The pulse spans 0–20 GHz (15 cells per wavelength).
    /// Measured 2026-11-25: −72, −72, −75 and −67 dB at the four probes.
    #[test]
    fn the_pml_reflects_little() {
        let small = axis(&[1e-3; 9]);
        // Uniform too: a graded reference reflects about −37 dB by itself
        // (1 → 2 mm), which would hide the PML's −67 to −75 dB.
        let large = axis(&[1e-3; 69]);
        // The pulse (286 ps), then 100 ps for what the near walls return.
        let probes = [[9, 0, 0], [0, 0, 9], [8, 8, 0], [7, 7, 7]];
        let grid = Grid::new(small.clone(), small.clone(), small.clone()).unwrap();
        let dt = timestep(&grid);
        let steps = ((Gauss { f0: 10e9, fc: 10e9 }.length() + 100e-12) / dt) as usize;
        // A wall at R returns to a probe ≥ (2R − 9 mm)/c later: not in time.
        let reach = *large.last().unwrap() - 9e-3;
        assert!(2. * reach - 9e-3 > C0 * steps as f64 * dt);
        let near = probe(small, &probes, steps);
        let far = probe(large, &probes, steps);
        let mut worst = f64::NEG_INFINITY;
        for (p, (a, b)) in probes.iter().zip(near.iter().zip(&far)) {
            let peak = b.iter().fold(0f32, |m, v| m.max(v.abs())) as f64;
            let diff = a.iter().zip(b).fold(0f32, |m, (x, y)| m.max((x - y).abs())) as f64;
            let db = 20. * (diff / peak).log10();
            eprintln!("probe {p:?}: peak {peak:.3e} V/m, reflection {db:.1} dB");
            worst = worst.max(db);
        }
        assert!(worst < -55., "PML reflection {worst:.1} dB");
    }
}
