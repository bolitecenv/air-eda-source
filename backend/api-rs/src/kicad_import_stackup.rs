//! KiCad `(setup (stackup …))` → [`BoardStackup`]. Anything without an exact
//! counterpart (dielectric sub-layers, unknown layer types or attributes)
//! leaves the stackup unimported and is reported, never approximated.
use super::{atom, layer, SExpr};
use core_rs::{BoardStackup, StackupLayer, StackupLayerKind};

fn kind(text: &str) -> Option<StackupLayerKind> {
    Some(match text {
        "copper" => StackupLayerKind::Copper,
        "core" => StackupLayerKind::Core,
        "prepreg" => StackupLayerKind::Prepreg,
        "Top Solder Mask" | "Bottom Solder Mask" => StackupLayerKind::SolderMask,
        "Top Solder Paste" | "Bottom Solder Paste" => StackupLayerKind::SolderPaste,
        "Top Silk Screen" | "Bottom Silk Screen" => StackupLayerKind::Silkscreen,
        _ => return None,
    })
}

fn yes(node: &[SExpr]) -> Option<bool> {
    match node.get(1).map(atom) {
        Some("yes") => Some(true),
        Some("no") => Some(false),
        _ => None,
    }
}

/// The stackup, or every reason it cannot be represented.
pub(super) fn parse(
    stackup: &[SExpr],
    board_thickness_mm: Option<f64>,
) -> Result<BoardStackup, Vec<String>> {
    let mut result = BoardStackup {
        board_thickness_mm,
        ..Default::default()
    };
    let mut unsupported = Vec::new();
    for node in &stackup[1..] {
        let Some(list) = node.as_list() else {
            unsupported.push(format!("stackup token {}", atom(node)));
            continue;
        };
        let head = list.first().map(atom).unwrap_or("");
        match head {
            "layer" => {
                let name = list.get(1).map(atom).unwrap_or("").to_string();
                let mut entry = StackupLayer {
                    name: name.clone(),
                    kind: StackupLayerKind::Copper,
                    copper_layer: None,
                    thickness_mm: None,
                    material: None,
                    epsilon_r: None,
                    loss_tangent: None,
                    color: None,
                };
                let mut known_kind = false;
                for item in &list[2..] {
                    let Some(attr) = item.as_list() else {
                        // `addsublayer` splits one dielectric into several materials.
                        unsupported.push(format!("{name}: {}", atom(item)));
                        continue;
                    };
                    let key = attr.first().map(atom).unwrap_or("");
                    let text = attr.get(1).map(atom).unwrap_or("");
                    let number = || text.parse::<f64>().ok().filter(|v| v.is_finite());
                    match key {
                        "type" => match kind(text) {
                            Some(k) => {
                                entry.kind = k;
                                known_kind = true;
                            }
                            None => unsupported.push(format!("{name}: layer type '{text}'")),
                        },
                        "thickness" => entry.thickness_mm = number(),
                        "material" => entry.material = Some(text.to_string()),
                        "epsilon_r" => entry.epsilon_r = number(),
                        "loss_tangent" => entry.loss_tangent = number(),
                        "color" => entry.color = Some(text.to_string()),
                        other => unsupported.push(format!("{name}: {other}")),
                    }
                }
                if !known_kind {
                    if !unsupported
                        .iter()
                        .any(|u| u.starts_with(&format!("{name}: layer type")))
                    {
                        unsupported.push(format!("{name}: no layer type"));
                    }
                    continue;
                }
                if entry.kind == StackupLayerKind::Copper {
                    entry.copper_layer = layer(&name).filter(|l| l.ends_with("_copper"));
                    if entry.copper_layer.is_none() {
                        unsupported.push(format!("{name}: copper layer name"));
                    }
                }
                result.layers.push(entry);
            }
            "copper_finish" => result.copper_finish = list.get(1).map(|v| atom(v).to_string()),
            "dielectric_constraints" => result.impedance_controlled = yes(list).unwrap_or(false),
            "edge_connector" => match list.get(1).map(atom) {
                Some("yes") => result.edge_connector = true,
                Some("bevelled") => {
                    result.edge_connector = true;
                    result.edge_connector_bevelled = true;
                }
                Some("no") => {}
                other => unsupported.push(format!("edge_connector {other:?}")),
            },
            "castellated_pads" => result.castellated_pads = yes(list).unwrap_or(false),
            "edge_plating" => result.edge_plating = yes(list).unwrap_or(false),
            other => unsupported.push(format!("stackup {other}")),
        }
    }
    if unsupported.is_empty() {
        Ok(result)
    } else {
        Err(unsupported)
    }
}
