//! Checks SPICE would otherwise report as an opaque "singular matrix".
use crate::types::{ElementKind, SimElement};
use std::collections::{BTreeMap, BTreeSet};

struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(size: usize) -> Self {
        Self {
            parent: (0..size).collect(),
        }
    }
    fn root(&mut self, mut node: usize) -> usize {
        while self.parent[node] != node {
            self.parent[node] = self.parent[self.parent[node]];
            node = self.parent[node];
        }
        node
    }
    /// Joins two sets; false when they were already one.
    fn join(&mut self, a: usize, b: usize) -> bool {
        let (a, b) = (self.root(a), self.root(b));
        if a == b {
            return false;
        }
        self.parent[a] = b;
        true
    }
}

/// Terminal pairs that conduct at DC.
fn dc_edges(element: &SimElement) -> Vec<(usize, usize)> {
    match element.kind {
        ElementKind::Resistor
        | ElementKind::Inductor
        | ElementKind::Diode
        | ElementKind::VoltageSource => vec![(0, 1)],
        ElementKind::Bjt => vec![(0, 1), (1, 2)],
        // Drain–source channel and the bulk tie; the gate is insulated.
        ElementKind::Mosfet => vec![(0, 2), (3, 2)],
        ElementKind::Capacitor | ElementKind::CurrentSource => Vec::new(),
    }
}

pub struct TopologyReport {
    /// Nets with no DC path to ground.
    pub floating: Vec<String>,
    /// Element that closes a loop of voltage sources and inductors.
    pub voltage_loops: Vec<String>,
}

pub fn check(elements: &[SimElement], ground_net: &str) -> TopologyReport {
    let nets: BTreeSet<&str> = elements
        .iter()
        .flat_map(|element| element.nets.iter().map(String::as_str))
        .chain(std::iter::once(ground_net))
        .collect();
    let index: BTreeMap<&str, usize> = nets.iter().enumerate().map(|(i, net)| (*net, i)).collect();

    let mut dc = UnionFind::new(nets.len());
    let mut stiff = UnionFind::new(nets.len());
    let mut voltage_loops = Vec::new();
    for element in elements {
        for (a, b) in dc_edges(element) {
            dc.join(index[element.nets[a].as_str()], index[element.nets[b].as_str()]);
        }
        if matches!(
            element.kind,
            ElementKind::VoltageSource | ElementKind::Inductor
        ) && !stiff.join(
            index[element.nets[0].as_str()],
            index[element.nets[1].as_str()],
        ) {
            voltage_loops.push(element.name.clone());
        }
    }
    let ground = dc.root(index[ground_net]);
    let floating = nets
        .iter()
        .filter(|net| **net != ground_net)
        .filter(|net| dc.root(index[**net]) != ground)
        .map(|net| net.to_string())
        .collect();
    TopologyReport {
        floating,
        voltage_loops,
    }
}
