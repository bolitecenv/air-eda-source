//! Which Yee edges each conductor makes perfectly conducting, and an audit
//! that the grid keeps the conductors' connectivity (ported from the former
//! `emc_topology.py`).
//!
//! An edge belongs to a conductor when its midpoint lies inside or on the
//! conductor (within `geometry::TOL`). Copper sheets take the in-plane edges
//! on their z line; plated barrels take every edge between the outer layers.
//! The solver uses exactly these edges, so the audit describes the operator.
use crate::geometry::{self, Poly, Scan};
use serde_json::{json, Value};

pub struct Region {
    pub name: String,
    pub polys: Vec<Poly>,
    pub z_lo: f64,
    pub z_hi: f64,
}

/// Grid lines in PCB coordinates (x, y) and solver z, all in mm.
pub struct PcbAxes {
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub z: Vec<f64>,
}

impl PcbAxes {
    pub fn n(&self) -> [usize; 3] {
        [self.x.len(), self.y.len(), self.z.len()]
    }
    pub fn node(&self, i: usize, j: usize, k: usize) -> usize {
        let [_, ny, nz] = self.n();
        (i * ny + j) * nz + k
    }
}

fn mids(v: &[f64]) -> Vec<f64> {
    v.windows(2).map(|w| (w[0] + w[1]) / 2.).collect()
}

/// Edges of one region as (axis, node index of the edge's lower node).
pub fn region_edges(
    region: &Region,
    axes: &PcbAxes,
    limit: usize,
    count: &mut usize,
) -> Result<Vec<(usize, usize)>, String> {
    let scan = Scan::new(&region.polys);
    let b = scan.bounds;
    let mut out = Vec::new();
    for axis in 0..3 {
        let xs = if axis == 0 {
            mids(&axes.x)
        } else {
            axes.x.clone()
        };
        let ys = if axis == 1 {
            mids(&axes.y)
        } else {
            axes.y.clone()
        };
        let zs = if axis == 2 {
            mids(&axes.z)
        } else {
            axes.z.clone()
        };
        let zi: Vec<usize> = (0..zs.len())
            .filter(|&k| zs[k] >= region.z_lo - 1e-9 && zs[k] <= region.z_hi + 1e-9)
            .collect();
        if zi.is_empty() {
            continue;
        }
        let ix: Vec<usize> = (0..xs.len())
            .filter(|&i| xs[i] >= b[0] - 1e-9 && xs[i] <= b[2] + 1e-9)
            .collect();
        for (j, &y) in ys.iter().enumerate() {
            if y < b[1] - 1e-9 || y > b[3] + 1e-9 {
                continue;
            }
            let intervals = scan.intervals(y);
            if intervals.is_empty() {
                continue;
            }
            for &i in &ix {
                if !geometry::inside(&intervals, xs[i]) {
                    continue;
                }
                for &k in &zi {
                    out.push((axis, axes.node(i, j, k)));
                }
                *count += zi.len();
                if *count > limit {
                    return Err("PEC connectivity audit exceeds 4 million edges".into());
                }
            }
        }
    }
    Ok(out)
}

/// Conductor regions: each copper island on its layer's z, and each barrel
/// island through the whole stack. Returns the regions and their physical
/// groups (barrels join the islands they touch).
pub fn physical_regions(
    copper: &[Vec<Poly>],
    barrels: &[Poly],
    z: &[f64],
) -> (Vec<Region>, Vec<usize>) {
    let mut regions = Vec::new();
    for (layer, parts) in copper.iter().enumerate() {
        for (i, p) in parts.iter().enumerate() {
            regions.push(Region {
                name: format!("copper:{layer}:{i}"),
                polys: vec![p.clone()],
                z_lo: z[layer],
                z_hi: z[layer],
            });
        }
    }
    let planes = regions.len();
    let (zmin, zmax) = (
        z.iter().copied().fold(f64::INFINITY, f64::min),
        z.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    );
    for (i, p) in barrels.iter().enumerate() {
        regions.push(Region {
            name: format!("barrel:{i}"),
            polys: vec![p.clone()],
            z_lo: zmin,
            z_hi: zmax,
        });
    }
    let mut parent: Vec<usize> = (0..regions.len()).collect();
    fn find(p: &mut [usize], mut a: usize) -> usize {
        while p[a] != a {
            p[a] = p[p[a]];
            a = p[a];
        }
        a
    }
    let boxes: Vec<[f64; 4]> = regions
        .iter()
        .map(|r| geometry::bounds(&r.polys[0]))
        .collect();
    for i in planes..regions.len() {
        for j in 0..i {
            let (a, b) = (boxes[i], boxes[j]);
            if b[0] > a[2] || b[2] < a[0] || b[1] > a[3] || b[3] < a[1] {
                continue;
            }
            if geometry::distance(&regions[i].polys[0], &regions[j].polys[0]) <= 0. {
                let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                parent[ri] = rj;
            }
        }
    }
    let groups = (0..regions.len()).map(|i| find(&mut parent, i)).collect();
    (regions, groups)
}

pub struct Conductors {
    pub regions: Vec<Region>,
    pub groups: Vec<usize>,
    /// Per region: its PEC edges.
    pub edges: Vec<Vec<(usize, usize)>>,
}

/// `z` holds each copper layer's z (solver mm).
pub fn conductors(
    copper: &[Vec<Poly>],
    barrels: &[Poly],
    z: &[f64],
    axes: &PcbAxes,
) -> Result<Conductors, String> {
    let (regions, groups) = physical_regions(copper, barrels, z);
    let mut count = 0;
    let mut edges = Vec::new();
    for r in &regions {
        edges.push(region_edges(r, axes, 4_000_000, &mut count)?);
    }
    Ok(Conductors {
        regions,
        groups,
        edges,
    })
}

/// The connectivity audit: no short between distinct conductors, no
/// conductor split or lost by the grid, and both port contacts present.
pub fn audit(
    c: &Conductors,
    axes: &PcbAxes,
    solver_axes: &[Vec<f64>; 3],
    port_xy: [f64; 2],
    z: &[f64],
    port_layers: (usize, usize),
) -> Value {
    let [_, ny, nz] = axes.n();
    let strides = [ny * nz, nz, 1];
    let mut pairs: Vec<(usize, usize, usize)> = Vec::new();
    for (r, edges) in c.edges.iter().enumerate() {
        for &(axis, a) in edges {
            pairs.push((a, a + strides[axis], c.groups[r]));
        }
    }
    if pairs.is_empty() {
        return json!({"resolved":false,"method":"pec-yee-connectivity-v1","issues":["no_conductors"]});
    }
    let mut nodes: Vec<usize> = pairs.iter().flat_map(|p| [p.0, p.1]).collect();
    nodes.sort_unstable();
    nodes.dedup();
    let pos = |n: usize| nodes.binary_search(&n).unwrap();
    let mut parent: Vec<usize> = (0..nodes.len()).collect();
    let mut rank = vec![0u8; nodes.len()];
    fn find(p: &mut [usize], mut a: usize) -> usize {
        while p[a] != a {
            p[a] = p[p[a]];
            a = p[a];
        }
        a
    }
    let mut assigned = vec![usize::MAX; nodes.len()];
    let mut shorts = Vec::new();
    let point = |node: usize| -> [f64; 3] {
        let (ix, rest) = (node / (ny * nz), node % (ny * nz));
        let (iy, iz) = (rest / nz, rest % nz);
        [axes.x[ix], axes.y[iy], axes.z[iz]]
    };
    let mut links = Vec::with_capacity(pairs.len());
    for &(a, b, owner) in &pairs {
        let (a, b) = (pos(a), pos(b));
        for n in [a, b] {
            if assigned[n] != usize::MAX && assigned[n] != owner && shorts.len() < 20 {
                shorts.push(json!({"point_mm":point(nodes[n]),"regions":[c.regions[assigned[n]].name,c.regions[owner].name]}));
            }
            assigned[n] = owner;
        }
        let (mut ra, mut rb) = (find(&mut parent, a), find(&mut parent, b));
        if ra != rb {
            if rank[ra] < rank[rb] {
                std::mem::swap(&mut ra, &mut rb);
            }
            parent[rb] = ra;
            if rank[ra] == rank[rb] {
                rank[ra] += 1;
            }
        }
        links.push((a, owner));
    }
    let mut mapped: std::collections::BTreeMap<usize, std::collections::BTreeSet<usize>> =
        Default::default();
    for &g in &c.groups {
        mapped.entry(g).or_default();
    }
    for &(a, owner) in &links {
        let root = find(&mut parent, a);
        mapped.get_mut(&owner).unwrap().insert(root);
    }
    let splits: Vec<Value> = mapped
        .iter()
        .filter(|(_, v)| v.len() != 1)
        .map(|(g, v)| json!({"region":c.regions[*g].name,"mesh_components":v.len()}))
        .collect();
    let mut probes = Vec::new();
    for layer in [port_layers.0, port_layers.1] {
        let nearest = |a: &Vec<f64>, v: f64| {
            (0..a.len())
                .min_by(|&i, &j| (a[i] - v).abs().total_cmp(&(a[j] - v).abs()))
                .unwrap()
        };
        let ix = nearest(&solver_axes[0], port_xy[0]);
        let iy = nearest(&solver_axes[1], port_xy[1]);
        let iz = nearest(&solver_axes[2], z[layer]);
        let node = (ix * ny + iy) * nz + iz;
        match nodes.binary_search(&node) {
            Ok(p) => probes
                .push(json!({"layer":layer,"present":true,"mesh_component":find(&mut parent, p)})),
            Err(_) => probes.push(json!({"layer":layer,"present":false,"mesh_component":null})),
        }
    }
    let present = probes.iter().all(|p| p["present"] == true);
    let port_short = present && probes[0]["mesh_component"] == probes[1]["mesh_component"];
    let mut issues = Vec::new();
    if !shorts.is_empty() {
        issues.push("conductor_short");
    }
    if !splits.is_empty() {
        issues.push("conductor_split_or_missing");
    }
    if !present {
        issues.push("port_contact_missing");
    }
    let mut unique: Vec<(usize, usize)> = pairs.iter().map(|p| (p.0, p.1)).collect();
    unique.sort_unstable();
    unique.dedup();
    let physical: std::collections::BTreeSet<usize> = c.groups.iter().copied().collect();
    let components: std::collections::BTreeSet<usize> =
        (0..nodes.len()).map(|i| find(&mut parent, i)).collect();
    json!({"method":"pec-yee-connectivity-v1","resolved":issues.is_empty(),"issues":issues,
           "physical_components":physical.len(),"mesh_components":components.len(),
           "nodes":nodes.len(),"edges":unique.len(),"shorts":shorts,"splits":splits,
           "port_short":port_short,"port_contacts":probes})
}
