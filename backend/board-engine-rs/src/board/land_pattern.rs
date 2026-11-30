//! A footprint's land pattern as a shared 3D model is keyed and placed by.
//!
//! The same footprint reaches a board in different frames: a library
//! footprint is stored as drawn, while a KiCad import stores each instance
//! with its board rotation (and, on the back, its mirror) baked into the pad
//! coordinates. A contributed model is authored in the frame of the
//! footprint it was attached to, so it is placed on another instance by
//! registering the two land patterns: find the rotation (and mirror) that
//! carries the contributed pads onto the instance's pads, pin by pin.
//!
//! Frame: millimetres about the footprint's own origin, Y up (KiCad's 3D
//! frame), so the result plugs into the model placement unchanged.
use crate::library_state::FootprintModel;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const UNITS: f64 = 10.0;
/// Version tag of the fingerprint below; bump it if the rounding changes.
pub const FINGERPRINT_VERSION: &str = "lp1";
/// How far a registered pad centre may land from its counterpart.
pub const REGISTRATION_TOLERANCE_MM: f64 = 0.02;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanonicalPad {
    pub pin: String,
    /// Centre, mm about the footprint origin, Y up.
    pub x: f64,
    pub y: f64,
    /// Copper size, mm (as stored: an import swaps it for a quarter turn).
    pub w: f64,
    pub h: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hole: Option<f64>,
}

/// The pads of a stored footprint about `origin` (canvas units within the
/// stored box). `mirror` undoes a mirror the stored geometry carries.
pub fn canonical_pads(fp: &FootprintModel, origin: [f64; 2], mirror: bool) -> Vec<CanonicalPad> {
    fp.pads
        .iter()
        .map(|p| {
            let x = (p.x + p.width / 2.0 - origin[0]) / UNITS;
            let y = -(p.y + p.height / 2.0 - origin[1]) / UNITS;
            CanonicalPad {
                pin: p.pin.clone(),
                x,
                y: if mirror { -y } else { y },
                w: p.width / UNITS,
                h: p.height / UNITS,
                hole: p
                    .hole_diameter
                    .filter(|d| *d > 0.0)
                    .or_else(|| Some(p.hole_width?.min(p.hole_height?)).filter(|d| *d > 0.0))
                    .map(|d| d / UNITS),
            }
        })
        .collect()
}

fn hundredths(v: f64) -> i64 {
    (v * 100.0).round() as i64
}

/// A digest of the land pattern that ignores how the footprint is turned or
/// mirrored: per pad its pin, its distance from the origin, its copper size
/// (smaller side first) and its drill, to 0.01 mm.
pub fn fingerprint(pads: &[CanonicalPad]) -> String {
    let mut rows: Vec<String> = pads
        .iter()
        .map(|p| {
            let (a, b) = if p.w <= p.h { (p.w, p.h) } else { (p.h, p.w) };
            format!(
                "{}|{}|{}|{}|{}",
                p.pin,
                hundredths(p.x.hypot(p.y)),
                hundredths(a),
                hundredths(b),
                p.hole.map(hundredths).unwrap_or(0)
            )
        })
        .collect();
    rows.sort();
    let digest = Sha256::digest(rows.join("\n").as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("{FINGERPRINT_VERSION}:{hex}")
}

/// How a contributed land pattern lies on an instance: rotate it by
/// `rotation_deg` (counter-clockwise, Y up) after mirroring Y when `mirror`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Registration {
    pub rotation_deg: f64,
    pub mirror: bool,
    /// False when the pattern looks the same at every rotation (one pad on
    /// the origin): the rotation is then 0 by convention.
    pub rotation_determined: bool,
}

fn place(p: &CanonicalPad, cos: f64, sin: f64, mirror: bool) -> [f64; 2] {
    let y = if mirror { -p.y } else { p.y };
    [p.x * cos - y * sin, p.x * sin + y * cos]
}

fn fits(source: &[CanonicalPad], target: &[CanonicalPad], theta: f64, mirror: bool) -> bool {
    if source.len() != target.len() {
        return false;
    }
    let (sin, cos) = theta.sin_cos();
    let mut used = vec![false; target.len()];
    for p in source {
        let at = place(p, cos, sin, mirror);
        let hit = target.iter().enumerate().position(|(i, t)| {
            !used[i]
                && t.pin == p.pin
                && (t.x - at[0]).hypot(t.y - at[1]) <= REGISTRATION_TOLERANCE_MM
        });
        match hit {
            Some(i) => used[i] = true,
            None => return false,
        }
    }
    true
}

/// Find how `source` (a contribution's pads) lies on `target` (an
/// instance's pads). `prefer_mirror` is tried first, so a pattern that is
/// symmetric under the mirror resolves to the side the instance is on.
pub fn register(
    source: &[CanonicalPad],
    target: &[CanonicalPad],
    prefer_mirror: bool,
) -> Option<Registration> {
    if source.is_empty() || source.len() != target.len() {
        return None;
    }
    let count = |pads: &[CanonicalPad], pin: &str| pads.iter().filter(|p| p.pin == pin).count();
    // Anchor on the uniquely named pad farthest from the origin: its
    // counterpart fixes the rotation outright.
    let anchor = source
        .iter()
        .filter(|p| {
            p.x.hypot(p.y) > 0.05 && count(source, &p.pin) == 1 && count(target, &p.pin) == 1
        })
        .max_by(|a, b| a.x.hypot(a.y).total_cmp(&b.x.hypot(b.y)));
    for mirror in [prefer_mirror, !prefer_mirror] {
        let mut thetas = Vec::new();
        if let Some(a) = anchor {
            let t = target.iter().find(|t| t.pin == a.pin).unwrap();
            let y = if mirror { -a.y } else { a.y };
            thetas.push(t.y.atan2(t.x) - y.atan2(a.x));
        } else {
            thetas.extend((0..4).map(|k| k as f64 * std::f64::consts::FRAC_PI_2));
        }
        for theta in thetas {
            if fits(source, target, theta, mirror) {
                let determined = source.iter().any(|p| p.x.hypot(p.y) > 0.05);
                let degrees = if determined {
                    let d = theta.to_degrees().rem_euclid(360.0);
                    // Snap float noise to the nearest thousandth of a degree.
                    let d = (d * 1000.0).round() / 1000.0;
                    if d >= 360.0 {
                        0.0
                    } else {
                        d
                    }
                } else {
                    0.0
                };
                return Some(Registration {
                    rotation_deg: degrees,
                    mirror,
                    rotation_determined: determined,
                });
            }
        }
    }
    None
}

