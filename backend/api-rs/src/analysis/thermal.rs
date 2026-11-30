//! Multilayer finite-volume thermal sheets. All conductances are W/K.
//! Board geometry is cut on the fabrication grid (0.0001 mm); copper within
//! each cell is homogenized. This is a board-temperature estimate, not Tj.
use super::geometry::{polygon, union, Geometry};
use super::types::{Snapshot, MAX_NODES};
use crate::{
    common::pour_geometry::contour_area2,
    dc_analysis::{bounds, intervals, overlay, rect, Shape},
};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::point::IntPoint;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};

const MAX_CLIPS: usize = 500_000;
#[derive(Clone)]
struct Cell {
    shape: Shape,
    gx: i64,
    gy: i64,
    area: f64,
}
struct Grid {
    cells: Vec<Cell>,
    bins: HashMap<(i64, i64), Vec<usize>>,
    h: i64,
    clips: usize,
}
struct Edge {
    a: usize,
    b: usize,
    g: f64,
}
struct Solution {
    grid: Grid,
    rise: Vec<f64>,
    heat: Vec<f64>,
    iterations: usize,
    residual: f64,
    rejected: f64,
    generated: f64,
    max: f64,
    mean: f64,
}
fn area(s: &Shape) -> f64 {
    s.iter().map(|p| contour_area2(p)).sum::<i128>().abs() as f64 / 2e8
}
impl Grid {
    fn new(substrate: &Shape, hmm: f64, nlayers: usize) -> Result<Self, String> {
        let h = (hmm * 10000.).round() as i64;
        let b = bounds(substrate);
        let (x0, y0, x1, y1) = (
            b[0].div_euclid(h),
            b[1].div_euclid(h),
            b[2].div_euclid(h),
            b[3].div_euclid(h),
        );
        if (x1 - x0 + 1) * (y1 - y0 + 1) * nlayers as i64 > MAX_NODES as i64 {
            return Err(format!(
                "thermal mesh exceeds {MAX_NODES} nodes; use a larger mesh step"
            ));
        }
        let mut g = Self {
            cells: vec![],
            bins: HashMap::new(),
            h,
            clips: 0,
        };
        for gy in y0..=y1 {
            for gx in x0..=x1 {
                for shape in overlay(substrate, &rect(gx * h, gy * h, h), OverlayRule::Intersect) {
                    let a = area(&shape);
                    if a < 1e-10 {
                        continue;
                    }
                    g.bins.entry((gx, gy)).or_default().push(g.cells.len());
                    g.cells.push(Cell {
                        shape,
                        gx,
                        gy,
                        area: a,
                    });
                }
            }
        }
        if g.cells.is_empty() || g.cells.len() * nlayers > MAX_NODES {
            return Err("empty or oversized thermal mesh".into());
        }
        Ok(g)
    }
    fn overlaps(&mut self, s: &Shape) -> Result<Vec<(usize, f64)>, String> {
        let b = bounds(s);
        if b[0] > b[2] {
            return Ok(vec![]);
        }
        let mut out = vec![];
        // Iterate only physical cells in the shape's bounded bins.
        if (b[2] - b[0]) / self.h > 200000 || (b[3] - b[1]) / self.h > 200000 {
            return Err("shape bounds exceed mesh limits".into());
        }
        let candidates: Vec<usize> = self
            .cells
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.gx >= b[0].div_euclid(self.h)
                    && c.gx <= b[2].div_euclid(self.h)
                    && c.gy >= b[1].div_euclid(self.h)
                    && c.gy <= b[3].div_euclid(self.h)
            })
            .map(|(i, _)| i)
            .collect();
        for i in candidates {
            self.clips += 1;
            if self.clips > MAX_CLIPS {
                return Err("thermal polygon clipping budget exceeded; coarsen mesh".into());
            }
            let a = overlay(&self.cells[i].shape, s, OverlayRule::Intersect)
                .iter()
                .map(area)
                .sum::<f64>();
            if a > 1e-12 {
                out.push((i, a));
            }
        }
        Ok(out)
    }
}
fn apply(edges: &[Edge], sink: &[f64], x: &[f64]) -> Vec<f64> {
    let mut y: Vec<_> = sink.iter().zip(x).map(|(g, x)| g * x).collect();
    for e in edges {
        let q = e.g * (x[e.a] - x[e.b]);
        y[e.a] += q;
        y[e.b] -= q;
    }
    y
}
fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
fn solve(edges: &[Edge], sink: &[f64], heat: &[f64]) -> Result<(Vec<f64>, usize, f64), String> {
    let n = heat.len();
    let mut diag = sink.to_vec();
    let mut adjacency = vec![Vec::new(); n];
    for e in edges {
        if !e.g.is_finite() || e.g <= 0. {
            return Err("invalid thermal conductance".into());
        }
        diag[e.a] += e.g;
        diag[e.b] += e.g;
        adjacency[e.a].push(e.b);
        adjacency[e.b].push(e.a);
    }
    // Every connected component needs a boundary, including floating board islands.
    let mut visited = vec![false; n];
    for start in 0..n {
        if visited[start] {
            continue;
        }
        let mut q = VecDeque::from([start]);
        visited[start] = true;
        let mut anchored = false;
        while let Some(i) = q.pop_front() {
            anchored |= sink[i] > 0.;
            for &j in &adjacency[i] {
                if !visited[j] {
                    visited[j] = true;
                    q.push_back(j);
                }
            }
        }
        if !anchored {
            return Err("disconnected thermal region has no heat-transfer boundary".into());
        }
    }
    let mut x = vec![0.; n];
    let mut r = heat.to_vec();
    let mut z: Vec<_> = r.iter().zip(&diag).map(|(r, d)| r / d).collect();
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    let tolerance = 1e-11_f64.max(dot(heat, heat).sqrt() * 1e-9);
    if dot(&r, &r).sqrt() <= tolerance {
        return Ok((x, 0, 0.));
    }
    for iteration in 1..=10000 {
        let ap = apply(edges, sink, &p);
        let denom = dot(&p, &ap);
        if !denom.is_finite() || denom <= 0. {
            return Err("thermal matrix is not positive definite".into());
        }
        let alpha = rz / denom;
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * ap[i];
        }
        if dot(&r, &r).sqrt() <= tolerance {
            let residual = apply(edges, sink, &x)
                .iter()
                .zip(heat)
                .map(|(a, b)| (a - b).abs())
                .fold(0., f64::max);
            if x.iter().any(|v| !v.is_finite() || *v < -1e-5) || residual > tolerance * 10. {
                return Err("thermal residual/temperature check failed".into());
            }
            return Ok((x, iteration, residual));
        }
        for i in 0..n {
            z[i] = r[i] / diag[i];
        }
        let next = dot(&r, &z);
        let beta = next / rz;
        for i in 0..n {
            p[i] = z[i] + beta * p[i];
        }
        rz = next;
    }
    Err("thermal solver did not converge within 10000 iterations".into())
}
fn deposit(
    grid: &mut Grid,
    heat: &mut [f64],
    layer: usize,
    shape: &Shape,
    power: f64,
    allow_drills: bool,
) -> Result<(), String> {
    if power == 0. {
        return Ok(());
    }
    let overlap = grid.overlaps(shape)?;
    let total = overlap.iter().map(|(_, a)| a).sum::<f64>();
    if total <= 1e-12 || (!allow_drills && (total - area(shape)).abs() > area(shape) * 1e-4 + 1e-8)
    {
        return Err(
            "heat source lies outside substrate or overlaps a hole; revise its footprint".into(),
        );
    }
    let n = grid.cells.len();
    for (i, a) in overlap {
        heat[layer * n + i] += power * a / total;
    }
    Ok(())
}
fn mesh(s: &Snapshot, g: &Geometry, reports: &[Value], step: f64) -> Result<Solution, String> {
    let p = s.parameters.thermal()?;
    let mut grid = Grid::new(&g.substrate, step, p.layers.len())?;
    let n = grid.cells.len();
    let nl = p.layers.len();
    let mut sheet = vec![0.; n * nl];
    let mut edges = Vec::new();
    let mut heat = vec![0.; n * nl];
    let mut sink = vec![0.; n * nl];
    for (l, layer) in p.layers.iter().enumerate() {
        // Dielectric tributary slab about each copper sheet; copper replaces dielectric.
        let left = if l > 0 {
            (layer.z_mm - p.layers[l - 1].z_mm) / 2.
        } else {
            0.
        };
        let right = if l + 1 < nl {
            (p.layers[l + 1].z_mm - layer.z_mm) / 2.
        } else {
            0.
        };
        let slab = (left + right) * 1e-3;
        for i in 0..n {
            sheet[l * n + i] = p.dielectric_k_xy * slab;
        }
        for (i, a) in grid.overlaps(&g.copper[l])? {
            sheet[l * n + i] += (p.copper_k - p.dielectric_k_xy)
                * layer.copper_um
                * 1e-6
                * (a / grid.cells[i].area).clamp(0., 1.);
        }
    }
    for (i, c) in grid.cells.iter().enumerate() {
        for (axis, key) in [(0, (c.gx + 1, c.gy)), (1, (c.gx, c.gy + 1))] {
            let at = if axis == 0 {
                (c.gx + 1) * grid.h
            } else {
                (c.gy + 1) * grid.h
            };
            let left = intervals(&c.shape, axis, at as f64 - 0.001);
            for &j in grid.bins.get(&key).into_iter().flatten() {
                let right = intervals(&grid.cells[j].shape, axis, at as f64 + 0.001);
                let face = left
                    .iter()
                    .flat_map(|(a, b)| {
                        right
                            .iter()
                            .map(move |(c, d)| (b.min(*d) - a.max(*c)).max(0.))
                    })
                    .sum::<f64>();
                if face <= 1e-8 {
                    continue;
                }
                for l in 0..nl {
                    let (a, b) = (l * n + i, l * n + j);
                    edges.push(Edge {
                        a,
                        b,
                        g: 2. * sheet[a] * sheet[b] / (sheet[a] + sheet[b]) * face / grid.h as f64,
                    });
                }
            }
        }
        for l in 0..nl - 1 {
            edges.push(Edge {
                a: l * n + i,
                b: (l + 1) * n + i,
                g: p.dielectric_k_z * c.area * 1e-6
                    / ((p.layers[l + 1].z_mm - p.layers[l].z_mm) * 1e-3),
            });
        }
        sink[i] = p.top_h_w_m2k * c.area * 1e-6;
        sink[(nl - 1) * n + i] = p.bottom_h_w_m2k * c.area * 1e-6;
    }
    // Annular/slot barrel area is distributed by exact overlap, no nearest-cell jump.
    let barrels = union(&g.barrels.iter().flatten().cloned().collect());
    for (i, a) in grid.overlaps(&barrels)? {
        for l in 0..nl - 1 {
            edges.push(Edge {
                a: l * n + i,
                b: (l + 1) * n + i,
                g: (p.copper_k - p.dielectric_k_z) * a * 1e-6
                    / ((p.layers[l + 1].z_mm - p.layers[l].z_mm) * 1e-3),
            });
        }
    }
    for source in &p.sources {
        let x = source.x_mm * 10.;
        let y = source.y_mm * 10.;
        let w = source.width_mm * 5.;
        let h = source.height_mm * 5.;
        let shape = polygon(
            [
                [x - w, y - h],
                [x + w, y - h],
                [x + w, y + h],
                [x - w, y + h],
            ]
            .into_iter(),
        );
        let l = p
            .layers
            .iter()
            .position(|l| l.layer == source.layer)
            .unwrap();
        deposit(&mut grid, &mut heat, l, &shape, source.power_w, false)
            .map_err(|e| format!("source {}: {e}", source.id))?;
    }
    let mut dc_total = 0.;
    for r in reports {
        dc_total += r["result"]["copper_loss_w"]
            .as_f64()
            .ok_or("missing DC loss")?;
        for c in r["result"]["cells"].as_array().ok_or("missing DC cells")? {
            let power = c["loss_w"].as_f64().ok_or("DC cell loss missing")?;
            if power <= 0. {
                continue;
            }
            let layer = c["layer_index"].as_u64().ok_or("DC layer missing")? as usize;
            let contours: Vec<Vec<[f64; 2]>> =
                serde_json::from_value(c["contours"].clone()).map_err(|e| e.to_string())?;
            let shape = contours
                .into_iter()
                .map(|c| {
                    c.into_iter()
                        .map(|p| {
                            IntPoint::new(
                                (p[0] * 1000.).round() as i64,
                                (p[1] * 1000.).round() as i64,
                            )
                        })
                        .collect()
                })
                .collect();
            deposit(&mut grid, &mut heat, layer, &shape, power, false)?;
        }
    }
    let generated = heat.iter().sum::<f64>();
    let expected = dc_total + p.sources.iter().map(|s| s.power_w).sum::<f64>();
    if (generated - expected).abs() > 1e-9 + expected * 1e-8 {
        return Err("heat mapping lost power".into());
    }
    let (rise, iterations, residual) = solve(&edges, &sink, &heat)?;
    let rejected = dot(&sink, &rise);
    if (generated - rejected).abs() > 1e-8 + generated * 1e-6 {
        return Err("thermal energy balance failed".into());
    }
    let max = rise.iter().copied().fold(0., f64::max);
    let mean = rise
        .iter()
        .enumerate()
        .map(|(i, t)| t * grid.cells[i % n].area)
        .sum::<f64>()
        / (grid.cells.iter().map(|c| c.area).sum::<f64>() * nl as f64);
    Ok(Solution {
        grid,
        rise,
        heat,
        iterations,
        residual,
        rejected,
        generated,
        max,
        mean,
    })
}
pub fn analyze(s: &Snapshot, reports: Vec<Value>) -> Result<Value, String> {
    let geometry = super::geometry::geometry(
        s,
        &s.parameters.thermal()?.layers,
        s.parameters.thermal()?.via_plating_um,
    )?;
    let p = s.parameters.thermal()?;
    let coarse = mesh(s, &geometry, &reports, p.mesh_step_mm)?;
    let fine = mesh(s, &geometry, &reports, p.mesh_step_mm / 2.)?;
    let max_delta = (coarse.max - fine.max).abs();
    let mean_delta = (coarse.mean - fine.mean).abs();
    let converged =
        max_delta <= 0.5_f64.max(fine.max * 0.05) && mean_delta <= 0.5_f64.max(fine.mean * 0.05);
    let physical = fine.max + p.ambient_c <= 150.;
    let n = fine.grid.cells.len();
    let cells:Vec<_>=fine.rise.iter().enumerate().map(|(i,rise)|json!({"layer_index":i/n,"temperature_c":p.ambient_c+rise,"heat_w":fine.heat[i],"area_mm2":fine.grid.cells[i%n].area,"contours":fine.grid.cells[i%n].shape.iter().map(|c|c.iter().map(|p|[p.x as f64/1000.,p.y as f64/1000.]).collect::<Vec<_>>()).collect::<Vec<_>>()})).collect();
    Ok(
        json!({"status":if converged&&physical{"estimated"}else{"unverified"},"manufacturing_release":false,
        "layers":p.layers.iter().map(|l|&l.layer).collect::<Vec<_>>(),"cells":cells,
        "min_temperature_c":p.ambient_c+fine.rise.iter().copied().fold(f64::INFINITY,f64::min),"max_temperature_c":p.ambient_c+fine.max,"mean_temperature_c":p.ambient_c+fine.mean,
        "generated_w":fine.generated,"rejected_w":fine.rejected,"energy_balance_error_w":fine.generated-fine.rejected,"max_residual_w":fine.residual,"iterations":fine.iterations,"nodes":fine.rise.len(),"mesh_step_mm":p.mesh_step_mm/2.,
        "refinement":{"within_tolerance":converged,"coarse_step_mm":p.mesh_step_mm,"fine_step_mm":p.mesh_step_mm/2.,"peak_difference_c":max_delta,"mean_difference_c":mean_delta,"absolute_tolerance_c":0.5,"relative_tolerance":0.05},
        "dc_reports":reports,"warnings":if physical{vec![]}else{vec!["Temperature exceeds 150 C; constant material/fixed-temperature electrical model is outside its usable range"]},
        "model":"steady finite-volume multilayer thermal sheets; sub-cell copper area homogenization; dielectric through-plane links and plated barrels; constant properties; fixed-temperature DC losses (one-way coupling)",
        "limitations":["board temperatures, not component junction temperatures","component sources are power deposited into board, not total component electrical power","ideal DC external return: return-path losses must be supplied separately","no radiation, air flow, heatsinks, contact resistances or transient response; board edges adiabatic","mesh convergence is a two-grid engineering indicator, not a rigorous error bound","copper spreading below cell scale is homogenized; narrow necks require mesh sensitivity checks"],"parameters":p}),
    )
}
