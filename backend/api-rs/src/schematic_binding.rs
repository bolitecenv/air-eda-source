//! Bind an imported PCB to an existing AIR-eda schematic.
//!
//! The board (with its exact copper, footprints and rules) comes from a
//! source-CAD import whose schematic was only reconstructed from pad nets.
//! The schematic is an AIR-eda project the board was drawn from. Parts are
//! matched by reference designator, pins by pad number, and every net by its
//! complete pin set. Binding happens only when all three agree; otherwise the
//! report names each difference and nothing is changed.
//!
//! Reached through project import (`bind_schematic`), which creates a new
//! project from the bound result and never writes the schematic's project.
use crate::common::footprint::collect_part_pad_flashes;
use crate::ComponentFootprint;
use core_rs::{expand_components, ComponentInstancePath, Project};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// KiCad names a single-pad net `unconnected-(…)`; it is no connection.
fn connection(net: Option<&String>) -> Option<&str> {
    net.map(String::as_str)
        .filter(|n| !n.is_empty() && !n.starts_with("unconnected-("))
}

pub(crate) fn library(project: &Project) -> HashMap<String, ComponentFootprint> {
    project
        .library
        .footprints
        .iter()
        .filter_map(|(id, fp)| {
            Some((
                id.clone(),
                ComponentFootprint {
                    // The server's own parser, so checks see what the live API sees.
                    footprint_model: Some(crate::footprint_model_from_json(fp)?),
                    ..Default::default()
                },
            ))
        })
        .collect()
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct PartDifference {
    pub refdes: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub board_footprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schematic_footprint: Option<String>,
    /// Pads the board has and the schematic footprint lacks, and the reverse.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pads_only_on_board: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pads_only_in_schematic_footprint: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct PinDifference {
    pub refdes: String,
    pub pin: String,
    pub board_net: Option<String>,
    pub schematic_net: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct NetGroup {
    pub board_nets: Vec<String>,
    pub schematic_nets: Vec<String>,
    pub pins: usize,
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct BindingReport {
    pub board_parts: usize,
    pub schematic_parts: usize,
    pub matched_parts: usize,
    pub board_only_parts: Vec<String>,
    /// Schematic occurrences with a footprint and no board part.
    pub schematic_only_parts: Vec<String>,
    /// Schematic occurrences without a footprint (not placeable).
    pub schematic_virtual_parts: usize,
    /// Board parts whose schematic occurrence has no footprint (for example
    /// a card edge drawn as board copper). Their pins are still compared;
    /// binding them keeps the board's footprint and needs explicit consent.
    pub footprint_only_on_board: Vec<String>,
    pub duplicate_refdes: Vec<String>,
    pub footprint_differences: Vec<PartDifference>,
    /// Pins connected on both sides and checked net against net.
    pub compared_pins: usize,
    pub board_nets: usize,
    pub schematic_nets: usize,
    pub identical_nets: usize,
    /// Same pin set, different name: board name → schematic name.
    pub renamed_nets: BTreeMap<String, String>,
    /// Pin sets that do not correspond one to one.
    pub split_or_merged_nets: Vec<NetGroup>,
    pub pin_differences: Vec<PinDifference>,
    pub bindable: bool,
}

pub(crate) struct Occurrence {
    path: ComponentInstancePath,
    component_id: String,
    footprint_ref: Option<String>,
}

/// `root`: the module the board realises, when it is not the schematic's
/// top module (a design kept as a module definition the top does not
/// instantiate). Paths are then relative to that module.
pub(crate) fn rooted(schematic: &Project, root: Option<&str>) -> Result<Project, String> {
    let mut rooted = schematic.clone();
    if let Some(root) = root {
        if !rooted.schematic.modules.contains_key(root) {
            return Err(format!("module {root} is not in the schematic"));
        }
        // Flatten the old top's legacy projection into it first, then switch.
        rooted.schematic.synchronize_top_module_from_legacy_view();
        rooted.schematic.top_module_id = root.to_string();
        rooted.schematic.synchronize_legacy_view_from_top();
    }
    Ok(rooted)
}

pub(crate) fn compare(
    schematic: &Project,
    board: &Project,
) -> (BindingReport, BTreeMap<String, Occurrence>) {
    let mut report = BindingReport::default();
    let expansion = expand_components(&schematic.schematic);
    let mut occurrences = BTreeMap::<String, Occurrence>::new();
    let mut seen = BTreeMap::<String, usize>::new();
    for c in &expansion.components {
        *seen.entry(c.refdes.clone()).or_default() += 1;
        if c.footprint_ref.as_deref().is_none_or(str::is_empty) {
            report.schematic_virtual_parts += 1;
        }
        occurrences.insert(
            c.refdes.clone(),
            Occurrence {
                path: c.component_path.clone(),
                component_id: c.component_id.clone(),
                footprint_ref: c.footprint_ref.clone(),
            },
        );
    }
    let mut board_refs = BTreeMap::<String, usize>::new();
    for part in &board.board.parts {
        *board_refs.entry(part.refdes.clone()).or_default() += 1;
    }
    report.duplicate_refdes = seen
        .iter()
        .chain(board_refs.iter())
        .filter(|(_, n)| **n > 1)
        .map(|(r, _)| r.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    report.board_parts = board.board.parts.len();
    report.schematic_parts = occurrences.len() - report.schematic_virtual_parts;
    let placeable = |o: &Occurrence| o.footprint_ref.as_deref().is_some_and(|f| !f.is_empty());
    report.board_only_parts = board_refs
        .keys()
        .filter(|r| !occurrences.contains_key(*r))
        .cloned()
        .collect();
    report.schematic_only_parts = occurrences
        .iter()
        .filter(|(r, o)| placeable(o) && !board_refs.contains_key(*r))
        .map(|(r, _)| r.clone())
        .collect();
    report.footprint_only_on_board = occurrences
        .iter()
        .filter(|(r, o)| !placeable(o) && board_refs.contains_key(*r))
        .map(|(r, _)| r.clone())
        .collect();
    report.matched_parts = board_refs
        .keys()
        .filter(|r| occurrences.contains_key(*r))
        .count();

    // Board pads with their source-CAD nets.
    let board_library = library(board);
    let mut board_pins = BTreeMap::<(String, String), Option<String>>::new();
    for (pad, _) in collect_part_pad_flashes(board, &board_library) {
        if pad.npth {
            continue;
        }
        let entry = board_pins
            .entry((pad.refdes.clone(), pad.pin.clone()))
            .or_insert(None);
        if entry.is_none() {
            *entry = connection(pad.net.as_ref()).map(str::to_string);
        }
    }
    // Schematic pins with their nets, keyed by occurrence path.
    let net_of = crate::common::footprint::resolve_schematic_pin_nets(schematic);
    let schematic_library = library(schematic);
    let pads_of =
        |footprint: &str, lib: &HashMap<String, ComponentFootprint>| -> Option<BTreeSet<String>> {
            crate::common::footprint::resolve_part_geometry(footprint, lib).map(|g| {
                g.pads
                    .iter()
                    .filter(|p| !p.npth)
                    .map(|p| p.pin.clone())
                    .collect()
            })
        };

    let mut edges = BTreeSet::<(String, String)>::new(); // (board net, schematic net)
    for part in &board.board.parts {
        let Some(occurrence) = occurrences.get(&part.refdes) else {
            continue;
        };
        let board_pads: BTreeSet<String> = board_pins
            .keys()
            .filter(|(r, _)| r == &part.refdes)
            .map(|(_, p)| p.clone())
            .collect();
        if let Some(schematic_pads) = occurrence
            .footprint_ref
            .as_deref()
            .and_then(|f| pads_of(f, &schematic_library))
        {
            let only_board: Vec<_> = board_pads.difference(&schematic_pads).cloned().collect();
            let only_schematic: Vec<_> = schematic_pads.difference(&board_pads).cloned().collect();
            if !only_board.is_empty() || !only_schematic.is_empty() {
                report.footprint_differences.push(PartDifference {
                    refdes: part.refdes.clone(),
                    board_footprint: Some(part.footprint_ref.clone()),
                    schematic_footprint: occurrence.footprint_ref.clone(),
                    pads_only_on_board: only_board,
                    pads_only_in_schematic_footprint: only_schematic,
                });
            }
        }
        // Every pin either side connects.
        let mut pins = board_pads.clone();
        let prefix = format!("{}:", occurrence.path);
        pins.extend(
            net_of
                .keys()
                .filter_map(|k| k.strip_prefix(&prefix))
                .map(str::to_string),
        );
        for pin in pins {
            let board_net = board_pins
                .get(&(part.refdes.clone(), pin.clone()))
                .cloned()
                .flatten();
            let schematic_net =
                connection(net_of.get(&format!("{prefix}{pin}"))).map(str::to_string);
            match (&board_net, &schematic_net) {
                (Some(b), Some(s)) => {
                    report.compared_pins += 1;
                    edges.insert((b.clone(), s.clone()));
                }
                (None, None) => {}
                _ => report.pin_differences.push(PinDifference {
                    refdes: part.refdes.clone(),
                    pin,
                    board_net,
                    schematic_net,
                }),
            }
        }
    }
    // Pins of the same board net must all land in one schematic net, and the
    // reverse: union the bipartite edges into groups.
    let mut parent = BTreeMap::<String, String>::new();
    fn find(parent: &mut BTreeMap<String, String>, x: &str) -> String {
        let p = parent
            .entry(x.to_string())
            .or_insert_with(|| x.to_string())
            .clone();
        if p == x {
            return p;
        }
        let root = find(parent, &p);
        parent.insert(x.to_string(), root.clone());
        root
    }
    for (b, s) in &edges {
        let (rb, rs) = (
            find(&mut parent, &format!("b:{b}")),
            find(&mut parent, &format!("s:{s}")),
        );
        if rb != rs {
            parent.insert(rb, rs);
        }
    }
    let mut groups = BTreeMap::<String, (BTreeSet<String>, BTreeSet<String>)>::new();
    for (b, s) in &edges {
        let root = find(&mut parent, &format!("b:{b}"));
        let g = groups.entry(root).or_default();
        g.0.insert(b.clone());
        g.1.insert(s.clone());
    }
    report.board_nets = board_pins.values().flatten().collect::<BTreeSet<_>>().len();
    report.schematic_nets = net_of
        .values()
        .filter_map(|n| connection(Some(n)))
        .collect::<BTreeSet<_>>()
        .len();
    for (board_nets, schematic_nets) in groups.into_values() {
        if board_nets.len() == 1 && schematic_nets.len() == 1 {
            let (b, s) = (board_nets.first().unwrap(), schematic_nets.first().unwrap());
            if b == s {
                report.identical_nets += 1;
            } else {
                report.renamed_nets.insert(b.clone(), s.clone());
            }
        } else {
            let pins = edges.iter().filter(|(b, _)| board_nets.contains(b)).count();
            report.split_or_merged_nets.push(NetGroup {
                board_nets: board_nets.into_iter().collect(),
                schematic_nets: schematic_nets.into_iter().collect(),
                pins,
            });
        }
    }
    report.bindable = report.board_only_parts.is_empty()
        && report.schematic_only_parts.is_empty()
        && report.duplicate_refdes.is_empty()
        && report.footprint_differences.is_empty()
        && report.split_or_merged_nets.is_empty()
        && report.pin_differences.is_empty();
    (report, occurrences)
}

/// The board joined to the schematic, or `None` when the report shows any
/// difference. Copper, footprints, rules and stackup stay the board's;
/// parts point at their schematic occurrences; renamed nets take the
/// schematic's names on copper and zones.
pub(crate) fn bind(
    schematic: &Project,
    board: &Project,
    accept_board_footprints: &[String],
) -> (BindingReport, Option<Project>) {
    // `schematic` is already rooted at the module the board realises.
    let (mut report, occurrences) = compare(schematic, board);
    // A footprint the schematic does not assign binds only when named.
    report.bindable &= report
        .footprint_only_on_board
        .iter()
        .all(|r| accept_board_footprints.contains(r));
    if !report.bindable {
        return (report, None);
    }
    let mut bound = board.clone();
    bound.schematic = schematic.schematic.clone();
    bound.constraints = schematic.constraints.clone();
    // Schematic symbols and footprints, plus the board's exact footprints.
    let mut library = schematic.library.clone();
    for (id, fp) in &board.library.footprints {
        library
            .footprints
            .entry(id.clone())
            .or_insert_with(|| fp.clone());
    }
    bound.library = library;
    for part in &mut bound.board.parts {
        let occurrence = &occurrences[&part.refdes];
        part.component_id = occurrence.component_id.clone();
        part.component_path = Some(occurrence.path.clone());
        part.source_key = None;
    }
    let rename = |net: &mut Option<String>| {
        if let Some(new) = net.as_ref().and_then(|n| report.renamed_nets.get(n)) {
            *net = Some(new.clone());
        }
    };
    for trace in &mut bound.board.traces {
        rename(&mut trace.net_name);
    }
    for via in &mut bound.board.vias {
        rename(&mut via.net_name);
    }
    for zone in &mut bound.board.zones {
        if let Some(new) = report.renamed_nets.get(&zone.net_name) {
            zone.net_name = new.clone();
        }
    }
    // Saved native fills are fingerprinted with the schematic nets. Every pad
    // keeps its electrical net (proven above), so a fill that was valid for
    // the board stays valid for the bound project.
    if crate::common::imported_zones::valid(board) {
        let fingerprint = crate::common::imported_zones::board_fingerprint(&bound);
        if let Some(fills) = bound.board.imported_zone_fills.as_mut() {
            fills.board_fingerprint = fingerprint;
        }
    }
    (report, Some(bound))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R1–R2 on net A (track on F.Cu), R2–R3 on net B, R3.2 unconnected.
    fn board() -> Project {
        let fp = |r: &str, x: f64, a: &str, b: &str| {
            format!(
                r#"(footprint "T:R" (layer "F.Cu") (at {x} 0) (property "Reference" "{r}")
                  (pad "1" smd rect (at -1 0) (size 0.6 0.6) (layers "F.Cu") {a})
                  (pad "2" smd rect (at 1 0) (size 0.6 0.6) (layers "F.Cu") {b}))"#
            )
        };
        let text = format!(
            r#"(kicad_pcb (version 20260206) (generator "pcbnew") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
              {} {} {}
              (segment (start 1 0) (end 9 0) (width 0.2) (layer "F.Cu") (net "A")))"#,
            fp("R1", 0., "", r#"(net "A")"#),
            fp("R2", 10., r#"(net "A")"#, r#"(net "B")"#),
            fp(
                "R3",
                20.,
                r#"(net "B")"#,
                r#"(net "unconnected-(R3-Pad2)")"#
            ),
        );
        crate::kicad_import::read_with_text(&text).unwrap()
    }

    /// Edit the top module's nets, then refresh the flat legacy view.
    fn edit_nets(project: &mut Project, edit: impl FnOnce(&mut Vec<core_rs::HierarchicalNet>)) {
        let top = project.schematic.top_module_id.clone();
        edit(&mut project.schematic.modules.get_mut(&top).unwrap().nets);
        project.schematic.synchronize_legacy_view_from_top();
    }

    fn pin(component_id: &str, pin: &str) -> core_rs::NetEndpoint {
        core_rs::NetEndpoint::ComponentPin {
            component_id: component_id.into(),
            pin: pin.into(),
        }
    }

    #[test]
    fn a_board_binds_to_the_schematic_it_was_drawn_from() {
        let board = board();
        let (report, bound) = bind(&board, &board, &[]);
        assert!(report.bindable, "{report:?}");
        assert_eq!(
            (
                report.matched_parts,
                report.identical_nets,
                report.board_nets
            ),
            (3, 2, 2)
        );
        let bound = bound.unwrap();
        assert!(bound.board.parts.iter().all(|p| p.component_path.is_some()));
    }

    #[test]
    fn a_renamed_net_binds_and_renames_the_copper() {
        let board = board();
        let mut schematic = board.clone();
        edit_nets(&mut schematic, |nets| {
            nets.iter_mut().find(|n| n.name == "A").unwrap().name = "SIG_A".into()
        });
        let (report, bound) = bind(&schematic, &board, &[]);
        assert!(report.bindable, "{report:?}");
        assert_eq!(
            report.renamed_nets.get("A").map(String::as_str),
            Some("SIG_A")
        );
        let bound = bound.unwrap();
        assert!(bound
            .board
            .traces
            .iter()
            .filter(|t| t.layer == "front_copper")
            .all(|t| t.net_name.as_deref() == Some("SIG_A")));
        // The bound board is fully connected under the schematic's nets.
        let connectivity = crate::common::connectivity::board_connectivity(&bound, &library(&bound));
        let a = connectivity
            .nets
            .iter()
            .find(|n| n.net_name == "SIG_A")
            .unwrap();
        assert_eq!((a.required_segments, a.connected_segments), (1, 1));
    }

    #[test]
    fn a_pin_on_a_different_net_or_a_missing_part_blocks_binding() {
        let board = board();
        // R3.1 moved from B to A: B's pins split across schematic nets.
        let mut moved = board.clone();
        let r3 = board
            .board
            .parts
            .iter()
            .find(|p| p.refdes == "R3")
            .unwrap()
            .component_id
            .clone();
        edit_nets(&mut moved, |nets| {
            nets.iter_mut().find(|n| n.name == "B").unwrap().endpoints.retain(|e| {
                !matches!(e, core_rs::NetEndpoint::ComponentPin { component_id, pin } if component_id == &r3 && pin == "1")
            });
            nets.iter_mut()
                .find(|n| n.name == "A")
                .unwrap()
                .endpoints
                .push(pin(&r3, "1"));
        });
        let (report, bound) = bind(&moved, &board, &[]);
        assert!(!report.bindable && bound.is_none());
        assert_eq!(report.split_or_merged_nets.len(), 1, "{report:?}");
        // A schematic that connects R3.2 differs pin by pin.
        let mut connected = board.clone();
        edit_nets(&mut connected, |nets| {
            nets.retain(|n| !n.name.starts_with("unconnected-("));
            nets.iter_mut()
                .find(|n| n.name == "B")
                .unwrap()
                .endpoints
                .push(pin(&r3, "2"));
        });
        let (report, _) = bind(&connected, &board, &[]);
        assert_eq!(report.pin_differences.len(), 1, "{report:?}");
        assert_eq!(
            report.pin_differences[0].schematic_net.as_deref(),
            Some("B")
        );
        // A board part the schematic lacks.
        let mut extra = board.clone();
        extra.board.parts[0].refdes = "R99".into();
        let (report, _) = bind(&board, &extra, &[]);
        assert_eq!(
            (
                report.board_only_parts.clone(),
                report.schematic_only_parts.clone()
            ),
            (vec!["R99".to_string()], vec!["R1".to_string()])
        );
        assert!(!report.bindable);
    }

}
