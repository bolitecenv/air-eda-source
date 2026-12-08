//! Rectilinear grid construction, ported from the former `emc_mesh.py`,
//! `emc_port.py` and `openems_radiation.py` with the same rules:
//!
//! - feature-directed XY sizing from a smooth metric, with the feed aperture
//!   and long metal edges as hard anchors (thirds rule);
//! - air grown by at most 1.3 per cell, then nine equal cells (eight PML,
//!   one spacer);
//! - every supplied width/land/barrel guide audited on the output grid.
//!
//! Coordinates here are solver millimetres: x = PCB x − origin x,
//! y = origin y − PCB y.
use crate::geometry::{self, Poly};
use serde_json::{json, Value};

pub type Guide = (f64, f64, f64);

/// Sort, round to 1e-8 mm and drop duplicates, as `sorted(set(round(v, 8)))`.
pub fn tidy(mut v: Vec<f64>) -> Vec<f64> {
    for x in &mut v {
        *x = (*x * 1e8).round() / 1e8;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v.dedup();
    v
}

fn linspace(a: f64, b: f64, n: usize) -> Vec<f64> {
    if n == 1 {
        return vec![a];
    }
    (0..n)
        .map(|i| a + (b - a) * i as f64 / (n - 1) as f64)
        .collect()
}

/// Fine board grid, ≤1.3 growth in air, then nine equal cells.
pub fn mesh_axis(lo: f64, hi: f64, padding: f64, step: f64, air_step: f64) -> Vec<f64> {
    let count = (((hi - lo) / step).ceil() as usize).max(1) + 1;
    let mut line = linspace(lo, hi, count);
    line.extend([lo, hi]);
    let mut line = tidy(line);
    for (direction, edge) in [(-1., lo), (1., hi)] {
        let (mut walked, mut h) = (0., step);
        while walked < padding {
            h = f64::min(h * 1.3, air_step);
            walked += h;
            line.push(edge + direction * walked);
        }
        for _ in 0..9 {
            walked += h;
            line.push(edge + direction * walked);
        }
    }
    line.sort_by(|a, b| a.total_cmp(b));
    line.dedup();
    line
}

/// The core lines plus `mesh_axis` air outside them.
pub fn air(core: &[f64], padding: f64, step: f64, air_step: f64) -> Vec<f64> {
    let lo = core.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = core.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let outer = mesh_axis(lo, hi, padding, step, air_step);
    let mut v: Vec<f64> = core.to_vec();
    v.extend(
        outer
            .into_iter()
            .filter(|&o| o < lo - 1e-7 || o > hi + 1e-7),
    );
    v.sort_by(|a, b| a.total_cmp(b));
    v.dedup();
    v
}

/// The mesh-study air: a fixed physical boundary and NF2FF plane at half the
/// padding, refined with the mesh, and the same nine outer cells.
pub fn bounded_air(core: &[f64], padding: f64, wavelength_mm: f64, scale: f64) -> Vec<f64> {
    let lo = core.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = core.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut lines: Vec<f64> = core.to_vec();
    let n = core.len();
    for (direction, edge) in [(-1., lo), (1., hi)] {
        let mut offset = 0.;
        let mut size = if direction < 0. {
            core[1] - core[0]
        } else {
            core[n - 1] - core[n - 2]
        };
        for section in 0..2 {
            let mut widths = Vec::new();
            let mut total = 0.;
            while total < padding / 2. {
                let cap = wavelength_mm / 20. / if section == 0 { scale } else { 1. };
                size = f64::min(size * 1.3, cap);
                widths.push(size);
                total += size;
            }
            for w in widths {
                offset += w * (padding / 2.) / total;
                lines.push(edge + direction * offset);
            }
        }
        for _ in 0..9 {
            offset += wavelength_mm / 20.;
            lines.push(edge + direction * offset);
        }
    }
    tidy(lines)
}

/// Lines from a smooth sizing metric; anchors are kept exactly and a
/// protected anchor pair stays one cell.
pub fn graded_axis(
    start: f64,
    stop: f64,
    maximum: f64,
    guides: &[Guide],
    anchors: &[f64],
    protected: &[(f64, f64)],
) -> Result<Vec<f64>, String> {
    if maximum <= 0. || stop <= start {
        return Err("invalid mesh extent or resolution".into());
    }
    let minimum = guides.iter().map(|g| g.2).fold(maximum, f64::min);
    if minimum < 0.005 {
        return Err("feature requires <0.005 mm cells; native mesh limit".into());
    }
    let target = |x: f64| -> f64 {
        let mut s = maximum;
        for &(lo, hi, h) in guides {
            let d = (lo - x).max(x - hi).max(0.);
            s = s.min(h + 0.25 * d);
        }
        s
    };
    let mut required = vec![start, stop];
    required.extend(anchors.iter().copied().filter(|&a| start < a && a < stop));
    required.sort_by(|a, b| a.total_cmp(b));
    required.dedup();
    let mut output = Vec::new();
    for w in required.windows(2) {
        let (lo, hi) = (w[0], w[1]);
        if protected.iter().any(|&(a, b)| a == lo && b == hi) {
            output.push(lo);
            continue;
        }
        let samples = (((hi - lo) / (minimum / 12.)).ceil() as usize).max(16) + 1;
        let sample = linspace(lo, hi, samples);
        let spacing: Vec<f64> = sample.iter().map(|&x| target(x)).collect();
        let mut metric = vec![0.; samples];
        for i in 1..samples {
            metric[i] = metric[i - 1]
                + (sample[i] - sample[i - 1]) * (1. / spacing[i - 1] + 1. / spacing[i]) / 2.;
        }
        let total = metric[samples - 1];
        let count = ((total * 1.02).ceil() as usize).max(1);
        // Interpolate positions at equal metric steps.
        let mut s = 0;
        for c in 0..count {
            let m = total * c as f64 / count as f64;
            while s + 1 < samples - 1 && metric[s + 1] < m {
                s += 1;
            }
            let (m0, m1) = (metric[s], metric[s + 1]);
            let t = if m1 > m0 {
                ((m - m0) / (m1 - m0)).clamp(0., 1.)
            } else {
                0.
            };
            output.push(sample[s] + t * (sample[s + 1] - sample[s]));
        }
    }
    output.push(stop);
    if output.len() > 4000 {
        return Err("mesh axis exceeds 4000 lines".into());
    }
    Ok(output)
}

/// Bounds of every interface between distinct copper islands closer than
/// 2.5 base cells, with half the gap as the local step.
pub fn clearance_guides(
    copper: &[Vec<Poly>],
    base_h: f64,
) -> Result<Vec<(String, [f64; 4], f64)>, String> {
    let mut result = Vec::new();
    let reach = 2.5 * base_h;
    for (layer, parts) in copper.iter().enumerate() {
        let boxes: Vec<[f64; 4]> = parts.iter().map(geometry::bounds).collect();
        let mut examined = 0;
        for i in 0..parts.len() {
            let a = boxes[i];
            for j in 0..i {
                let b = boxes[j];
                if b[0] > a[2] + reach
                    || b[2] < a[0] - reach
                    || b[1] > a[3] + reach
                    || b[3] < a[1] - reach
                {
                    continue;
                }
                examined += 1;
                if examined > 50000 {
                    return Err("too many nearby copper islands for clearance meshing".into());
                }
                let gap = geometry::distance(&parts[i], &parts[j]);
                if gap >= reach {
                    continue;
                }
                if gap < 0.01 {
                    return Err("copper clearance requires <0.005 mm mesh cells".into());
                }
                let near = geometry::intersection(
                    &geometry::offset(&parts[i], gap),
                    &geometry::offset(&parts[j], gap),
                );
                if let Some(bb) = geometry::bounds_all(&near) {
                    result.push((format!("clearance:{layer}:{j}:{i}"), bb, gap / 2.));
                }
            }
        }
    }
    Ok(result)
}

/// Feed aperture lines: uniform cells across the aperture, honouring every
/// existing guide.
#[allow(clippy::type_complexity)]
pub fn aperture_cells(
    port_xy: [f64; 2],
    size: Option<f64>,
    guides: &[Vec<Guide>; 2],
    h: f64,
    scale: f64,
) -> Result<([Vec<f64>; 2], [Vec<(f64, f64)>; 2]), String> {
    let Some(size) = size else {
        return Ok(([vec![port_xy[0]], vec![port_xy[1]]], [vec![], vec![]]));
    };
    let mut target = h;
    for i in 0..2 {
        for &(lo, hi, step) in &guides[i] {
            target = target.min(
                step + 0.25
                    * (lo - (port_xy[i] + size / 2.))
                        .max((port_xy[i] - size / 2.) - hi)
                        .max(0.),
            );
        }
    }
    let count = (2 * (3. * scale).ceil() as usize).max(2 * (size / (2. * target)).ceil() as usize);
    if size / count as f64 / 1. < 0.005 || count > 400 {
        return Err("feed aperture resolution exceeds native mesh limits".into());
    }
    let lines: [Vec<f64>; 2] = std::array::from_fn(|i| {
        linspace(port_xy[i] - size / 2., port_xy[i] + size / 2., count + 1)
    });
    let cells = std::array::from_fn(|i| lines[i].windows(2).map(|w| (w[0], w[1])).collect());
    Ok((lines, cells))
}

/// Stable thirds-rule cells around long planar metal edges and circular
/// antipads near the feed; conflicting anchors are skipped as a pair.
#[allow(clippy::too_many_arguments)]
pub fn metal_edge_cells(
    copper: &[Vec<Poly>],
    origin: [f64; 2],
    guides: &[Vec<Guide>; 2],
    base_h: f64,
    local_scale: f64,
    port_xy: [f64; 2],
    mut anchors: [Vec<f64>; 2],
    mut cells: [Vec<(f64, f64)>; 2],
) -> ([Vec<f64>; 2], [Vec<(f64, f64)>; 2], Value) {
    let mut candidates: Vec<(f64, usize, f64, f64)> = Vec::new();
    let feed_point = [origin[0] + port_xy[0], origin[1] - port_xy[1]];
    let width_at = |axis: usize, pos: f64| -> f64 {
        let mut w = base_h.min(0.3) / local_scale;
        for &(lo, hi, h) in &guides[axis] {
            w = w.min(h + 0.25 * (lo - pos).max(pos - hi).max(0.));
        }
        w
    };
    for parts in copper {
        for poly in parts {
            for ring in poly {
                let m = ring.len();
                for e in 0..m {
                    let (a, b) = (ring[e], ring[(e + 1) % m]);
                    for axis in 0..2 {
                        let length = (a[1 - axis] - b[1 - axis]).abs();
                        let mut d2 = 0.;
                        for k in 0..2 {
                            let v = (a[k].min(b[k]) - feed_point[k])
                                .max(feed_point[k] - a[k].max(b[k]))
                                .max(0.);
                            d2 += v * v;
                        }
                        let distance = d2.sqrt();
                        let threshold = if distance <= 4. * base_h {
                            4. * base_h.min(0.3)
                        } else {
                            8. * base_h
                        };
                        if (a[axis] - b[axis]).abs() > 1e-8 || length < threshold {
                            continue;
                        }
                        let mut mid = [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
                        mid[axis] += 1e-6;
                        let inside = if geometry::contains(poly, mid) {
                            1.
                        } else {
                            -1.
                        };
                        let sign = if axis == 0 { 1. } else { -1. };
                        let pos = (a[axis] - origin[axis]) * sign;
                        let width = width_at(axis, pos);
                        let (p, q) = (
                            pos + inside * sign * width / 3.,
                            pos - inside * sign * 2. * width / 3.,
                        );
                        candidates.push((length, axis, p.min(q), p.max(q)));
                    }
                }
            }
        }
    }
    for parts in copper {
        for (index, poly) in parts.iter().enumerate() {
            let near = parts.iter().enumerate().any(|(j, other)| {
                index != j && geometry::distance(poly, other) < (0.5f64).min(base_h / 2.)
            });
            if !near {
                continue;
            }
            for ring in poly {
                if ring.len() < 16 {
                    continue;
                }
                let mut lower = [f64::INFINITY; 2];
                let mut upper = [f64::NEG_INFINITY; 2];
                for p in ring {
                    for k in 0..2 {
                        lower[k] = lower[k].min(p[k]);
                        upper[k] = upper[k].max(p[k]);
                    }
                }
                let center = [(lower[0] + upper[0]) / 2., (lower[1] + upper[1]) / 2.];
                let radii: Vec<f64> = ring
                    .iter()
                    .map(|p| (p[0] - center[0]).hypot(p[1] - center[1]))
                    .collect();
                let radius = radii.iter().sum::<f64>() / radii.len() as f64;
                let spread = radii.iter().map(|r| (r - radius).abs()).fold(0., f64::max);
                if radius <= 0.
                    || spread / radius > 0.002
                    || (center[0] - feed_point[0]).hypot(center[1] - feed_point[1]) > 4. * base_h
                {
                    continue;
                }
                for axis in 0..2 {
                    for direction in [-1., 1.] {
                        let boundary = if direction < 0. {
                            lower[axis]
                        } else {
                            upper[axis]
                        };
                        let mut probe = center;
                        probe[axis] = boundary + 1e-5;
                        let inside = if geometry::contains(poly, probe) {
                            1.
                        } else {
                            -1.
                        };
                        let sign = if axis == 0 { 1. } else { -1. };
                        let pos = (boundary - origin[axis]) * sign;
                        let width = width_at(axis, pos);
                        let (p, q) = (
                            pos + inside * sign * width / 3.,
                            pos - inside * sign * 2. * width / 3.,
                        );
                        candidates.push((2. * radius, axis, p.min(q), p.max(q)));
                    }
                }
            }
        }
    }
    let feed_count: usize = cells.iter().map(Vec::len).sum();
    // sorted(set(candidates), reverse=True)
    candidates.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then(b.1.cmp(&a.1))
            .then(b.2.total_cmp(&a.2))
            .then(b.3.total_cmp(&a.3))
    });
    candidates.dedup();
    let mut skipped = 0;
    for (_, axis, lo, hi) in candidates {
        let width = hi - lo;
        if cells[axis].iter().any(|&(a, b)| a == lo && b == hi) {
            continue;
        }
        if anchors[axis].iter().any(|&v| {
            (lo + 1e-9 < v && v < hi - 1e-9) || (v - lo).abs().min((v - hi).abs()) < 0.5 * width
        }) {
            skipped += 1;
            continue;
        }
        anchors[axis].extend([lo, hi]);
        cells[axis].push((lo, hi));
    }
    let added: usize = cells.iter().map(Vec::len).sum::<usize>() - feed_count;
    (
        anchors,
        cells,
        json!({"method":"thirds-long-edges-v1","cells":added,"conflicts_skipped":skipped}),
    )
}

pub struct MeshInput<'a> {
    pub bbox: [f64; 4],
    pub origin: [f64; 2],
    pub features: &'a [(String, [f64; 4], [f64; 2])],
    pub copper: &'a [Vec<Poly>],
    pub aperture: Option<f64>,
    pub port_xy: [f64; 2],
    pub output_xy: Option<[f64; 2]>,
}

/// The XY lines and the feature-resolution audit.
pub fn mesh_xy(
    m: &MeshInput,
    h: f64,
    base_h: f64,
    scale: f64,
) -> Result<([Vec<f64>; 2], Value), String> {
    let (b, o) = (m.bbox, m.origin);
    let extents = [
        (b[0] - o[0] - base_h, b[2] - o[0] + base_h),
        (o[1] - b[3] - base_h, o[1] - b[1] + base_h),
    ];
    let mut guides: [Vec<Guide>; 2] = [vec![], vec![]];
    let mut features: Vec<(String, usize, f64, f64, f64)> = Vec::new();
    let local_scale = scale * f64::max(1., 1.5 / base_h);
    let to_solver = |bb: [f64; 4]| [(bb[0] - o[0], bb[2] - o[0]), (o[1] - bb[3], o[1] - bb[1])];
    for (id, bb, steps) in m.features {
        let bounds = to_solver(*bb);
        for axis in 0..2 {
            let width = steps[axis];
            if width <= 0. {
                continue;
            }
            let (lo, hi) = bounds[axis];
            let step = h.min(width / local_scale);
            guides[axis].push((lo, hi, step));
            features.push((id.clone(), axis, lo, hi, step));
        }
    }
    let gaps = clearance_guides(m.copper, base_h)?;
    for (name, bb, width) in &gaps {
        let bounds = to_solver(*bb);
        for axis in 0..2 {
            let (lo, hi) = bounds[axis];
            let step = h.min(width / local_scale);
            guides[axis].push((lo, hi, step));
            features.push((name.clone(), axis, lo, hi, step));
        }
    }
    // Refine the normals of long physical metal boundaries.
    let edge_h = base_h.min(0.3) / local_scale;
    for parts in m.copper {
        for poly in parts {
            for ring in poly {
                let n = ring.len();
                for e in 0..n {
                    let (a, c) = (ring[e], ring[(e + 1) % n]);
                    for axis in 0..2 {
                        if (a[axis] - c[axis]).abs() < 1e-8
                            && (a[1 - axis] - c[1 - axis]).abs() >= 0.5
                        {
                            let pos = (a[axis] - o[axis]) * if axis == 0 { 1. } else { -1. };
                            guides[axis].push((pos - edge_h, pos + edge_h, edge_h));
                        }
                    }
                }
            }
        }
    }
    let (mut feed_lines, mut feed_cells) =
        aperture_cells(m.port_xy, m.aperture, &guides, h, local_scale)?;
    if m.aperture.is_some() {
        for i in 0..2 {
            let a = &feed_lines[i];
            guides[i].push((a[0], a[a.len() - 1], a[1] - a[0]));
        }
    }
    if let Some(xy) = m.output_xy {
        let (lines, cells) = aperture_cells(xy, m.aperture, &guides, h, local_scale)?;
        for i in 0..2 {
            if (xy[i] - m.port_xy[i]).abs() < 1e-9 {
                continue;
            }
            let a = &lines[i];
            guides[i].push((a[0], a[a.len() - 1], a[1] - a[0]));
            feed_lines[i].extend_from_slice(a);
            feed_cells[i].extend_from_slice(&cells[i]);
        }
    }
    let (anchors, cells, alignment) = metal_edge_cells(
        m.copper,
        o,
        &guides,
        base_h,
        local_scale,
        m.port_xy,
        feed_lines,
        feed_cells,
    );
    let mut axes: [Vec<f64>; 2] = [vec![], vec![]];
    for i in 0..2 {
        axes[i] = graded_axis(
            extents[i].0,
            extents[i].1,
            h,
            &guides[i],
            &anchors[i],
            &cells[i],
        )?;
    }
    let mut failures = Vec::new();
    let mut worst: f64 = 0.;
    for (name, axis, lo, hi, allowed) in &features {
        let lines = &axes[*axis];
        let mut actual: f64 = 0.;
        for w in lines.windows(2) {
            if w[0] < hi - 1e-9 && w[1] > lo + 1e-9 {
                actual = actual.max(w[1] - w[0]);
            }
        }
        let ratio = actual / allowed;
        worst = worst.max(ratio);
        if ratio > 1.25 + 1e-6 {
            failures
                .push(json!({"id":name,"axis":axis,"actual_mm":actual,"limit_mm":allowed*1.25}));
        }
    }
    let adjacent: Vec<f64> = axes
        .iter()
        .map(|a| {
            let d: Vec<f64> = a.windows(2).map(|w| w[1] - w[0]).collect();
            d.windows(2)
                .map(|w| (w[1] / w[0]).max(w[0] / w[1]))
                .fold(0., f64::max)
        })
        .collect();
    let resolved = failures.is_empty() && !features.is_empty();
    Ok((
        axes,
        json!({"method":"graded-local-clearance-v2","guides":features.len(),"clearance_guides":gaps.len(),
               "edge_alignment":alignment,"max_spacing_to_target_ratio":worst,"failures":failures,
               "resolved":resolved,"axis_max_adjacent_ratio":adjacent}),
    ))
}

/// Physical lumped-feed aperture, checked against the copper it joins.
pub fn aperture_geometry(
    copper: &[Vec<Poly>],
    barrels: &[Poly],
    port: &crate::model::PortSpec,
    z: &[f64],
    si: usize,
    ri: usize,
) -> Result<Value, String> {
    let Some(size) = port.aperture_mm else {
        return Ok(json!({"kind":"legacy-point","resolved":false}));
    };
    if !size.is_finite() || !(0.1..=10.).contains(&size) {
        return Err("feed aperture must be 0.1..10 mm".into());
    }
    let (x, y) = (port.x_mm, port.y_mm);
    let square: Poly = vec![vec![
        [x - size / 2., y - size / 2.],
        [x + size / 2., y - size / 2.],
        [x + size / 2., y + size / 2.],
        [x - size / 2., y + size / 2.],
    ]];
    for layer in [si, ri] {
        let contact = copper[layer].iter().find(|p| geometry::covers(p, [x, y]));
        let fits = contact.is_some_and(|c| {
            geometry::total_area(&geometry::difference(
                std::slice::from_ref(&square),
                &geometry::offset(c, 1e-9),
            )) <= 1e-12
        });
        if !fits {
            return Err("entire feed aperture must fit inside signal and reference copper; reduce aperture or move port".into());
        }
    }
    for layer in si.min(ri) + 1..si.max(ri) {
        if geometry::total_area(&geometry::intersection(
            &copper[layer],
            std::slice::from_ref(&square),
        )) > 1e-12
        {
            return Err("feed aperture crosses intermediate copper".into());
        }
    }
    if geometry::total_area(&geometry::intersection(
        barrels,
        std::slice::from_ref(&square),
    )) > 1e-12
    {
        return Err("feed aperture crosses a plated barrel".into());
    }
    Ok(
        json!({"kind":"finite-square","resolved":true,"aperture_mm":size,"center_pcb_mm":[x,y],
              "signal_layer":port.signal_layer,"reference_layer":port.reference_layer,
              "signal_z_mm":z[si],"reference_z_mm":z[ri],"resistance_ohm":port.resistance_ohm}),
    )
}

/// The current contour: dual lines just outside the driven node rectangle,
/// interpolated between the two H planes around the physical midplane.
pub fn current_contours(
    axes: &[Vec<f64>; 3],
    start: [f64; 3],
    stop: [f64; 3],
) -> Result<(Vec<Value>, [usize; 2], [usize; 2], Vec<(usize, f64)>), String> {
    let mut nodes = [[0usize; 2]; 2];
    let mut bounds = [(0., 0.); 2];
    for axis in 0..2 {
        let a = &axes[axis];
        let (lo, hi) = (start[axis].min(stop[axis]), start[axis].max(stop[axis]));
        let nearest = |v: f64| {
            (0..a.len())
                .min_by(|&i, &j| (a[i] - v).abs().total_cmp(&(a[j] - v).abs()))
                .unwrap()
        };
        let (first, last) = (nearest(lo), nearest(hi));
        if first == 0
            || last + 1 >= a.len()
            || (a[first] - lo).abs().max((a[last] - hi).abs()) > 1e-7
        {
            return Err("feed aperture boundaries must be interior primary mesh lines".into());
        }
        nodes[axis] = [first, last];
        bounds[axis] = ((a[first - 1] + a[first]) / 2., (a[last] + a[last + 1]) / 2.);
    }
    let z = &axes[2];
    let dual: Vec<f64> = z.windows(2).map(|w| (w[0] + w[1]) / 2.).collect();
    let center = (start[2] + stop[2]) / 2.;
    let nearest = (0..dual.len())
        .min_by(|&i, &j| {
            (dual[i] - center)
                .abs()
                .total_cmp(&(dual[j] - center).abs())
        })
        .unwrap();
    let planes: Vec<(usize, f64)> = if (dual[nearest] - center).abs() < 1e-9 {
        vec![(nearest, 1.)]
    } else {
        let k = dual.partition_point(|&d| d < center);
        if k == 0 || k >= dual.len() {
            return Err("feed current midplane outside mesh".into());
        }
        let w = (center - dual[k - 1]) / (dual[k] - dual[k - 1]);
        vec![(k - 1, 1. - w), (k, w)]
    };
    let values = planes
        .iter()
        .map(|&(k, w)| json!({"start":[bounds[0].0,bounds[1].0,dual[k]],"stop":[bounds[0].1,bounds[1].1,dual[k]],"weight":w}))
        .collect();
    Ok((values, nodes[0], nodes[1], planes))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn graded_axis_is_bounded_and_anchored() {
        let lines = graded_axis(-10., 10., 1., &[(-0.5, 0.5, 0.1)], &[0.25], &[]).unwrap();
        assert_eq!(lines[0], -10.);
        assert_eq!(*lines.last().unwrap(), 10.);
        assert!(lines.contains(&0.25));
        let d: Vec<f64> = lines.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(d.iter().all(|&s| s <= 1. + 1e-9));
        // Inside the guide the step is the guide's.
        for w in lines.windows(2) {
            if w[0] >= -0.5 && w[1] <= 0.5 {
                assert!(w[1] - w[0] <= 0.1 * 1.02 + 1e-9, "{w:?}");
            }
        }
        // Growth is gradual.
        assert!(d.windows(2).all(|w| (w[1] / w[0]).max(w[0] / w[1]) < 1.4));
    }
    #[test]
    fn mesh_axis_grows_then_ends_with_nine_cells() {
        let l = mesh_axis(-5., 5., 20., 1., 4.);
        let d: Vec<f64> = l.windows(2).map(|w| w[1] - w[0]).collect();
        let last9 = &d[d.len() - 9..];
        assert!(last9.iter().all(|&s| (s - last9[0]).abs() < 1e-9));
        assert!(l[0] < -25. && *l.last().unwrap() > 25.);
    }
}
