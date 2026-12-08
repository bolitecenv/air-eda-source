//! Physical board stackup: the copper, dielectric, mask and legend layers a
//! fabricator builds, top to bottom. Planar geometry stays in canvas units;
//! these thicknesses are physical and kept in millimetres.
use crate::model::copper_layer_names;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StackupLayerKind {
    Copper,
    /// Pre-cured laminate between copper foils.
    Core,
    /// Bonding sheet cured during lamination.
    Prepreg,
    SolderMask,
    SolderPaste,
    Silkscreen,
}

impl StackupLayerKind {
    pub fn is_dielectric(self) -> bool {
        matches!(self, Self::Core | Self::Prepreg)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StackupLayer {
    /// The source CAD's layer name ("F.Cu", "dielectric 1", "F.Mask").
    pub name: String,
    pub kind: StackupLayerKind,
    /// The AIR-eda copper layer ("front_copper" …) for a copper layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copper_layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epsilon_r: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loss_tangent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardStackup {
    /// Top to bottom.
    pub layers: Vec<StackupLayer>,
    /// Finished board thickness declared by the source, millimetres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_thickness_mm: Option<f64>,
    /// Surface finish, e.g. "ENIG", "HAL lead-free".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copper_finish: Option<String>,
    /// Dielectric materials and thicknesses are binding (impedance control).
    #[serde(default)]
    pub impedance_controlled: bool,
    /// Card-edge connector fingers, and whether the edge is bevelled.
    #[serde(default)]
    pub edge_connector: bool,
    #[serde(default)]
    pub edge_connector_bevelled: bool,
    #[serde(default)]
    pub castellated_pads: bool,
    #[serde(default)]
    pub edge_plating: bool,
}

impl BoardStackup {
    pub fn copper(&self) -> impl Iterator<Item = &StackupLayer> {
        self.layers.iter().filter(|l| l.kind == StackupLayerKind::Copper)
    }

    /// Copper plus dielectric: the laminated thickness, without mask or legend.
    pub fn laminated_thickness_mm(&self) -> f64 {
        self.layers
            .iter()
            .filter(|l| l.kind == StackupLayerKind::Copper || l.kind.is_dielectric())
            .filter_map(|l| l.thickness_mm)
            .sum()
    }

    /// Dielectric a hole between two copper layers drills through, in mm.
    pub fn dielectric_between_mm(&self, from: &str, to: &str) -> Option<f64> {
        let position = |name: &str| {
            self.layers.iter().position(|l| l.copper_layer.as_deref() == Some(name))
        };
        let (a, b) = (position(from)?, position(to)?);
        let (a, b) = (a.min(b), a.max(b));
        Some(
            self.layers[a..=b]
                .iter()
                .filter(|l| l.kind.is_dielectric())
                .filter_map(|l| l.thickness_mm)
                .sum(),
        )
    }

    /// Ways this stackup cannot be built as the board describes. Empty: OK.
    pub fn problems(&self, layer_count: usize) -> Vec<String> {
        let mut problems = Vec::new();
        let expected = copper_layer_names(layer_count);
        let copper: Vec<_> = self.copper().map(|l| l.copper_layer.clone().unwrap_or_default()).collect();
        if copper != expected {
            problems.push(format!(
                "copper layers {:?} do not match the board's {} copper layers {:?}",
                copper,
                expected.len(),
                expected
            ));
        }
        // Exactly one run of dielectric between consecutive copper layers,
        // and none outside the outer copper.
        let positions: Vec<usize> = self
            .layers
            .iter()
            .enumerate()
            .filter(|(_, l)| l.kind == StackupLayerKind::Copper)
            .map(|(i, _)| i)
            .collect();
        for pair in positions.windows(2) {
            if !self.layers[pair[0] + 1..pair[1]].iter().any(|l| l.kind.is_dielectric()) {
                problems.push(format!(
                    "no dielectric between {} and {}",
                    self.layers[pair[0]].name, self.layers[pair[1]].name
                ));
            }
            if self.layers[pair[0] + 1..pair[1]].iter().any(|l| !l.kind.is_dielectric()) {
                problems.push(format!(
                    "a non-dielectric layer sits between {} and {}",
                    self.layers[pair[0]].name, self.layers[pair[1]].name
                ));
            }
        }
        if let (Some(first), Some(last)) = (positions.first(), positions.last()) {
            if self.layers[..*first].iter().chain(&self.layers[last + 1..]).any(|l| l.kind.is_dielectric()) {
                problems.push("dielectric outside the outer copper layers".into());
            }
        }
        for layer in &self.layers {
            let needs_thickness = layer.kind == StackupLayerKind::Copper || layer.kind.is_dielectric();
            match layer.thickness_mm {
                Some(t) if !(t.is_finite() && t > 0.0) => {
                    problems.push(format!("{} has a non-positive thickness", layer.name))
                }
                None if needs_thickness => problems.push(format!("{} has no thickness", layer.name)),
                _ => {}
            }
            if let Some(e) = layer.epsilon_r {
                if !(e.is_finite() && e >= 1.0) {
                    problems.push(format!("{} has an invalid relative permittivity {e}", layer.name));
                }
            }
            if self.impedance_controlled && layer.kind.is_dielectric() && layer.epsilon_r.is_none() {
                problems.push(format!("{} has no relative permittivity, but the stackup is impedance controlled", layer.name));
            }
        }
        problems
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(name: &str, kind: StackupLayerKind, copper: Option<&str>, t: f64) -> StackupLayer {
        StackupLayer {
            name: name.into(),
            kind,
            copper_layer: copper.map(str::to_string),
            thickness_mm: Some(t),
            material: None,
            epsilon_r: None,
            loss_tangent: None,
            color: None,
        }
    }

    fn four_layer() -> BoardStackup {
        use StackupLayerKind::*;
        BoardStackup {
            layers: vec![
                layer("F.Mask", SolderMask, None, 0.015),
                layer("F.Cu", Copper, Some("front_copper"), 0.035),
                layer("d1", Prepreg, None, 0.1),
                layer("In1.Cu", Copper, Some("in1_copper"), 0.018),
                layer("d2", Core, None, 1.2),
                layer("In2.Cu", Copper, Some("in2_copper"), 0.018),
                layer("d3", Prepreg, None, 0.1),
                layer("B.Cu", Copper, Some("back_copper"), 0.035),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn a_consistent_stackup_has_no_problems_and_measures_its_drill_depths() {
        let s = four_layer();
        assert!(s.problems(4).is_empty(), "{:?}", s.problems(4));
        assert!((s.laminated_thickness_mm() - 1.506).abs() < 1e-9);
        assert_eq!(s.dielectric_between_mm("front_copper", "in1_copper"), Some(0.1));
        assert!((s.dielectric_between_mm("back_copper", "in1_copper").unwrap() - 1.3).abs() < 1e-9);
    }

    #[test]
    fn layer_count_order_dielectric_and_thickness_mismatches_are_reported() {
        let s = four_layer();
        assert!(s.problems(6)[0].contains("do not match"));
        let mut missing = four_layer();
        missing.layers.remove(4);
        assert!(missing.problems(4).iter().any(|p| p.contains("no dielectric between In1.Cu and In2.Cu")));
        let mut thin = four_layer();
        thin.layers[2].thickness_mm = Some(0.0);
        assert!(thin.problems(4).iter().any(|p| p.contains("d1 has a non-positive thickness")));
        let mut controlled = four_layer();
        controlled.impedance_controlled = true;
        assert!(controlled.problems(4).iter().any(|p| p.contains("permittivity")));
    }
}
