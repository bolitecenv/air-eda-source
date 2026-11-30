//! Net classes and per-via-type size rules carried over from source CAD.
//!
//! A project without them is judged exactly as before: every lookup falls back
//! to the board-wide values in [`DesignRulesConfig`]. All values are canvas
//! units (10 = 1 mm).
use crate::model::{BoardVia, DesignRulesConfig, ViaKind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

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

