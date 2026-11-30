//! A locally closed route is not useful unless its physical island reaches a pad.
//! Reuse the resolved emitted copper, including pours, then join layers only at
//! actual plated pads and vias. Do not confuse a net's complete pad routing with
//! every extra piece of that net being connected.
use super::{footprint::GerberFlash, pour_geometry::CopperRegion};
use core_rs::{
    IssueDetail, IssueLocation, IssueRequirement, Project, ValidationIssue, ValidationSeverity,
};
use std::collections::{BTreeMap, BTreeSet};

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}
fn join(parent: &mut [usize], nodes: &[usize]) {
    if let Some(first) = nodes.first() {
        let a = root(parent, *first);
        for &i in &nodes[1..] {
            let b = root(parent, i);
            parent[b] = a;
        }
    }
}

pub fn issues(
    project: &Project,
    pads: &[(GerberFlash, bool)],
    copper: &[CopperRegion],
) -> Vec<ValidationIssue> {
    let mut parent: Vec<_> = (0..copper.len()).collect();
    let mut trace_nodes = Vec::new();
    let mut via_nodes = Vec::new();
    for t in &project.board.traces {
        if !t.layer.ends_with("_copper") {
            continue;
        }
        let nodes: Vec<_> = copper
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                Some(&r.net_name) == t.net_name.as_ref()
                    && r.layer == t.layer
                    && r.contacts_trace(t)
            })
            .map(|(i, _)| i)
            .collect();
        join(&mut parent, &nodes);
        trace_nodes.push((t, nodes));
    }
    for v in &project.board.vias {
        let nodes: Vec<_> = copper
            .iter()
            .enumerate()
            .filter(|(_, r)| Some(&r.net_name) == v.net_name.as_ref() && r.contacts_via(v))
            .map(|(i, _)| i)
            .collect();
        join(&mut parent, &nodes);
        via_nodes.push((v, nodes));
    }
    // Stacked HDI vias reach regions on different layers through one another
    // (a microvia on a buried via), so a touching chain joins all their regions.
    {
        let vias = &project.board.vias;
        let mut via_group: Vec<usize> = (0..vias.len()).collect();
        let mut order: Vec<usize> = (0..vias.len()).collect();
        order.sort_by(|a, b| {
            (vias[*a].x - vias[*a].max_diameter() / 2.0)
                .total_cmp(&(vias[*b].x - vias[*b].max_diameter() / 2.0))
        });
        for (position, &i) in order.iter().enumerate() {
            let right_edge = vias[i].x + vias[i].max_diameter() / 2.0;
            for &j in &order[position + 1..] {
                if vias[j].x - vias[j].max_diameter() / 2.0 > right_edge + 1e-4 {
                    break;
                }
                if vias[i].net_name.is_some()
                    && vias[i].net_name == vias[j].net_name
                    && super::connectivity::vias_touch(&vias[i], &vias[j])
                {
                    let (a, b) = (root(&mut via_group, i), root(&mut via_group, j));
                    via_group[b] = a;
                }
            }
        }
        // Join the regions of every via group through its first region.
        let mut first_region: BTreeMap<usize, usize> = BTreeMap::new();
        for (v, (_, nodes)) in via_nodes.iter().enumerate() {
            let Some(&node) = nodes.first() else { continue };
            let group = root(&mut via_group, v);
            match first_region.get(&group) {
                Some(&anchor) => join(&mut parent, &[anchor, node]),
                None => {
                    first_region.insert(group, node);
                }
            }
        }
    }
    let mut pad_nodes = Vec::new();
    for (p, back) in pads {
        if p.npth {
            continue;
        }
        let layer = if *back { "back_copper" } else { "front_copper" };
        let nodes: Vec<_> = copper
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                Some(&r.net_name) == p.net.as_ref()
                    && (p.plated || r.layer == layer)
                    && r.contacts_land(p)
            })
            .map(|(i, _)| i)
            .collect();
        if p.plated {
            join(&mut parent, &nodes);
        }
        pad_nodes.extend(nodes);
    }
    let anchored: BTreeSet<_> = pad_nodes
        .into_iter()
        .map(|i| root(&mut parent, i))
        .collect();
    let mut groups = BTreeMap::<usize, (Vec<String>, Vec<String>, String, IssueLocation)>::new();
    for (t, nodes) in trace_nodes {
        let Some(&node) = nodes.first() else {
            continue;
        };
        let rt = root(&mut parent, node);
        if anchored.contains(&rt) {
            continue;
        }
        let row = groups.entry(rt).or_insert_with(|| {
            (
                vec![],
                vec![],
                t.net_name.clone().unwrap_or_default(),
                IssueLocation::default()
                    .with_trace(&t.id)
                    .with_point(t.x1, t.y1),
            )
        });
        row.0.push(t.id.clone());
    }
    for (v, nodes) in via_nodes {
        let Some(&node) = nodes.first() else {
            continue;
        };
        let rt = root(&mut parent, node);
        if anchored.contains(&rt) {
            continue;
        }
        let row = groups.entry(rt).or_insert_with(|| {
            (
                vec![],
                vec![],
                v.net_name.clone().unwrap_or_default(),
                IssueLocation::default()
                    .with_via(&v.id)
                    .with_point(v.x, v.y),
            )
        });
        row.1.push(v.id.clone());
    }
    groups.into_values().map(|(mut traces, mut vias, net, location)| {
        traces.sort(); vias.sort();
        ValidationIssue {
            code: "DFM_ORPHAN_COPPER".into(), severity: ValidationSeverity::Warning,
            message: format!("{net}: copper island reaches no same-net component pad ({} traces, {} vias)", traces.len(), vias.len()),
            hint: Some("Remove obsolete isolated copper or complete its intended connection. Complete routing of the net's other pads does not clear this island.".into()),
            location: Some(location),
            detail: Some(IssueDetail { collision: None, requirements: vec![
                IssueRequirement { field: "island_trace_ids".into(), actual_value: Some(serde_json::to_string(&traces).unwrap()), required_value: "connected to a same-net physical pad".into() },
                IssueRequirement { field: "island_via_ids".into(), actual_value: Some(serde_json::to_string(&vias).unwrap()), required_value: "connected to a same-net physical pad".into() },
            ]}),
        }
    }).collect()
}

