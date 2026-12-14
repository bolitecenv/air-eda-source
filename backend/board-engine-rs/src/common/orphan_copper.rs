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

#[cfg(test)]
mod tests {
    use super::*;
    use core_rs::{BoardTrace, BoardVia};
    fn trace(id: &str, layer: &str, a: [f64; 2], b: [f64; 2]) -> BoardTrace {
        BoardTrace {
            bulge: 0.0,
            id: id.into(),
            layer: layer.into(),
            net_name: Some("N".into()),
            width: 2.,
            x1: a[0],
            y1: a[1],
            x2: b[0],
            y2: b[1],
        }
    }
    fn pad() -> (GerberFlash, bool) {
        (
            GerberFlash {
                angle: 0.,
                refdes: "J1".into(),
                component_path: Some("/top/c/j1".into()),
                pin: "1".into(),
                net: Some("N".into()),
                mechanical: false,
                cx: 10.,
                cy: 10.,
                w: 4.,
                h: 4.,
                shape: "circle".into(),
                roundrect_rratio: 0.,
                plated: false,
                npth: false,
                hole_width: 0.,
                hole_height: 0.,
                hole_angle: 0.,
            },
            false,
        )
    }
    fn check(p: &Project, pads: &[(GerberFlash, bool)]) -> Vec<ValidationIssue> {
        let pours = super::super::pour_geometry::resolved_copper_regions(p, &Default::default());
        let copper = super::super::pour_geometry::with_board_copper(p, pads, &pours);
        issues(p, pads, &copper)
    }
    #[test]
    fn short_mutually_touching_caps_are_still_an_orphan_beside_an_anchored_route() {
        let mut p = Project::new("orphan");
        p.board.traces = vec![
            trace("main", "front_copper", [10., 10.], [20., 10.]),
            trace("old-a", "back_copper", [50., 50.], [51., 51.]),
            trace("old-b", "back_copper", [51., 51.], [52., 51.]),
        ];
        let found = check(&p, &[pad()]);
        assert_eq!(found.len(), 1);
        assert!(found[0].detail.as_ref().unwrap().requirements[0]
            .actual_value
            .as_ref()
            .unwrap()
            .contains("old-a"));
        p.board.traces.retain(|t| t.id == "main");
        assert!(check(&p, &[pad()]).is_empty());
    }
    #[test]
    fn a_real_via_joins_an_otherwise_orphan_back_route_to_a_front_pad() {
        let mut p = Project::new("via");
        p.board.traces = vec![
            trace("front", "front_copper", [10., 10.], [20., 10.]),
            trace("back", "back_copper", [20., 10.], [30., 10.]),
        ];
        assert_eq!(check(&p, &[pad()]).len(), 1);
        p.board.vias.push(BoardVia {
            id: "v".into(),
            net_name: Some("N".into()),
            x: 20.,
            y: 10.,
            diameter: 4.5,
            drill: 2.5,
            stack: None,
        });
        assert!(check(&p, &[pad()]).is_empty());
        p.board.vias[0].net_name = Some("FOREIGN".into());
        assert!(!check(&p, &[pad()]).is_empty());
    }
    #[test]
    fn a_pour_ending_route_is_valid_only_when_the_pour_reaches_a_pad() {
        let mut p = Project::new("pour");
        p.board.traces = vec![trace("route", "front_copper", [20., 20.], [30., 20.])];
        p.board.zones.push(core_rs::BoardZone {
            id: "z".into(),
            layer: "front_copper".into(),
            net_name: "N".into(),
            outline: vec![[5., 5.], [35., 5.], [35., 25.], [5., 25.]],
            clearance: 2.5,
            edge_clearance: 2.5,
            thermal_relief: false,
            spoke_width: 2.5,
        });
        assert!(check(&p, &[pad()]).is_empty());
        assert_eq!(check(&p, &[]).len(), 1);
    }
}
