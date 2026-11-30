//! Near-field to far-field transformation over a closed box in free space.
//!
//! The tangential E and H on the six faces are interpolated to grid nodes,
//! sampled at no more than the requested surface resolution, and accumulated
//! as spectra at the analysis frequencies. Equivalent currents J = n×H and
//! M = −n×E then radiate (Balanis, ch. 6):
//!
//! - E_θ = −jk·e^(−jkr)/(4πr) · (L_φ + η₀N_θ)
//! - E_φ = +jk·e^(−jkr)/(4πr) · (L_θ − η₀N_φ)
//!
//! The radiated power is the Poynting flux through the same surface.
use crate::grid::Grid;
use crate::solver::{Fields, C0, Z0};
use crate::C64;
use rayon::prelude::*;
use std::f64::consts::PI;

/// The recording box: node index ranges (inclusive) on each axis, and the
/// coarsest sample spacing to keep on its faces (m).
#[derive(Clone, Debug, PartialEq)]
pub struct NfBox {
    pub lo: [usize; 3],
    pub hi: [usize; 3],
    pub resolution: f64,
}

#[derive(Clone, Debug)]
pub struct Face {
    pub axis: usize,
    /// +1 on the high face, −1 on the low face.
    pub normal: f64,
    pub nodes: Vec<[usize; 3]>,
    pub positions: Vec<[f64; 3]>,
    pub weights: Vec<f64>,
    /// Per frequency, per node: tangential E and H as full vectors (the
    /// normal component is zero).
    pub e: Vec<Vec<[C64; 3]>>,
    pub h: Vec<Vec<[C64; 3]>>,
}

#[derive(Clone, Debug)]
pub struct NfSpectra {
    pub frequencies: Vec<f64>,
    pub faces: Vec<Face>,
}

pub(crate) struct NfRecorder {
    faces: Vec<Face>,
    frequencies: Vec<f64>,
    n: [usize; 3],
}

/// Keep lines `lo..=hi` at least `resolution` apart (always both ends).
fn thin(lines: &[f64], lo: usize, hi: usize, resolution: f64) -> Vec<usize> {
    let mut out = vec![lo];
    for i in lo + 1..hi {
        if lines[i] - lines[*out.last().unwrap()] >= resolution
            && lines[hi] - lines[i] >= resolution / 2.
        {
            out.push(i);
        }
    }
    if hi > lo {
        out.push(hi);
    }
    out
}

fn trapezoid(coords: &[f64]) -> Vec<f64> {
    let m = coords.len();
    (0..m)
        .map(|i| {
            let a = if i == 0 {
                coords[0]
            } else {
                (coords[i - 1] + coords[i]) / 2.
            };
            let b = if i + 1 == m {
                coords[m - 1]
            } else {
                (coords[i] + coords[i + 1]) / 2.
            };
            b - a
        })
        .collect()
}

impl NfRecorder {
    pub fn new(grid: &Grid, b: &NfBox, frequencies: &[f64]) -> Result<Self, String> {
        let n = grid.n();
        for a in 0..3 {
            if b.lo[a] < 1 || b.hi[a] + 1 >= n[a] || b.hi[a] <= b.lo[a] {
                return Err("NF2FF box must lie strictly inside the grid".into());
            }
        }
        let mut faces = Vec::new();
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let su = thin(&grid.lines[u], b.lo[u], b.hi[u], b.resolution);
            let sv = thin(&grid.lines[v], b.lo[v], b.hi[v], b.resolution);
            let cu: Vec<f64> = su.iter().map(|&i| grid.lines[u][i]).collect();
            let cv: Vec<f64> = sv.iter().map(|&i| grid.lines[v][i]).collect();
            let (wu, wv) = (trapezoid(&cu), trapezoid(&cv));
            for (normal, at) in [(-1., b.lo[axis]), (1., b.hi[axis])] {
                let mut nodes = Vec::new();
                let mut positions = Vec::new();
                let mut weights = Vec::new();
                for (a, &iu) in su.iter().enumerate() {
                    for (c, &iv) in sv.iter().enumerate() {
                        let mut node = [0; 3];
                        node[axis] = at;
                        node[u] = iu;
                        node[v] = iv;
                        nodes.push(node);
                        positions.push([
                            grid.lines[0][node[0]],
                            grid.lines[1][node[1]],
                            grid.lines[2][node[2]],
                        ]);
                        weights.push(wu[a] * wv[c]);
                    }
                }
                let empty = vec![vec![[C64::default(); 3]; nodes.len()]; frequencies.len()];
                faces.push(Face {
                    axis,
                    normal,
                    nodes,
                    positions,
                    weights,
                    e: empty.clone(),
                    h: empty,
                });
            }
        }
        Ok(Self {
            faces,
            frequencies: frequencies.to_vec(),
            n,
        })
    }

    fn record(&mut self, fields: &Fields, electric: bool, t: f64, delta: f64) {
        let n = self.n;
        let [_, ny, nz] = n;
        let strides = [ny * nz, nz, 1];
        let phases: Vec<C64> = self
            .frequencies
            .iter()
            .map(|f| {
                let w = 2. * PI * f * t;
                C64::new(2. * delta * w.cos(), -2. * delta * w.sin())
            })
            .collect();
        for face in &mut self.faces {
            let axis = face.axis;
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let target = if electric { &mut face.e } else { &mut face.h };
            // Interpolate the two tangential components to each node.
            let values: Vec<[f64; 2]> = face
                .nodes
                .par_iter()
                .map(|node| {
                    let g = node[0] * strides[0] + node[1] * strides[1] + node[2] * strides[2];
                    let mut out = [0.; 2];
                    for (slot, c) in [u, v].into_iter().enumerate() {
                        out[slot] = if electric {
                            // E_c lies on the edge from the node along c.
                            let f = &fields.e[c];
                            let mut s = 0.;
                            let mut m = 0.;
                            if node[c] + 1 < n[c] {
                                s += f[g] as f64;
                                m += 1.;
                            }
                            if node[c] >= 1 {
                                s += f[g - strides[c]] as f64;
                                m += 1.;
                            }
                            s / m
                        } else {
                            // H_c lies at the centre of the face normal to c.
                            let f = &fields.h[c];
                            let (p, q) = ((c + 1) % 3, (c + 2) % 3);
                            let mut s = 0.;
                            for dp in 0..2 {
                                for dq in 0..2 {
                                    let gp = g - dp * strides[p] - dq * strides[q];
                                    s += f[gp] as f64;
                                }
                            }
                            s / 4.
                        };
                    }
                    out
                })
                .collect();
            for (fi, phase) in phases.iter().enumerate() {
                let acc = &mut target[fi];
                for (node, val) in values.iter().enumerate() {
                    for (slot, c) in [u, v].into_iter().enumerate() {
                        let a = &mut acc[node][c];
                        a.re += val[slot] * phase.re;
                        a.im += val[slot] * phase.im;
                    }
                }
            }
        }
    }

    pub fn record_e(&mut self, fields: &Fields, t: f64, delta: f64) {
        self.record(fields, true, t, delta);
    }
    pub fn record_h(&mut self, fields: &Fields, t: f64, delta: f64) {
        self.record(fields, false, t, delta);
    }
    pub fn finish(self) -> NfSpectra {
        NfSpectra {
            frequencies: self.frequencies,
            faces: self.faces,
        }
    }
}

fn cross(a: [C64; 3], b: [C64; 3]) -> [C64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The far field at one frequency on a θ × φ grid (radians), at `radius`
/// metres from `center`.
#[derive(Clone, Debug)]
pub struct FarField {
    pub e_theta: Vec<Vec<C64>>,
    pub e_phi: Vec<Vec<C64>>,
    /// |E| (peak phasor amplitude), V/m.
    pub e_norm: Vec<Vec<f64>>,
    /// Poynting flux through the recording surface, W.
    pub radiated_power: f64,
}

impl NfSpectra {
    pub fn radiated_power(&self, fi: usize) -> f64 {
        let mut total = 0.;
        for face in &self.faces {
            for (k, w) in face.weights.iter().enumerate() {
                let e = face.e[fi][k];
                let h = face.h[fi][k];
                let hc = [h[0].conj(), h[1].conj(), h[2].conj()];
                let s = cross(e, hc);
                total += 0.5 * w * face.normal * s[face.axis].re;
            }
        }
        total
    }

    pub fn far_field(
        &self,
        fi: usize,
        theta: &[f64],
        phi: &[f64],
        radius: f64,
        center: [f64; 3],
    ) -> FarField {
        let f = self.frequencies[fi];
        let k = 2. * PI * f / C0;
        let angles: Vec<(usize, usize)> = (0..theta.len())
            .flat_map(|t| (0..phi.len()).map(move |p| (t, p)))
            .collect();
        let values: Vec<(C64, C64)> = angles
            .par_iter()
            .map(|&(ti, pi)| {
                let (st, ct) = theta[ti].sin_cos();
                let (sp, cp) = phi[pi].sin_cos();
                let r_hat = [st * cp, st * sp, ct];
                let mut nv = [C64::default(); 3];
                let mut lv = [C64::default(); 3];
                for face in &self.faces {
                    let mut normal = [C64::default(); 3];
                    normal[face.axis] = C64::new(face.normal, 0.);
                    for (node, w) in face.weights.iter().enumerate() {
                        let p = face.positions[node];
                        let rp = (p[0] - center[0]) * r_hat[0]
                            + (p[1] - center[1]) * r_hat[1]
                            + (p[2] - center[2]) * r_hat[2];
                        let (s, c) = (k * rp).sin_cos();
                        let phase = C64::new(c * w, s * w);
                        let j = cross(normal, face.h[fi][node]);
                        let m = cross(normal, face.e[fi][node]);
                        for a in 0..3 {
                            nv[a] = nv[a] + j[a] * phase;
                            lv[a] = lv[a] - m[a] * phase;
                        }
                    }
                }
                let proj_theta = |v: [C64; 3]| v[0] * (ct * cp) + v[1] * (ct * sp) - v[2] * st;
                let proj_phi = |v: [C64; 3]| v[1] * cp - v[0] * sp;
                let (n_t, n_p, l_t, l_p) =
                    (proj_theta(nv), proj_phi(nv), proj_theta(lv), proj_phi(lv));
                let (s, c) = (k * radius).sin_cos();
                let common = C64::new(c, -s) * (k / (4. * PI * radius));
                let minus_j = C64::new(0., -1.);
                let plus_j = C64::new(0., 1.);
                let e_t = minus_j * common * (l_p + n_t * Z0);
                let e_p = plus_j * common * (l_t - n_p * Z0);
                (e_t, e_p)
            })
            .collect();
        let mut e_theta = vec![vec![C64::default(); phi.len()]; theta.len()];
        let mut e_phi = e_theta.clone();
        let mut e_norm = vec![vec![0.; phi.len()]; theta.len()];
        for (&(t, p), (a, b)) in angles.iter().zip(values) {
            e_theta[t][p] = a;
            e_phi[t][p] = b;
            e_norm[t][p] = (a.norm_sqr() + b.norm_sqr()).sqrt();
        }
        FarField {
            e_theta,
            e_phi,
            e_norm,
            radiated_power: self.radiated_power(fi),
        }
    }
}
