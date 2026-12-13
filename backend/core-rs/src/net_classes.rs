//! Net classes and per-via-type size rules carried over from source CAD.
//!
//! A project without them is judged exactly as before: every lookup falls back
//! to the board-wide values in [`DesignRulesConfig`]. All values are canvas
//! units (10 = 1 mm).
use crate::model::{BoardDiffPairConstraint, BoardVia, DesignRulesConfig, ViaKind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// True when two optional net names identify the same connected net.
/// Unassigned copper (`None`) never shares a net with another `None`.
pub fn same_net(a: Option<&str>, b: Option<&str>) -> bool {
    a.is_some() && a == b
}

/// KiCad's catch-all class: it applies to every net no pattern assigns, and
/// fills any field the matching classes leave unset.
pub const DEFAULT_NET_CLASS: &str = "Default";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NetClass {
    pub name: String,
    /// When several classes match one net, the lower number wins per field.
    #[serde(default)]
    pub priority: i64,
    /// Different-net copper clearance; the larger of the two nets' values
    /// applies, never less than the board-wide rule for that item pair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance: Option<f64>,
    // Routing defaults for new copper. DRC does not enforce them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_diameter: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_drill: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microvia_diameter: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microvia_drill: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_pair_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_pair_gap: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_pair_via_gap: Option<f64>,
}

/// Assigns `net_class` to every net matching `pattern`: an exact name, or an
/// anchored wildcard with `*` (any run) and `?` (one character).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetClassAssignment {
    pub pattern: String,
    pub net_class: String,
}

/// Size limits for the vias of the listed kinds (empty = every via). Rules
/// are ordered; for each limit the last rule that sets it for a via wins,
/// matching KiCad custom-rule precedence.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ViaSizeRule {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub via_kinds: Vec<ViaKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_diameter: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_drill: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_drill: Option<f64>,
    /// Smallest (land diameter − drill) / 2 over the layers the via reaches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_annular_width: Option<f64>,
}

/// The limits that apply to one via after rule precedence.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViaSizeLimits {
    pub min_diameter: Option<(f64, String)>,
    pub min_drill: Option<(f64, String)>,
    pub max_drill: Option<(f64, String)>,
    pub min_annular_width: Option<(f64, String)>,
}

/// Anchored `*` / `?` wildcard match. Without wildcards this is equality.
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// Per-net clearance resolved once for a check run.
pub struct NetClassClearances {
    by_net: HashMap<String, f64>,
    fallback: f64,
}

impl NetClassClearances {
    /// The net's class clearance, 0 when no class sets one.
    pub fn of(&self, net: Option<&str>) -> f64 {
        net.and_then(|n| self.by_net.get(n)).copied().unwrap_or(self.fallback)
    }

    /// `base` raised to either net's class clearance.
    pub fn between(&self, base: f64, a: Option<&str>, b: Option<&str>) -> f64 {
        base.max(self.of(a)).max(self.of(b))
    }

    pub fn is_empty(&self) -> bool {
        self.by_net.is_empty() && self.fallback == 0.0
    }
}

/// Single-source clearance rule resolver combining board design rules,
/// differential-pair partner overrides, and per-net class elevations.
pub struct ClearancePolicy<'a> {
    rules: &'a DesignRulesConfig,
    classes: NetClassClearances,
}

impl<'a> ClearancePolicy<'a> {
    pub fn new(rules: &'a DesignRulesConfig, classes: NetClassClearances) -> Self {
        Self { rules, classes }
    }

    pub fn for_nets<'b>(
        rules: &'a DesignRulesConfig,
        nets: impl IntoIterator<Item = &'b str>,
    ) -> Self {
        Self {
            rules,
            classes: rules.net_class_clearances(nets),
        }
    }

    pub fn rules(&self) -> &'a DesignRulesConfig {
        self.rules
    }

    pub fn classes(&self) -> &NetClassClearances {
        &self.classes
    }

    /// Track-to-track clearance between two foreign nets, returning `(spacing, is_diff_pair)`.
    pub fn track_track(
        &self,
        net_a: Option<&str>,
        net_b: Option<&str>,
        diff_pairs: &[BoardDiffPairConstraint],
    ) -> (f64, bool) {
        if let (Some(a), Some(b)) = (net_a, net_b) {
            if let Some(pair) = diff_pairs.iter().find(|pair| {
                (pair.plus_net == a && pair.minus_net == b)
                    || (pair.minus_net == a && pair.plus_net == b)
            }) {
                return (pair.spacing, true);
            }
        }
        (
            self.classes.between(self.rules.min_clearance, net_a, net_b),
            false,
        )
    }

    /// Track-to-pad clearance using SMD (`min_pad_track_clearance`) vs PTH (`min_pth_track_clearance`) + net classes.
    pub fn track_pad(&self, trace_net: Option<&str>, pad_net: Option<&str>, pad_plated: bool) -> f64 {
        self.classes
            .between(self.rules.pad_track_clearance(pad_plated), trace_net, pad_net)
    }

    /// Via-to-track copper clearance with net-class elevation.
    pub fn via_track(&self, via_net: Option<&str>, trace_net: Option<&str>) -> f64 {
        self.classes
            .between(self.rules.min_via_track_clearance, via_net, trace_net)
    }

    /// Via-to-pad clearance: same-net uses `min_clearance` (slit); foreign-net uses `min_via_pad_clearance` + net classes.
    pub fn via_pad(&self, via_net: Option<&str>, pad_net: Option<&str>) -> f64 {
        if same_net(via_net, pad_net) {
            self.rules.min_clearance
        } else {
            self.classes
                .between(self.rules.min_via_pad_clearance, via_net, pad_net)
        }
    }

    /// The provisional HDI land exception is for a laser via. A mechanical
    /// through barrel keeps the standard 0.20 mm foreign-pad clearance.
    pub fn via_pad_for(&self, via: Option<&str>, pad: Option<&str>, through: bool) -> f64 {
        let gap = self.via_pad(via, pad);
        if self.rules.hdi_steps.is_some() && through && !same_net(via, pad) {
            gap.max(2.0)
        } else {
            gap
        }
    }

    /// Via-to-via copper land clearance: same-net uses `min_via_clearance`; foreign-net raises via net classes.
    pub fn via_via_copper(&self, net_a: Option<&str>, net_b: Option<&str>) -> f64 {
        if same_net(net_a, net_b) {
            self.rules.min_via_clearance
        } else {
            self.classes
                .between(self.rules.min_via_clearance, net_a, net_b)
        }
    }

    /// Drilled hole-to-hole via clearance (applies to same-net and foreign-net alike).
    pub fn via_via_hole(&self) -> f64 {
        self.rules.min_via_hole_clearance
    }

    /// Required center-to-center distance between two vias accounting for both copper land and hole spacing.
    #[allow(clippy::too_many_arguments)]
    pub fn via_via_center_spacing(
        &self,
        d1: f64,
        drill1: f64,
        net1: Option<&str>,
        d2: f64,
        drill2: f64,
        net2: Option<&str>,
        drill_overlaps: bool,
    ) -> f64 {
        let copper = (d1 + d2) / 2.0 + self.via_via_copper(net1, net2);
        if drill_overlaps && drill1 > 0.0 && drill2 > 0.0 {
            copper.max((drill1 + drill2) / 2.0 + self.rules.via_hole_gap(same_net(net1, net2)))
        } else {
            copper
        }
    }

    pub fn hole_to_copper(&self) -> Option<f64> {
        self.rules.min_hole_clearance
    }

    pub fn edge(&self) -> f64 {
        self.rules.min_edge_clearance
    }
}

impl DesignRulesConfig {
    /// The classes that apply to `net`, highest precedence first; the
    /// catch-all class comes last.
    pub fn net_classes_of(&self, net: &str) -> Vec<&NetClass> {
        let mut found: Vec<&NetClass> = Vec::new();
        for assignment in &self.net_class_assignments {
            if wildcard_match(&assignment.pattern, net) {
                if let Some(class) = self.net_classes.iter().find(|c| c.name == assignment.net_class) {
                    if !found.iter().any(|f| f.name == class.name) {
                        found.push(class);
                    }
                }
            }
        }
        found.sort_by_key(|c| c.priority);
        if let Some(default) = self.net_classes.iter().find(|c| c.name == DEFAULT_NET_CLASS) {
            if !found.iter().any(|f| f.name == default.name) {
                found.push(default);
            }
        }
        found
    }

    /// One field of the net's effective class (first class that sets it).
    pub fn net_class_value(
        &self,
        net: Option<&str>,
        field: impl Fn(&NetClass) -> Option<f64>,
    ) -> Option<f64> {
        match net {
            Some(net) => self.net_classes_of(net).into_iter().find_map(field),
            None => self
                .net_classes
                .iter()
                .find(|c| c.name == DEFAULT_NET_CLASS)
                .and_then(field),
        }
    }

    pub fn net_class_clearances<'a>(
        &self,
        nets: impl IntoIterator<Item = &'a str>,
    ) -> NetClassClearances {
        let fallback = self.net_class_value(None, |c| c.clearance).unwrap_or(0.0);
        let mut by_net = HashMap::new();
        if !self.net_classes.is_empty() {
            for net in nets {
                if !by_net.contains_key(net) {
                    let value = self.net_class_value(Some(net), |c| c.clearance).unwrap_or(0.0);
                    by_net.insert(net.to_string(), value);
                }
            }
        }
        NetClassClearances { by_net, fallback }
    }

    pub fn via_size_limits(&self, via: &BoardVia) -> ViaSizeLimits {
        let kind = via.stack.as_ref().map_or(ViaKind::Through, |s| s.kind);
        let mut limits = ViaSizeLimits::default();
        for rule in &self.via_size_rules {
            if !rule.via_kinds.is_empty() && !rule.via_kinds.contains(&kind) {
                continue;
            }
            for (slot, value) in [
                (&mut limits.min_diameter, rule.min_diameter),
                (&mut limits.min_drill, rule.min_drill),
                (&mut limits.max_drill, rule.max_drill),
                (&mut limits.min_annular_width, rule.min_annular_width),
            ] {
                if let Some(value) = value {
                    *slot = Some((value, rule.name.clone()));
                }
            }
        }
        limits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_are_anchored() {
        assert!(wildcard_match("USB0_P", "USB0_P"));
        assert!(!wildcard_match("USB0_P", "USB0_P1"));
        assert!(wildcard_match("USB*_P", "USB10_P"));
        assert!(wildcard_match("DDR?_DQ*", "DDR0_DQA15"));
        assert!(!wildcard_match("DDR?_DQ*", "DDR10_DQA15"));
        assert!(wildcard_match("*", ""));
    }

    #[test]
    fn a_net_takes_each_field_from_its_highest_priority_class_then_default() {
        let rules = DesignRulesConfig {
            net_classes: vec![
                NetClass { name: DEFAULT_NET_CLASS.into(), priority: i64::MAX, clearance: Some(1.0), track_width: Some(2.0), ..Default::default() },
                NetClass { name: "USB".into(), priority: 0, track_width: Some(1.15), ..Default::default() },
                NetClass { name: "Wide".into(), priority: 5, clearance: Some(3.0), track_width: Some(4.0), ..Default::default() },
            ],
            net_class_assignments: vec![
                NetClassAssignment { pattern: "USB*".into(), net_class: "Wide".into() },
                NetClassAssignment { pattern: "USB0_P".into(), net_class: "USB".into() },
            ],
            ..Default::default()
        };
        assert_eq!(rules.net_class_value(Some("USB0_P"), |c| c.track_width), Some(1.15));
        assert_eq!(rules.net_class_value(Some("USB0_P"), |c| c.clearance), Some(3.0));
        assert_eq!(rules.net_class_value(Some("GND"), |c| c.clearance), Some(1.0));
        assert_eq!(rules.net_class_value(None, |c| c.track_width), Some(2.0));
        let clearances = rules.net_class_clearances(["USB0_P", "GND"]);
        assert_eq!(clearances.between(1.5, Some("GND"), Some("USB0_P")), 3.0);
        assert_eq!(clearances.between(1.5, Some("GND"), None), 1.5);
        assert!(DesignRulesConfig::default().net_class_clearances(["GND"]).is_empty());
    }

    #[test]
    fn the_last_via_rule_that_sets_a_limit_wins_for_that_kind() {
        let rules = DesignRulesConfig {
            via_size_rules: vec![
                ViaSizeRule { name: "all".into(), min_annular_width: Some(0.762), min_drill: Some(2.0), ..Default::default() },
                ViaSizeRule { name: "micro".into(), via_kinds: vec![ViaKind::Micro], min_drill: Some(1.0), max_drill: Some(1.5), ..Default::default() },
            ],
            ..Default::default()
        };
        let mut via = BoardVia { id: "v".into(), net_name: None, x: 0., y: 0., diameter: 2.75, drill: 1.0, stack: None };
        let through = rules.via_size_limits(&via);
        assert_eq!(through.min_drill, Some((2.0, "all".into())));
        assert_eq!(through.max_drill, None);
        via.stack = Some(crate::model::ViaStack {
            kind: ViaKind::Micro,
            start_layer: "front_copper".into(),
            end_layer: "in1_copper".into(),
            layer_diameters: Default::default(),
            filling: None,
            capping: None,
        });
        let micro = rules.via_size_limits(&via);
        assert_eq!(micro.min_drill, Some((1.0, "micro".into())));
        assert_eq!(micro.min_annular_width, Some((0.762, "all".into())));
    }

    #[test]
    fn clearance_policy_unifies_same_net_diff_pairs_pads_and_vias() {
        assert!(!same_net(None, None));
        assert!(!same_net(Some("A"), None));
        assert!(same_net(Some("GND"), Some("GND")));

        let rules = DesignRulesConfig {
            min_clearance: 1.5,
            min_pad_track_clearance: Some(1.0),
            min_pth_track_clearance: Some(2.8),
            min_via_clearance: 2.0,
            min_via_hole_clearance: 3.5,
            min_via_pad_clearance: 2.0,
            min_via_track_clearance: 2.0,
            net_classes: vec![NetClass {
                name: "HV".into(),
                priority: 0,
                clearance: Some(4.0),
                ..Default::default()
            }],
            net_class_assignments: vec![NetClassAssignment {
                pattern: "HV_*".into(),
                net_class: "HV".into(),
            }],
            ..Default::default()
        };
        let pairs = [BoardDiffPairConstraint {
            id: "dp1".into(),
            plus_net: "DP".into(),
            minus_net: "DN".into(),
            target_impedance_ohms: 90.0,
            spacing: 0.9,
            max_skew: 1.0,
            length_tolerance: 1.0,
            reference_layer: None,
        }];
        let policy = ClearancePolicy::for_nets(&rules, ["DP", "DN", "HV_1", "SIG"]);

        assert_eq!(policy.track_track(Some("DP"), Some("DN"), &pairs), (0.9, true));
        assert_eq!(policy.track_track(Some("HV_1"), Some("SIG"), &pairs), (4.0, false));
        assert_eq!(policy.track_pad(Some("SIG"), Some("DP"), false), 1.0);
        assert_eq!(policy.track_pad(Some("SIG"), Some("DP"), true), 2.8);
        assert_eq!(policy.track_pad(Some("HV_1"), Some("DP"), false), 4.0);
        assert_eq!(policy.via_pad(Some("SIG"), Some("SIG")), 1.5);
        assert_eq!(policy.via_pad(None, None), 2.0);
        assert_eq!(policy.via_pad(Some("HV_1"), Some("SIG")), 4.0);
        // Same-net vias with diameter=5.0, drill=3.0: copper center = 5.0 + 2.0 = 7.0,
        // while hole center = 3.0 + 3.5 = 6.5 -> copper wins; if min_via_hole_clearance=5.0 -> 8.0 wins.
        assert_eq!(
            policy.via_via_center_spacing(5.0, 3.0, Some("SIG"), 5.0, 3.0, Some("SIG"), true),
            7.0
        );
        assert_eq!(
            policy.via_via_center_spacing(5.0, 4.5, Some("SIG"), 5.0, 4.5, Some("SIG"), true),
            8.0
        );
        assert_eq!(
            policy.via_via_center_spacing(5.0, 4.5, Some("SIG"), 5.0, 4.5, Some("SIG"), false),
            7.0
        );
    }
}
