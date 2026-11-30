//! One bare-PCB radiation solve, from the adapter's model to the result the
//! web editor reads (ported from the former `openems_radiation.py`, same
//! schema). Never an EMC compliance verdict.
use crate::geometry::{self, Poly, Ring, Scan};
use crate::grid::Grid;
use crate::mesh::{self, MeshInput};
use crate::nf2ff::NfBox;
use crate::solver::{self, Gauss, Material, Port, Progress, Setup, C0, VACUUM, Z0};
use crate::topology::{self, PcbAxes};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::f64::consts::PI;
use std::time::Instant;

pub const MAX_CELLS: usize = 12_000_000;
pub const MODEL: &str = "bare-pcb-pec-fdtd-nf2ff-v1";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Layer {
    pub layer: String,
    pub z_mm: f64,
    #[serde(default)]
    pub copper_um: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dielectric {
    pub epsilon_r: f64,
    pub conductivity_s_m: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PortSpec {
    pub signal_net: String,
    pub reference_net: String,
    pub signal_layer: String,
    pub reference_layer: String,
    pub x_mm: f64,
    pub y_mm: f64,
    pub resistance_ohm: f64,
    pub incident_power_w: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aperture_mm: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeshConvergence {
    pub enabled: bool,
    pub max_levels: u32,
    pub refinement_factor: f64,
    #[serde(default = "default_budget")]
    pub time_budget_seconds: u32,
}

fn default_budget() -> u32 {
    1800
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Parameters {
    pub layers: Vec<Layer>,
    pub dielectrics: Vec<Dielectric>,
    pub port: PortSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_xy_mm: Option<[f64; 2]>,
    pub frequencies_mhz: Vec<f64>,
    pub mesh_step_mm: f64,
    pub air_padding_mm: f64,
    pub distance_m: f64,
    pub angular_step_deg: u32,
    pub max_timesteps: u32,
    pub end_criteria: f64,
    pub via_plating_um: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh_convergence: Option<MeshConvergence>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeshFeature {
    pub id: String,
    pub bounds_mm: [f64; 4],
    pub max_step_mm: [f64; 2],
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MeshStudy {
    pub scale: f64,
    pub base_step_mm: f64,
}

pub type Triangle = [[f64; 2]; 3];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Model {
    pub parameters: Parameters,
    pub substrate: Vec<Triangle>,
    pub copper: Vec<Vec<Triangle>>,
    pub barrels: Vec<Triangle>,
    pub bbox_mm: [f64; 4],
    pub minimum_trace_or_drill_mm: f64,
    #[serde(default)]
    pub mesh_features: Vec<MeshFeature>,
    #[serde(
        rename = "_mesh_study",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub mesh_study: Option<MeshStudy>,
}

/// Why a solve stopped short; mirrors the former `error_kind` values.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub reason: &'static str,
    pub detail: String,
}

impl Failure {
    fn new(reason: &'static str, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
        }
    }
}

impl From<&str> for Failure {
    fn from(detail: &str) -> Self {
        Self::from(detail.to_string())
    }
}

impl From<String> for Failure {
    fn from(detail: String) -> Self {
        let reason = if detail.contains("FDTD grid has") {
            "mesh_limit"
        } else {
            "solver_failed"
        };
        Self { reason, detail }
    }
}

pub struct Geometry {
    pub substrate: Vec<Poly>,
    pub copper: Vec<Vec<Poly>>,
    pub barrels: Vec<Poly>,
}

fn compact(triangles: &[Triangle]) -> Result<(Vec<Poly>, Value), String> {
    if triangles.len() > 50000 {
        return Err("EMC geometry exceeds 50000 triangles".into());
    }
    if triangles.iter().flatten().flatten().any(|v| !v.is_finite()) {
        return Err("invalid EMC input polygon".into());
    }
    let rings: Vec<Ring> = triangles
        .iter()
        .filter(|t| geometry::ring_area(&t.to_vec()).abs() > 0.)
        .map(|t| t.to_vec())
        .collect();
    let polys = geometry::union(&rings);
    let area = geometry::total_area(&polys);
    let input: f64 = rings.iter().map(|r| geometry::ring_area(r).abs()).sum();
    Ok((
        polys.clone(),
        json!({"method":"union","input_triangles":triangles.len(),"output_polygons":polys.len(),"area_mm2":area,"triangle_area_mm2":input}),
    ))
}

pub fn geometry(model: &Model) -> Result<(Geometry, Value), String> {
    let (substrate, ss) = compact(&model.substrate)?;
    let mut copper = Vec::new();
    let mut cs = Vec::new();
    for layer in &model.copper {
        let (p, s) = compact(layer)?;
        copper.push(p);
        cs.push(s);
    }
    let (barrels, bs) = compact(&model.barrels)?;
    Ok((
        Geometry {
            substrate,
            copper,
            barrels,
        },
        json!({"substrate":ss,"copper":cs,"barrels":bs}),
    ))
}

fn normalized_far_field(
    e_peak: &[Vec<f64>],
    prad: f64,
    pinc: f64,
    pacc: f64,
    requested: f64,
) -> Result<(Vec<Vec<f64>>, f64, f64), String> {
    if !(prad.is_finite() && pinc.is_finite() && pacc.is_finite())
        || pinc <= 0.
        || prad <= 0.
        || pacc <= 0.
    {
        return Err(
            "invalid/zero excitation, accepted or radiated power; check port and run duration"
                .into(),
        );
    }
    let scale = requested / pinc;
    let k = (scale / 2.).sqrt();
    let rms: Vec<Vec<f64>> = e_peak
        .iter()
        .map(|row| row.iter().map(|v| v * k).collect())
        .collect();
    if rms.iter().flatten().any(|v| !v.is_finite()) {
        return Err("nonfinite far field".into());
    }
    Ok((rms, prad * scale, pacc * scale))
}

/// Progress reported while the time loop runs.
#[derive(Clone, Debug)]
pub struct StageInfo {
    pub info: Value,
}

pub struct Options<'a> {
    pub threads: usize,
    pub deadline: Option<Instant>,
    pub progress: &'a mut (dyn FnMut(&Value) + Send),
    pub solver_build: String,
}

/// Run one mesh. Errors carry the former `error_kind` reasons.
pub fn solve(model: &Model, options: &mut Options) -> Result<Value, Failure> {
    let started = Instant::now();
    let (geo, geometry_stats) = geometry(model)?;
    let geometry_seconds = started.elapsed().as_secs_f64();
    let p = &model.parameters;
    let q = &p.port;
    let freq: Vec<f64> = p.frequencies_mhz.iter().map(|f| f * 1e6).collect();
    if freq.is_empty() {
        return Err(Failure::new("solver_failed", "no frequencies"));
    }
    let (fmin, fmax) = (freq[0], freq[freq.len() - 1]);
    let layers = &p.layers;
    let mut z: Vec<f64> = layers.iter().map(|l| -l.z_mm).collect();
    let mid = (z[0] + z[z.len() - 1]) / 2.;
    for v in &mut z {
        *v -= mid;
    }
    let b = model.bbox_mm;
    let origin = [(b[0] + b[2]) / 2., (b[1] + b[3]) / 2.];
    let h = p.mesh_step_mm;
    let padding = p.air_padding_mm;
    let study = model.mesh_study.as_ref();
    let scale = study.map_or(1., |s| s.scale);
    let base_h = study.map_or(h, |s| s.base_step_mm);
    let wavelength_mm = C0 / fmax * 1e3;
    let eps_max = p.dielectrics.iter().map(|d| d.epsilon_r).fold(1., f64::max);
    if h > wavelength_mm / eps_max.sqrt() / 15. {
        return Err(Failure::new(
            "solver_failed",
            "mesh must resolve the shortest dielectric wavelength with at least 15 cells",
        ));
    }
    if padding < f64::max(5. * h, wavelength_mm / 8.) {
        return Err(Failure::new(
            "solver_failed",
            "air padding must be >= max(5 mesh steps, shortest free-space wavelength / 8)",
        ));
    }
    let diagonal_m =
        ((b[2] - b[0]).powi(2) + (b[3] - b[1]).powi(2) + (z[0] - z[z.len() - 1]).powi(2)).sqrt()
            / 1000.;
    let far_min = diagonal_m
        .max(2. * diagonal_m * diagonal_m / (C0 / fmax))
        .max(C0 / fmin / (2. * PI));
    if p.output_xy_mm.is_none() && p.distance_m < far_min {
        return Err(Failure::new(
            "solver_failed",
            format!(
                "observation distance is outside the far-zone model; use at least {far_min:.4} m"
            ),
        ));
    }
    let si = layers
        .iter()
        .position(|l| l.layer == q.signal_layer)
        .ok_or("unknown signal layer")?;
    let ri = layers
        .iter()
        .position(|l| l.layer == q.reference_layer)
        .ok_or("unknown reference layer")?;
    let port_xy = [q.x_mm - origin[0], -(q.y_mm - origin[1])];
    if let Some([x, y]) = p.output_xy_mm {
        let a = q
            .aperture_mm
            .ok_or("two-port analysis requires a finite aperture")?;
        if !x.is_finite() || !y.is_finite() || (x - q.x_mm).abs().max((y - q.y_mm).abs()) <= a {
            return Err("invalid or overlapping output port".into());
        }
    }
    let port_model = mesh::aperture_geometry(&geo.copper, &geo.barrels, q, &z, si, ri)?;
    if let Some(a) = q.aperture_mm {
        if a.max((z[si] - z[ri]).abs()) > wavelength_mm / eps_max.sqrt() / 10. {
            return Err(Failure::new(
                "solver_failed",
                "lumped feed dimensions exceed one tenth of the dielectric wavelength",
            ));
        }
    }
    // Excitation: centred on the band, wide enough to cover it.
    let f0 = (fmin + fmax) / 2.;
    let fc = ((fmax - fmin) * 0.75).max(f0 * 0.025);
    let spectrum =
        |f: f64| (-(1.5 * (f - f0) / fc).powi(2)).exp() + (-(1.5 * (f + f0) / fc).powi(2)).exp();
    let peak = freq
        .iter()
        .map(|&f| spectrum(f))
        .fold(spectrum(f0), f64::max);
    let relative_power = freq
        .iter()
        .map(|&f| spectrum(f) / peak)
        .fold(f64::INFINITY, f64::min)
        .powi(2);
    let effective_end = p.end_criteria * relative_power;
    // XY mesh.
    let features: Vec<(String, [f64; 4], [f64; 2])> = model
        .mesh_features
        .iter()
        .map(|f| (f.id.clone(), f.bounds_mm, f.max_step_mm))
        .collect();
    let (xy, feature_check) = mesh::mesh_xy(
        &MeshInput {
            bbox: b,
            origin,
            features: &features,
            copper: &geo.copper,
            aperture: q.aperture_mm,
            port_xy,
            output_xy: p.output_xy_mm.map(|[x, y]| [x - origin[0], origin[1] - y]),
        },
        h,
        base_h,
        scale,
    )?;
    let [x, y] = xy;
    // Z: each dielectric gap evenly subdivided.
    let mut zz = Vec::new();
    let mut dielectric_cells = Vec::new();
    for w in z.windows(2) {
        let (a, c) = (w[0], w[1]);
        let cells = ((12f64).max(((a - c) / base_h).ceil()) * scale).ceil() as usize;
        dielectric_cells.push(cells);
        for i in 0..=cells {
            zz.push(c + (a - c) * i as f64 / cells as f64);
        }
    }
    let mut zz_sorted = zz.clone();
    zz_sorted.sort_by(|a, b| a.total_cmp(b));
    zz_sorted.dedup();
    let zz_min_step = zz_sorted
        .windows(2)
        .map(|w| w[1] - w[0])
        .fold(f64::INFINITY, f64::min);
    let (axes, nf_start, nf_stop): ([Vec<f64>; 3], Option<[f64; 3]>, Option<[f64; 3]>) = if study
        .is_some()
    {
        let cores = [x.clone(), y.clone(), zz.clone()];
        let axes =
            std::array::from_fn(|i| mesh::bounded_air(&cores[i], padding, wavelength_mm, scale));
        let lo = |c: &Vec<f64>| c.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = |c: &Vec<f64>| c.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        (
            axes,
            Some(std::array::from_fn(|i| lo(&cores[i]) - padding / 2.)),
            Some(std::array::from_fn(|i| hi(&cores[i]) + padding / 2.)),
        )
    } else {
        (
            [
                mesh::air(&x, padding, h, wavelength_mm / 20.),
                mesh::air(&y, padding, h, wavelength_mm / 20.),
                mesh::air(&zz_sorted, padding, h.min(zz_min_step), wavelength_mm / 20.),
            ],
            None,
            None,
        )
    };
    let min_step = axes
        .iter()
        .flat_map(|a| a.windows(2).map(|w| w[1] - w[0]))
        .fold(f64::INFINITY, f64::min);
    if min_step < 1e-5 {
        return Err(Failure::new(
            "solver_failed",
            "near-coincident mesh anchors; change mesh step to avoid a degenerate CFL timestep",
        ));
    }
    let cells: usize = axes.iter().map(Vec::len).product();
    if cells > MAX_CELLS {
        return Err(Failure::new(
            "mesh_limit",
            format!("FDTD grid has {cells} cells (limit {MAX_CELLS}); adjust mesh or frequency/air padding"),
        ));
    }
    // Conductors on the grid, and the connectivity audit.
    let pcb = PcbAxes {
        x: axes[0].iter().map(|v| v + origin[0]).collect(),
        y: axes[1].iter().map(|v| origin[1] - v).collect(),
        z: axes[2].clone(),
    };
    let conductors = topology::conductors(&geo.copper, &geo.barrels, &z, &pcb)?;
    let topology = topology::audit(&conductors, &pcb, &axes, port_xy, &z, (si, ri));
    if topology["resolved"] != true {
        return Err(Failure::new(
            "mesh_topology",
            format!("PEC mesh changes conductor connectivity: {topology}"),
        ));
    }
    // Port.
    let half = q.aperture_mm.map_or(0., |a| a / 2.);
    let start = [port_xy[0] - half, port_xy[1] - half, z[ri]];
    let stop = [port_xy[0] + half, port_xy[1] + half, z[si]];
    let (contours, px, py, planes) = mesh::current_contours(&axes, start, stop)?;
    let port_sampling = if q.aperture_mm.is_some() {
        json!({"method":"enclosing-dual-contour-midplane-v1","contours":contours,"physical_midplane_mm":(start[2]+stop[2])/2.})
    } else {
        Value::Null
    };
    let grid = Grid::new(
        axes[0].iter().map(|v| v * 1e-3).collect(),
        axes[1].iter().map(|v| v * 1e-3).collect(),
        axes[2].iter().map(|v| v * 1e-3).collect(),
    )?;
    let n = grid.n();
    let nearest_z = |v: f64| grid.nearest(2, v * 1e-3);
    let port = Port {
        x: px,
        y: py,
        reference: nearest_z(z[ri]),
        signal: nearest_z(z[si]),
        resistance: q.resistance_ohm,
        current_planes: planes,
    };
    // The passive port has the same reference impedance and contact dimensions.
    let mut field_nodes = Vec::new();
    let mut field_x = Vec::new();
    let mut field_y = Vec::new();
    let mut field_depth_mm = 0.;
    let load = if let Some([x_mm, y_mm]) = p.output_xy_mm {
        let spec = PortSpec {
            x_mm,
            y_mm,
            ..q.clone()
        };
        mesh::aperture_geometry(&geo.copper, &geo.barrels, &spec, &z, si, ri)?;
        let xy = [x_mm - origin[0], origin[1] - y_mm];
        let (_, x, y, current_planes) = mesh::current_contours(
            &axes,
            [xy[0] - half, xy[1] - half, z[ri]],
            [xy[0] + half, xy[1] + half, z[si]],
        )?;
        let audit = topology::audit(&conductors, &pcb, &axes, xy, &z, (si, ri));
        if audit["resolved"] != true {
            return Err(Failure::new(
                "mesh_topology",
                format!("output port: {audit}"),
            ));
        }
        // Record the normal field at native Ez edges nearest the dielectric midplane.
        let midpoint = (z[si] + z[ri]) * 0.5;
        let k = axes[2]
            .windows(2)
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                ((a[0] + a[1]) * 0.5 - midpoint)
                    .abs()
                    .total_cmp(&((b[0] + b[1]) * 0.5 - midpoint).abs())
            })
            .unwrap()
            .0;
        field_depth_mm = z[0] - (axes[2][k] + axes[2][k + 1]) * 0.5;
        let sample_axis = |a: &[f64], lo: f64, hi: f64| -> Vec<usize> {
            let indices: Vec<_> = (0..a.len()).filter(|&i| a[i] >= lo && a[i] <= hi).collect();
            let stride = indices.len().div_ceil(64).max(1);
            indices.into_iter().step_by(stride).collect()
        };
        let xs = sample_axis(&pcb.x, b[0], b[2]);
        let mut ys = sample_axis(&pcb.y, b[1], b[3]);
        ys.reverse();
        field_x = xs.iter().map(|&i| pcb.x[i]).collect();
        field_y = ys.iter().map(|&j| pcb.y[j]).collect();
        for &j in &ys {
            for &i in &xs {
                field_nodes.push(grid.index(i, j, k));
            }
        }
        Some(Port {
            x,
            y,
            reference: port.reference,
            signal: port.signal,
            resistance: port.resistance,
            current_planes,
        })
    } else {
        None
    };
    // Materials: one per dielectric gap over the substrate outline.
    let mut materials = vec![VACUUM];
    for d in &p.dielectrics {
        materials.push(Material {
            eps_r: d.epsilon_r,
            kappa: d.conductivity_s_m,
        });
    }
    let mut cell_material = vec![0u8; grid.cells()];
    let substrate = Scan::new(&geo.substrate);
    let (xm, ym, zm) = (grid.mids(0), grid.mids(1), grid.mids(2));
    for (j, &yv) in ym.iter().enumerate() {
        let intervals = substrate.intervals(origin[1] - yv * 1e3);
        if intervals.is_empty() {
            continue;
        }
        for (i, &xv) in xm.iter().enumerate() {
            if !geometry::inside(&intervals, origin[0] + xv * 1e3) {
                continue;
            }
            for (k, &zv) in zm.iter().enumerate() {
                let zv = zv * 1e3;
                if let Some(d) = (0..z.len() - 1).find(|&d| zv > z[d + 1] && zv < z[d]) {
                    cell_material[(i * (n[1] - 1) + j) * (n[2] - 1) + k] = (d + 1) as u8;
                }
            }
        }
    }
    let mut pec = [
        vec![false; grid.len()],
        vec![false; grid.len()],
        vec![false; grid.len()],
    ];
    for edges in &conductors.edges {
        for &(axis, node) in edges {
            pec[axis][node] = true;
        }
    }
    let nf_resolution = h.min(wavelength_mm / 40.);
    let nf_box = match (nf_start, nf_stop) {
        (Some(a), Some(bb)) => NfBox {
            lo: std::array::from_fn(|i| grid.nearest(i, a[i] * 1e-3)),
            hi: std::array::from_fn(|i| grid.nearest(i, bb[i] * 1e-3)),
            resolution: nf_resolution * 1e-3,
        },
        _ => NfBox {
            lo: [9, 9, 9],
            hi: [n[0] - 10, n[1] - 10, n[2] - 10],
            resolution: nf_resolution * 1e-3,
        },
    };
    let setup = Setup {
        grid,
        materials,
        cell_material,
        pec,
        port,
        load,
        field_nodes,
        excitation: Gauss { f0, fc },
        pml: 8,
        max_steps: p.max_timesteps as usize,
        end_criteria: effective_end,
        frequencies: freq.clone(),
        nf2ff: p.output_xy_mm.is_none().then_some(nf_box),
        threads: options.threads,
    };
    let axis_lines: Vec<usize> = axes.iter().map(Vec::len).collect();
    let mut stage = json!({"phase":"operator","cells":cells,"axis_lines":axis_lines,"min_step_mm":min_step,
        "target_energy_db":10.*effective_end.log10(),"max_timesteps":p.max_timesteps,"feature_resolution":feature_check,
        "topology_check":topology,"port_model":port_model,"port_sampling":port_sampling,"geometry_compaction":geometry_stats});
    (options.progress)(&stage);
    let native_started = Instant::now();
    let deadline = options.deadline;
    let progress = &mut *options.progress;
    let mut on_step = |s: Progress| -> bool {
        stage["phase"] = json!("time_domain");
        stage["actual_timesteps"] = json!(s.step);
        stage["last_energy_db"] = json!(s.energy_db);
        stage["elapsed_seconds"] =
            json!((native_started.elapsed().as_secs_f64() * 10.).round() / 10.);
        progress(&stage);
        deadline.is_none_or(|d| Instant::now() < d)
    };
    let outcome = match solver::run(&setup, &mut on_step) {
        Ok(o) => o,
        Err(e) if e == "stopped" => {
            return Err(Failure::new(
                "time_limit",
                "automatic mesh study reached its wall-time budget",
            ))
        }
        Err(e) => return Err(Failure::new("solver_failed", e)),
    };
    stage["phase"] = json!(if p.output_xy_mm.is_some() {
        "two_port"
    } else {
        "far_field"
    });
    (options.progress)(&stage);
    let step = p.angular_step_deg as f64;
    let theta: Vec<f64> = (0..)
        .map(|i| i as f64 * step)
        .take_while(|&t| t < 181.)
        .collect();
    let phi: Vec<f64> = (0..)
        .map(|i| i as f64 * step)
        .take_while(|&t| t < 360.)
        .collect();
    let theta_r: Vec<f64> = theta.iter().map(|t| t.to_radians()).collect();
    let phi_r: Vec<f64> = phi.iter().map(|t| t.to_radians()).collect();
    let mut warnings: Vec<String> = vec![
        "Single mesh: convergence has not been established. Repeat with a finer mesh and larger air padding before using magnitudes.".into(),
        "Bare PCB only: no enclosure, cables, component internals, solder mask or automatic switching spectrum. Not an EMC compliance result.".into(),
        "Zero-thickness PEC copper; no copper/skin-effect loss. Plated holes are solid PEC at the outer barrel surface; internal hole fields are excluded.".into(),
    ];
    if port_model["resolved"] != true {
        warnings.push("Legacy point feed: effective dimensions change with the grid. Specify a finite aperture before mesh convergence.".into());
    }
    let features_resolved = if !model.mesh_features.is_empty() {
        feature_check["resolved"] == true
    } else {
        model.minimum_trace_or_drill_mm >= 2. * h
    };
    if !features_resolved {
        warnings.push("Mesh under-resolves some tracks or drills (<2 cells); they may disappear or connect incorrectly. Refine the mesh.".into());
    }
    let target_db = 10. * effective_end.log10();
    let decay_reached = outcome.decayed
        && outcome.steps < p.max_timesteps as usize
        && outcome
            .last_energy_db
            .is_some_and(|d| d <= target_db + 0.05);
    if !decay_reached {
        warnings.push("Time-domain energy decay not confirmed; increase maximum timesteps before trusting the spectrum.".into());
    }
    if p.output_xy_mm.is_some() {
        let mut samples = Vec::with_capacity(freq.len());
        for i in 0..freq.len() {
            let u = outcome.voltage[i];
            let a = (u + outcome.current[i] * q.resistance_ohm) * 0.5;
            if !a.abs().is_finite() || a.abs() < 1e-30 {
                return Err("insufficient incident spectrum".into());
            }
            let s11 = (u - a) / a;
            // Currents at both terminals point into the network. Both ports use
            // the same real Zref, so the power-wave sqrt(Zref) factors cancel.
            let b2 = (outcome.load_voltage[i] - outcome.load_current[i] * q.resistance_ohm) * 0.5;
            let s21 = b2 / a;
            let rms_scale = (q.incident_power_w * q.resistance_ohm).sqrt() / a.abs();
            let field: Vec<_> = outcome.field_ez[i]
                .iter()
                .map(|e| e.abs() * rms_scale)
                .collect();
            if !s11.abs().is_finite()
                || !s21.abs().is_finite()
                || field.iter().any(|e| !e.is_finite())
            {
                return Err("non-finite two-port spectrum".into());
            }
            samples.push(json!({"frequency_mhz":p.frequencies_mhz[i],
                "s11_real":s11.re,"s11_imag":s11.im,"s11_db":20.*s11.abs().max(1e-15).log10(),
                "s21_real":s21.re,"s21_imag":s21.im,"s21_db":20.*s21.abs().max(1e-15).log10(),
                "ez_rms_v_m":field}));
        }
        return Ok(
            json!({"status":"unverified","model":"bare-pcb-two-port-fdtd-v1","solver":crate::ENGINE,
            "solver_build":options.solver_build,"samples":samples,"warnings":warnings,
            "field_plane":{"x_mm":field_x,"y_mm":field_y,"depth_mm":field_depth_mm},
            "mesh":{"cells":cells,"min_step_mm":min_step},"convergence":{"energy_decay_confirmed":decay_reached,
            "actual_timesteps":outcome.steps,"last_energy_db":outcome.last_energy_db,"solver_log_tail":""}}),
        );
    }
    let nf = outcome.nf2ff.as_ref().ok_or("no near-field data")?;
    let r = p.distance_m;
    let mut samples = Vec::new();
    for (i, f) in freq.iter().enumerate() {
        let ff = nf.far_field(i, &theta_r, &phi_r, r, [0., 0., 0.]);
        let (u, cur) = (outcome.voltage[i], outcome.current[i]);
        let zref = q.resistance_ohm;
        let uf_inc = (u + cur * zref) * 0.5;
        let if_inc = (cur + u * (1. / zref)) * 0.5;
        let uf_ref = u - uf_inc;
        let pinc = 0.5 * (uf_inc * if_inc.conj()).re;
        let pacc = 0.5 * (u * cur.conj()).re;
        let (rms, prad, pacc) = normalized_far_field(
            &ff.e_norm,
            ff.radiated_power,
            pinc,
            pacc,
            q.incident_power_w,
        )?;
        let s11 = uf_ref / uf_inc;
        let (mut pt, mut pp, mut best) = (0, 0, f64::NEG_INFINITY);
        for (t, row) in rms.iter().enumerate() {
            for (k, v) in row.iter().enumerate() {
                if *v > best {
                    best = *v;
                    pt = t;
                    pp = k;
                }
            }
        }
        // Full-sphere angular integral as an independent normalization check.
        let ring: Vec<f64> = rms
            .iter()
            .zip(&theta_r)
            .map(|(row, t)| row.iter().map(|v| v * v).sum::<f64>() * t.sin())
            .collect();
        let mut trapz = 0.;
        for k in 1..ring.len() {
            trapz += (ring[k] + ring[k - 1]) / 2. * (theta_r[k] - theta_r[k - 1]);
        }
        let angular_power = trapz * step.to_radians() * r * r / Z0;
        let rel = (angular_power - prad).abs() / prad;
        if rel > 0.05 {
            warnings.push(format!(
                "{} MHz: angular power integral differs by >5%; refine angular sampling.",
                f / 1e6
            ));
        }
        if prad > pacc * 1.05 || pacc > q.incident_power_w * 1.01 {
            warnings.push(format!(
                "{} MHz: power balance/passivity fails; refine grid and duration.",
                f / 1e6
            ));
        }
        samples.push(json!({
            "frequency_mhz": f / 1e6, "incident_power_w": q.incident_power_w, "accepted_power_w": pacc,
            "radiated_power_w": prad, "radiation_efficiency": prad / pacc,
            "directivity_dbi": 10. * (4. * PI * r * r * best * best / (Z0 * prad)).log10(),
            "s11_real": s11.re, "s11_imag": s11.im, "s11_db": 20. * s11.abs().max(1e-15).log10(),
            "peak_e_rms_v_m": best, "peak_e_dbuv_m": 20. * (best.max(1e-30) / 1e-6).log10(),
            "peak_theta_deg": theta[pt], "peak_phi_deg": phi[pp], "e_rms_v_m": rms,
            "pattern_integral_w": angular_power, "pattern_power_relative_error": rel,
        }));
    }
    let log = format!(
        "{}: {} timesteps of {:.4e} s, last energy {} dB (target {:.2} dB), {} threads",
        crate::ENGINE,
        outcome.steps,
        outcome.timestep,
        outcome
            .last_energy_db
            .map_or("n/a".into(), |d| format!("{d:.2}")),
        target_db,
        options.threads
    );
    let domain: Vec<[f64; 2]> = axes.iter().map(|a| [a[0], a[a.len() - 1]]).collect();
    Ok(json!({
        "status":"unverified","solver":crate::ENGINE,"solver_build":options.solver_build,"model":MODEL,
        "distance_m":r,"minimum_far_zone_m":far_min,"theta_deg":theta,"phi_deg":phi,"samples":samples,"warnings":warnings,
        "manufacturing_release":false,"compliance_assessed":false,
        "coordinates":{"origin_pcb_mm":origin,"x":"+PCB X","y":"-PCB Y","z":"front normal","theta":"from +Z","phi":"from +X toward +Y"},
        "geometry_compaction":stage["geometry_compaction"],"geometry_seconds":geometry_seconds,
        "native_seconds":native_started.elapsed().as_secs_f64(),"nf2ff_resolution_mm":nf_resolution,
        "excitation":{"type":"gaussian","center_frequency_hz":f0,"cutoff_frequency_hz":fc},
        "known_features_resolved":features_resolved,"feature_resolution":stage["feature_resolution"],
        "topology_check":stage["topology_check"],"port_model":stage["port_model"],"port_sampling":stage["port_sampling"],
        "mesh":{"refinement_scale":scale,"domain_bounds_mm":domain,"nf2ff_start_mm":nf_start,"nf2ff_stop_mm":nf_stop,
                "dielectric_cells":dielectric_cells,"cells":cells,"axis_lines":axis_lines,"requested_step_mm":h,"min_step_mm":min_step,
                "timestep_s":outcome.timestep},
        "convergence":{"mesh_verified":false,"energy_decay_confirmed":decay_reached,"actual_timesteps":outcome.steps,
                       "requested_end_criteria":p.end_criteria,"effective_end_criteria":effective_end,"max_timesteps":p.max_timesteps,
                       "last_logged_energy_db":outcome.last_energy_db,"solver_log_tail":log},
    }))
}

/// Parse and solve a model given as JSON (the adapter's `emc-model.json`).
pub fn solve_json(model: &Value, options: &mut Options) -> Result<Value, Failure> {
    let model: Model = serde_json::from_value(model.clone())
        .map_err(|e| Failure::new("solver_failed", e.to_string()))?;
    solve(&model, options)
}
