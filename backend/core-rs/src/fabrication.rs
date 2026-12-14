//! A saved order specification, separate from optional measured/supplier stack data.
//! Supported subset of https://jlcpcb.com/help/article/hdi-pcb-capabilities-faq
//! and https://jlcpcb.com/capabilities/pcb-capabilities. Defaults include design margin.
use crate::{BoardStackup, DesignRulesConfig, Project};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FabricationProfile {
    pub layer_count: usize,
    /// Zero selects standard FR-4. Positive values specify symmetric build-up.
    pub hdi_steps: usize,
    pub finish: Finish,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_mm: Option<f64>,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Finish {
    ENIG,
    #[serde(rename = "Lead-free HASL")]
    LeadFreeHasl,
    OSP,
}
impl Finish {
    pub fn name(self) -> &'static str {
        match self {
            Self::ENIG => "ENIG",
            Self::LeadFreeHasl => "Lead-free HASL",
            Self::OSP => "OSP",
        }
    }
}
impl FabricationProfile {
    pub fn rules(self, old: &DesignRulesConfig) -> Result<DesignRulesConfig, String> {
        self.validate()?;
        let mut r = match (self.hdi_steps, self.layer_count) {
            (0, 2) => DesignRulesConfig::jlcpcb_default(),
            (0, 4) => DesignRulesConfig::jlcpcb_four_layer(),
            (0, _) => DesignRulesConfig {
                preset: "JLCPCB Standard Multilayer".into(),
                default_track_width: 1.5,
                default_via_diameter: 4.5,
                default_via_drill: 2.5,
                ..DesignRulesConfig::jlcpcb_four_layer()
            },
            (steps, _) => DesignRulesConfig::jlcpcb_hdi(steps),
        };
        r.fabrication_profile = Some(self);
        r.hdi_enig_requirements = self.hdi_steps > 0;
        r.jlcdfm_assembly_checks = true;
        r.preserve_design_intent(old);
        Ok(r)
    }
    fn validate(self) -> Result<(), String> {
        let n = self.layer_count;
        if !(2..=20).contains(&n) || n % 2 != 0 || self.hdi_steps > 3 || 2 * self.hdi_steps + 2 > n
        {
            return Err(
                "Choose 2–20 even copper layers, 0–3 HDI steps and at least two core layers".into(),
            );
        }
        if self.hdi_steps > 0 && self.finish != Finish::ENIG {
            return Err("HDI requires ENIG".into());
        }
        if let Some(t) = self.thickness_mm {
            let valid = if self.hdi_steps > 0 {
                (0.5..=3.).contains(&t) && (t != 0.5 || n == 4)
            } else {
                [0.4, 0.6, 0.8, 1., 1.2, 1.6, 2.].contains(&t)
                    || (n >= 12 && (2.5..=4.5).contains(&t))
            };
            if !valid {
                return Err("Unsupported thickness for this JLCPCB profile".into());
            }
        }
        Ok(())
    }
    pub fn check(
        self,
        layers: usize,
        rules: &DesignRulesConfig,
        stack: Option<&BoardStackup>,
    ) -> Result<(), String> {
        self.validate()?;
        if self.hdi_steps > 0 && !rules.hdi_enig_requirements && stack.is_none() {
            return Err("HDI requires ENIG build-up requirements or physical stack data".into());
        }
        if self.layer_count != layers || rules.hdi_steps.unwrap_or(0) != self.hdi_steps {
            return Err(
                "Reapply the fabrication profile for the current copper layer count and build-up"
                    .into(),
            );
        }
        if rules.preset != "Custom" {
            let expected = match (self.hdi_steps, layers) {
                (0, 2) => "JLCPCB 2-layer".to_owned(),
                (0, 4) => "JLCPCB 4-layer".to_owned(),
                (0, _) => "JLCPCB Standard Multilayer".to_owned(),
                (n, _) => format!("JLCPCB HDI {n}-step"),
            };
            if rules.preset != expected {
                return Err("Preset conflicts with fabrication profile".into());
            }
        }
        let minimum = if self.hdi_steps > 0 {
            0.762
        } else if layers == 2 {
            1.5
        } else {
            0.9
        };
        if rules.min_track_width < minimum || rules.min_clearance < minimum {
            return Err(format!(
                "Minimum track width and clearance for this profile are {} mm",
                minimum / 10.
            ));
        }
        if let Some(s) = stack {
            if let Some(problem) = s.problems(layers).first() {
                return Err(problem.clone());
            }
            if s.layers
                .iter()
                .any(|l| l.loss_tangent.is_some_and(|v| !v.is_finite() || v < 0.))
            {
                return Err("Loss tangent must be finite and nonnegative".into());
            }
            if let Some(t) = s.board_thickness_mm {
                Self {
                    thickness_mm: Some(t),
                    ..self
                }
                .validate()?;
                if s.laminated_thickness_mm() > t * 1.1 + 1e-8 {
                    return Err(
                        "Copper and dielectric exceed the declared board thickness by over 10%"
                            .into(),
                    );
                }
            }
            if let Some((first, last)) = rules.hdi_core(layers) {
                let names = crate::copper_layer_names(layers);
                for i in (0..first).chain(last..layers - 1) {
                    let d = s
                        .dielectric_between_mm(&names[i], &names[i + 1])
                        .unwrap_or_default();
                    if !(0.05..=0.125).contains(&d) {
                        return Err(format!("HDI laser dielectric L{}–L{} must be 0.05–0.125 mm for the supported drills",i+1,i+2));
                    }
                }
                if s.dielectric_between_mm(&names[first], &names[last])
                    .unwrap_or_default()
                    < 0.3 - 1e-8
                {
                    return Err("HDI core dielectric must be at least 0.30 mm".into());
                }
            }
            if !s
                .copper_finish
                .as_ref()
                .is_some_and(|f| f.eq_ignore_ascii_case(self.finish.name()))
            {
                return Err("Stackup finish differs from the fabrication profile".into());
            }
            if let Some(t) = self.thickness_mm {
                if !s
                    .board_thickness_mm
                    .is_some_and(|actual| (actual - t).abs() < 1e-6)
                {
                    return Err("Stackup thickness differs from the fabrication profile".into());
                }
            }
        }
        Ok(())
    }
}
impl DesignRulesConfig {
    pub fn preserve_design_intent(&mut self, old: &Self) {
        self.via_in_pad_tolerance_mm = old.via_in_pad_tolerance_mm;
        self.via_in_pad_plan = old.via_in_pad_plan;
        self.jlcdfm_assembly_checks |= old.jlcdfm_assembly_checks;
        self.dfm_process_approvals = old.dfm_process_approvals.clone();
        self.dfm_owner_process_acceptances = old.dfm_owner_process_acceptances.clone();
        self.net_classes = old.net_classes.clone();
        self.net_class_assignments = old.net_class_assignments.clone();
        self.via_size_rules = old.via_size_rules.clone();
        self.min_hole_clearance = old.min_hole_clearance;
        self.min_pth_annular_width = old.min_pth_annular_width;
    }
}
impl Project {
    pub fn initialize_fabrication(&mut self, profile: FabricationProfile) -> Result<(), String> {
        self.design_rules = profile.rules(&self.design_rules)?;
        self.board.layer_count = profile.layer_count;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_supported_stack_round_trips_and_rejects_layer_drift() {
        for layer_count in (2..=20).step_by(2) {
            for hdi_steps in 0..=4 {
                let f = FabricationProfile {
                    layer_count,
                    hdi_steps,
                    finish: Finish::ENIG,
                    thickness_mm: Some(1.6),
                };
                let mut p = Project::new("test");
                let res = p.initialize_fabrication(f);
                assert_eq!(
                    res.is_ok(),
                    hdi_steps <= 3 && layer_count >= 2 * hdi_steps + 2
                );
                if res.is_err() {
                    continue;
                }
                let rules: DesignRulesConfig =
                    serde_json::from_value(serde_json::to_value(&p.design_rules).unwrap()).unwrap();
                assert_eq!(rules.fabrication_profile, Some(f));
                rules.validate().unwrap();
                assert!(f.check(layer_count, &rules, None).is_ok());
                assert!(f.check(layer_count + 2, &rules, None).is_err());
                assert_eq!(rules.hdi_steps.unwrap_or(0), hdi_steps);
                assert!(rules.jlcdfm_assembly_checks);
            }
        }
    }
    #[test]
    fn rejects_incompatible_process_or_finish() {
        let f = FabricationProfile {
            layer_count: 12,
            hdi_steps: 3,
            finish: Finish::ENIG,
            thickness_mm: None,
        };
        for invalid in [
            FabricationProfile {
                finish: Finish::OSP,
                ..f
            },
            FabricationProfile {
                layer_count: 7,
                ..f
            },
            FabricationProfile {
                thickness_mm: Some(0.5),
                ..f
            },
        ] {
            assert!(invalid.validate().is_err());
        }
    }
}
