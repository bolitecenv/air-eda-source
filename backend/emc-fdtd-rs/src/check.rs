//! A solver self-check with a known answer: a thin centre-fed half-wave
//! dipole (input resistance about 70 Ω at resonance, the sinusoidal-current
//! directivity, a null on its axis, and conserved power). The packaged
//! analysis application and the analysis worker run it before use.
use crate::grid::Grid;
use crate::nf2ff::NfBox;
use crate::solver::{run, Gauss, Port, Setup, C0, VACUUM, Z0};
use serde_json::{json, Value};
use std::f64::consts::PI;

/// Uniform `h` over [-core, core], growing by 1.3 up to `air` until `reach`,
/// then nine cells of the last size (eight PML cells and one spacer).
fn axis(core: f64, h: f64, air: f64, reach: f64) -> Vec<f64> {
    let m = (core / h).round() as i64;
    let mut pos: Vec<f64> = (0..=m).map(|i| i as f64 * h).collect();
    let mut step = h;
    while *pos.last().unwrap() < reach {
        step = (step * 1.3).min(air);
        pos.push(pos.last().unwrap() + step);
    }
    for _ in 0..9 {
        pos.push(pos.last().unwrap() + step);
    }
    let mut out: Vec<f64> = pos.iter().skip(1).rev().map(|v| -v).collect();
    out.extend(pos);
    out
}

pub struct Dipole {
    pub impedance: Vec<(f64, f64, f64)>,
    pub directivity_broadside: Vec<f64>,
    pub null_ratio_db: Vec<f64>,
    pub pattern_vs_flux: Vec<f64>,
    pub accepted_vs_radiated: Vec<f64>,
}

/// A centre-fed z dipole of `length` (m) on a uniform `h` grid near the wire.
pub fn dipole(length: f64, h: f64, freqs: &[f64], threads: usize) -> Result<Dipole, String> {
    let x = axis(4. * h, h, 6e-3, 30e-3);
    let y = x.clone();
    // z nodes at multiples of h so the feed edge spans [0, h].
    let z = axis(length / 2. + 4. * h, h, 6e-3, length / 2. + 30e-3);
    let grid = Grid::new(x, y, z)?;
    let n = grid.n();
    let i0 = grid.nearest(0, 0.);
    let j0 = grid.nearest(1, 0.);
    let k0 = grid.nearest(2, 0.);
    let mut pec = [
        vec![false; grid.len()],
        vec![false; grid.len()],
        vec![false; grid.len()],
    ];
    for k in 0..n[2] - 1 {
        let (a, b) = (grid.lines[2][k], grid.lines[2][k + 1]);
        let mid = (a + b) / 2. - h / 2.;
        if k != k0 && mid.abs() < length / 2. {
            pec[2][grid.index(i0, j0, k)] = true;
        }
    }
    let cells = grid.cells();
    let setup = Setup {
        materials: vec![VACUUM],
        cell_material: vec![0; cells],
        pec,
        load: None,
        field_nodes: vec![],
        port: Port {
            x: [i0, i0],
            y: [j0, j0],
            reference: k0,
            signal: k0 + 1,
            resistance: 50.,
            current_planes: vec![(k0, 1.)],
        },
        excitation: Gauss { f0: 3e9, fc: 1.5e9 },
        pml: 8,
        max_steps: 40_000,
        end_criteria: 1e-5,
        frequencies: freqs.to_vec(),
        nf2ff: Some(NfBox {
            lo: [9, 9, 9],
            hi: [n[0] - 10, n[1] - 10, n[2] - 10],
            resolution: 2e-3,
        }),
        threads,
        grid,
    };
    let out = run(&setup, &mut |_| true)?;
    if !out.decayed {
        return Err(format!("energy did not decay in {} steps", out.steps));
    }
    let nf = out.nf2ff.as_ref().ok_or("no near field")?;
    let theta: Vec<f64> = (0..=36).map(|t| (t as f64 * 5.).to_radians()).collect();
    let phi: Vec<f64> = (0..36).map(|p| (p as f64 * 10.).to_radians()).collect();
    let r = 10.;
    let mut result = Dipole {
        impedance: vec![],
        directivity_broadside: vec![],
        null_ratio_db: vec![],
        pattern_vs_flux: vec![],
        accepted_vs_radiated: vec![],
    };
    for (fi, f) in freqs.iter().enumerate() {
        let z = out.voltage[fi] / out.current[fi];
        result.impedance.push((*f, z.re, z.im));
        let ff = nf.far_field(fi, &theta, &phi, r, [0., 0., 0.]);
        let prad = ff.radiated_power;
        let u = |e: f64| e * e / (2. * Z0) * r * r;
        let d = 4. * PI * u(ff.e_norm[18][0]) / prad;
        result.directivity_broadside.push(10. * d.log10());
        result
            .null_ratio_db
            .push(20. * (ff.e_norm[0][0] / ff.e_norm[18][0]).log10());
        let mut integral = 0.;
        for t in 0..theta.len() - 1 {
            for p in 0..phi.len() {
                let mid = |a: f64, b: f64| (a + b) / 2.;
                let e = mid(u(ff.e_norm[t][p]), u(ff.e_norm[t + 1][p]));
                integral += e
                    * mid(theta[t], theta[t + 1]).sin()
                    * (theta[t + 1] - theta[t])
                    * (2. * PI / phi.len() as f64);
            }
        }
        result.pattern_vs_flux.push(integral / prad);
        let accepted = 0.5 * (out.voltage[fi] * out.current[fi].conj()).re;
        result.accepted_vs_radiated.push(prad / accepted);
    }
    Ok(result)
}

/// Broadside directivity (dBi) of a thin dipole `l` wavelengths long with a
/// sinusoidal current: F(θ) = (cos(πl·cosθ) − cos(πl)) / sinθ.
pub fn dipole_directivity_db(l: f64) -> f64 {
    let f = |t: f64| ((PI * l * t.cos()).cos() - (PI * l).cos()) / t.sin();
    let steps = 20000;
    let mut integral = 0.;
    for i in 0..steps {
        let t = (i as f64 + 0.5) * PI / steps as f64;
        integral += f(t).powi(2) * t.sin() * PI / steps as f64;
    }
    10. * (2. * f(PI / 2.).powi(2) / integral).log10()
}

/// Run the dipole check; errors describe the first failed expectation.
pub fn self_check(threads: usize) -> Result<Value, String> {
    let started = std::time::Instant::now();
    let length = 48e-3;
    let freqs: Vec<f64> = (0..9).map(|i| 2.6e9 + i as f64 * 0.1e9).collect();
    let d = dipole(length, 1e-3, &freqs, threads)?;
    let k = d
        .impedance
        .windows(2)
        .position(|w| w[0].2 < 0. && w[1].2 >= 0.)
        .ok_or("no resonance in the sweep")?;
    let (f, r, _) = d.impedance[k];
    let electrical = length / (C0 / f);
    if !(0.44..0.5).contains(&electrical) || !(60.0..85.).contains(&r) {
        return Err(format!(
            "dipole resonance {electrical:.3} λ, {r:.1} Ω outside 0.44–0.5 λ, 60–85 Ω"
        ));
    }
    let mut worst = 0f64;
    for i in 0..freqs.len() {
        let theory = dipole_directivity_db(length / (C0 / freqs[i]));
        worst = worst.max((d.directivity_broadside[i] - theory).abs());
        if d.null_ratio_db[i] > -25.
            || (d.accepted_vs_radiated[i] - 1.).abs() > 0.03
            || (d.pattern_vs_flux[i] - 1.).abs() > 0.02
        {
            return Err(format!(
                "dipole at {} GHz: axis {:.1} dB, flux/accepted {:.3}, pattern/flux {:.3}",
                freqs[i] / 1e9,
                d.null_ratio_db[i],
                d.accepted_vs_radiated[i],
                d.pattern_vs_flux[i]
            ));
        }
    }
    if worst > 0.12 {
        return Err(format!(
            "dipole directivity differs from theory by {worst:.3} dB"
        ));
    }
    Ok(
        json!({"engine":crate::ENGINE,"build":crate::BUILD,"resonance_wavelengths":electrical,"resistance_ohm":r,
              "max_directivity_error_db":worst,"seconds":started.elapsed().as_secs_f64()}),
    )
}
