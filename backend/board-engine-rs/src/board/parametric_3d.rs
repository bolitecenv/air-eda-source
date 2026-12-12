//! Pure-Rust parametric 3D STEP component generator.
//!
//! Produces deterministic, multi-solid, colour-coded B-Rep STEP geometry
//! directly from footprint metadata (IPC-7351 / JEDEC naming, real pad
//! coordinates, silkscreen cues and body bounds) without depending on any
//! external KiCad 3D model pack.
//!
//! Coordinates are in the footprint's mechanical local frame:
//! - millimetres
//! - X right, Y up, origin at the footprint origin
//! - Z = 0 on the board face, +Z growing away from the board, -Z through the board (THT tails)
use super::step::{Loop2, ProductRef, Rgb, StepWriter};
use crate::library_state::{FootprintModel, FootprintPad};

const UNITS: f64 = 10.0;

// ── Material palette (linear-ish RGB 0..1 for STEP AP214 & WebGL viewer) ────
const COL_EPOXY_DARK: Rgb = [0.13, 0.13, 0.15];
const COL_PIN1_MARK: Rgb = [0.74, 0.74, 0.76];
const COL_METAL_SILVER: Rgb = [0.82, 0.84, 0.86];
const COL_METAL_STEEL: Rgb = [0.74, 0.77, 0.80];
const COL_METAL_GOLD: Rgb = [0.88, 0.74, 0.24];
const COL_CERAMIC_WHITE: Rgb = [0.90, 0.90, 0.88];
const COL_MLCC_TAN: Rgb = [0.72, 0.52, 0.30];
const COL_FERRITE: Rgb = [0.24, 0.25, 0.28];
const COL_RESISTOR_TOP: Rgb = [0.11, 0.11, 0.13];
const COL_LED_LENS: Rgb = [0.95, 0.83, 0.24];
const COL_LED_CATHODE: Rgb = [0.12, 0.62, 0.26];
const COL_CRYSTAL_BASE: Rgb = [0.22, 0.18, 0.16];
const COL_CRYSTAL_LID: Rgb = [0.83, 0.80, 0.68];
const COL_HOUSING_BLACK: Rgb = [0.15, 0.15, 0.17];
const COL_HOUSING_WHITE: Rgb = [0.92, 0.90, 0.84];
const COL_HOUSING_GREEN: Rgb = [0.14, 0.48, 0.25];
const COL_HOUSING_BLUE: Rgb = [0.14, 0.36, 0.64];
const COL_BUTTON_ACCENT: Rgb = [0.18, 0.18, 0.20];

/// One extruded solid primitive in footprint-local mm (Y up, Z away from board).
#[derive(Clone, Debug)]
pub struct ParametricSolid {
    pub name: String,
    pub outer: Loop2,
    pub holes: Vec<Loop2>,
    pub z0: f64,
    pub z1: f64,
    pub colour: Rgb,
}

/// Result of classifying and generating a footprint's parametric 3D model.
#[derive(Clone, Debug)]
pub enum ParametricOutcome {
    /// Non-physical mechanical feature (mounting hole, fiducial, test point):
    /// no 3D body should be emitted.
    None,
    /// Recognised standard package family with multi-solid parametric geometry.
    Model(ParametricModel),
    /// Unrecognised custom footprint: caller should keep fallback placeholder box.
    Unknown,
}

#[derive(Clone, Debug)]
pub struct ParametricModel {
    pub family: &'static str,
    pub solids: Vec<ParametricSolid>,
    /// Local axis-aligned bounds `[[min_x, min_y, min_z], [max_x, max_y, max_z]]` in mm.
    pub bounds: [[f64; 3]; 2],
    /// Nominal height above the board face (`max_z.max(0.0)`), mm.
    pub height_mm: f64,
}

impl ParametricModel {
    /// Scale all positive-Z geometry so the overall height above the board matches `target_mm`.
    pub fn scale_height_to(&mut self, target_mm: f64) {
        if !target_mm.is_finite() || target_mm <= 1e-4 || self.height_mm <= 1e-4 {
            return;
        }
        let factor = target_mm / self.height_mm;
        if (factor - 1.0).abs() <= 1e-6 {
            return;
        }
        for s in &mut self.solids {
            if s.z0 > 0.0 {
                s.z0 *= factor;
            }
            if s.z1 > 0.0 {
                s.z1 *= factor;
            }
        }
        self.bounds = compute_bounds(&self.solids);
        self.height_mm = self.bounds[1][2].max(0.0);
    }

    /// Mirror all solids across the local X axis (negating Y) for back-side unmirrored footprints.
    pub fn mirrored_y(&self) -> Self {
        let solids: Vec<ParametricSolid> = self
            .solids
            .iter()
            .map(|s| ParametricSolid {
                name: s.name.clone(),
                outer: s.outer.mirror_y(),
                holes: s.holes.iter().map(Loop2::mirror_y).collect(),
                z0: s.z0,
                z1: s.z1,
                colour: s.colour,
            })
            .collect();
        let bounds = compute_bounds(&solids);
        let height_mm = bounds[1][2].max(0.0);
        Self {
            family: self.family,
            solids,
            bounds,
            height_mm,
        }
    }
}

/// Write a parametric model's solids into `writer` as one colour-coded `ProductRef`.
pub fn write_parametric_product(
    writer: &mut StepWriter,
    id: &str,
    name: &str,
    model: &ParametricModel,
) -> ProductRef {
    let mut solid_ids = Vec::with_capacity(model.solids.len());
    for s in &model.solids {
        if s.z1 - s.z0 <= 1e-5 {
            continue;
        }
        let sid = writer.prism(&s.name, &s.outer, &s.holes, s.z0, s.z1);
        writer.colour(sid, s.colour);
        solid_ids.push(sid);
    }
    writer.solid_product(id, name, &solid_ids)
}

/// Render a standalone STEP AP214 file for one parametric model (used by the 3D viewer).
/// Emits the multi-solid product directly (no redundant single-child assembly wrapper) so
/// OpenCASCADE / `occt-import-js` preserves every solid's `STYLED_ITEM` colour.
pub fn render_parametric_step(name: &str, model: &ParametricModel) -> String {
    let mut writer = StepWriter::new();
    let _product = write_parametric_product(&mut writer, name, name, model);
    writer.finish(&format!("{name}.step"), &format!("AIR-eda parametric {name}"))
}

// ── Local pad/body representation in mm (Y up, about footprint origin) ──────

#[derive(Clone, Debug)]
struct LocalPad {
    pin: String,
    cx: f64,
    cy: f64,
    w: f64,
    h: f64,
    tht: bool,
    npth: bool,
}

impl LocalPad {
    fn min_x(&self) -> f64 {
        self.cx - self.w * 0.5
    }
    fn max_x(&self) -> f64 {
        self.cx + self.w * 0.5
    }
    fn min_y(&self) -> f64 {
        self.cy - self.h * 0.5
    }
    fn max_y(&self) -> f64 {
        self.cy + self.h * 0.5
    }
    fn area(&self) -> f64 {
        self.w * self.h
    }
}

struct LocalFootprint {
    body_min: [f64; 2],
    body_max: [f64; 2],
    pads: Vec<LocalPad>,
    silk_min: Option<[f64; 2]>,
    silk_max: Option<[f64; 2]>,
}

impl LocalFootprint {
    fn from_model(model: &FootprintModel, origin: [f64; 2]) -> Self {
        let b = &model.body;
        let (bx, by, bw, bh) = if b.width > 0.0 && b.height > 0.0 {
            (b.x, b.y, b.width, b.height)
        } else {
            (0.0, 0.0, model.width, model.height)
        };
        let body_min = [(bx - origin[0]) / UNITS, -(by + bh - origin[1]) / UNITS];
        let body_max = [(bx + bw - origin[0]) / UNITS, -(by - origin[1]) / UNITS];
        let pads = model
            .pads
            .iter()
            .map(|p| convert_pad(p, origin))
            .collect();
        let mut smin = [f64::INFINITY; 2];
        let mut smax = [f64::NEG_INFINITY; 2];
        let mut has_silk = false;
        for stroke in &model.silk {
            for pt in &stroke.points {
                let x = (pt[0] - origin[0]) / UNITS;
                let y = -(pt[1] - origin[1]) / UNITS;
                smin[0] = smin[0].min(x);
                smin[1] = smin[1].min(y);
                smax[0] = smax[0].max(x);
                smax[1] = smax[1].max(y);
                has_silk = true;
            }
        }
        Self {
            body_min,
            body_max,
            pads,
            silk_min: has_silk.then_some(smin),
            silk_max: has_silk.then_some(smax),
        }
    }

    fn body_size(&self) -> [f64; 2] {
        [
            (self.body_max[0] - self.body_min[0]).max(0.1),
            (self.body_max[1] - self.body_min[1]).max(0.1),
        ]
    }

    fn body_center(&self) -> [f64; 2] {
        [
            0.5 * (self.body_min[0] + self.body_max[0]),
            0.5 * (self.body_min[1] + self.body_max[1]),
        ]
    }
}

fn convert_pad(p: &FootprintPad, origin: [f64; 2]) -> LocalPad {
    let cx = (p.x + p.width * 0.5 - origin[0]) / UNITS;
    let cy = -(p.y + p.height * 0.5 - origin[1]) / UNITS;
    let w = (p.width / UNITS).max(0.05);
    let h = (p.height / UNITS).max(0.05);
    let hole_d = p
        .hole_diameter
        .or(p.hole_width)
        .unwrap_or(0.0)
        / UNITS;
    let tht = p.plated_through.unwrap_or(false) || hole_d > 1e-4;
    let npth = hole_d > 1e-4 && !p.plated_through.unwrap_or(false);
    LocalPad {
        pin: p.pin.clone(),
        cx,
        cy,
        w,
        h,
        tht,
        npth,
    }
}

fn compute_bounds(solids: &[ParametricSolid]) -> [[f64; 3]; 2] {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for s in solids {
        let mut min2 = [f64::INFINITY; 2];
        let mut max2 = [f64::NEG_INFINITY; 2];
        for e in &s.outer.0 {
            e.extend_bounds(&mut min2, &mut max2);
        }
        lo[0] = lo[0].min(min2[0]);
        lo[1] = lo[1].min(min2[1]);
        lo[2] = lo[2].min(s.z0);
        hi[0] = hi[0].max(max2[0]);
        hi[1] = hi[1].max(max2[1]);
        hi[2] = hi[2].max(s.z1);
    }
    if !lo[0].is_finite() {
        return [[0.0; 3], [0.0; 3]];
    }
    [lo, hi]
}

fn build_model(family: &'static str, solids: Vec<ParametricSolid>) -> ParametricOutcome {
    let solids: Vec<ParametricSolid> = solids
        .into_iter()
        .filter(|s| {
            s.z1.is_finite()
                && s.z0.is_finite()
                && s.z1 - s.z0 > 1e-4
                && s.outer.signed_area().abs() > 1e-7
        })
        .collect();
    if solids.is_empty() {
        return ParametricOutcome::Unknown;
    }
    let bounds = compute_bounds(&solids);
    let height_mm = bounds[1][2].max(0.0);
    ParametricOutcome::Model(ParametricModel {
        family,
        solids,
        bounds,
        height_mm,
    })
}

fn rect_solid(name: &str, min: [f64; 2], max: [f64; 2], z0: f64, z1: f64, colour: Rgb) -> ParametricSolid {
    ParametricSolid {
        name: name.to_string(),
        outer: Loop2::rect(min, max),
        holes: Vec::new(),
        z0,
        z1,
        colour,
    }
}

fn rrect_solid(
    name: &str,
    min: [f64; 2],
    max: [f64; 2],
    radius: f64,
    z0: f64,
    z1: f64,
    colour: Rgb,
) -> ParametricSolid {
    ParametricSolid {
        name: name.to_string(),
        outer: Loop2::rounded_rect(min, max, radius),
        holes: Vec::new(),
        z0,
        z1,
        colour,
    }
}

fn cyl_solid(name: &str, center: [f64; 2], r: f64, z0: f64, z1: f64, colour: Rgb) -> ParametricSolid {
    ParametricSolid {
        name: name.to_string(),
        outer: Loop2::circle(center, r),
        holes: Vec::new(),
        z0,
        z1,
        colour,
    }
}

// ── Name parsing helpers ────────────────────────────────────────────────────

fn split_lib_name(raw: &str) -> (&str, &str) {
    match raw.trim().split_once(':') {
        Some((lib, name)) => (lib.trim(), name.trim()),
        None => ("", raw.trim()),
    }
}

/// Extract imperial chip code like `0603` from names like `R_0603_1608Metric` or `LED_0805`.
fn parse_chip_code(name: &str) -> Option<&'static str> {
    let upper = name.to_ascii_uppercase();
    for code in [
        "0201", "0402", "0603", "0805", "1206", "1210", "1812", "2010", "2512",
    ] {
        // Match as a delimited token so e.g. `1206` doesn't match inside random numbers.
        for (idx, _) in upper.match_indices(code) {
            let prev_ok = idx == 0
                || !upper.as_bytes()[idx - 1].is_ascii_digit();
            let next = idx + code.len();
            let next_ok = next == upper.len()
                || !upper.as_bytes()[next].is_ascii_digit();
            if prev_ok && next_ok {
                return Some(code);
            }
        }
    }
    None
}

/// Extract `WxH` mm dimensions from tokens like `7x7mm`, `3.2x2.5mm`, `2.3x2mm`, `5.3x5.3mm`.
fn parse_wxh_mm(name: &str) -> Option<[f64; 2]> {
    let lower = name.to_ascii_lowercase();
    for token in lower.split(['_', '-', ' ']) {
        let stripped = token.strip_suffix("mm").unwrap_or("");
        if let Some((a, b)) = stripped.split_once('x') {
            if let (Ok(w), Ok(h)) = (a.parse::<f64>(), b.parse::<f64>()) {
                if w > 0.2 && w < 200.0 && h > 0.2 && h < 200.0 {
                    return Some([w, h]);
                }
            }
        }
    }
    None
}

/// Extract pitch `P<num>mm` from tokens like `P2.54mm`, `P1.27mm`, `P0.4mm`.
fn parse_pitch_mm(name: &str) -> Option<f64> {
    let lower = name.to_ascii_lowercase();
    for token in lower.split(['_', '-', ' ']) {
        if let Some(rest) = token.strip_prefix('p').and_then(|s| s.strip_suffix("mm")) {
            if let Ok(p) = rest.parse::<f64>() {
                if (0.2..=20.0).contains(&p) {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Extract crystal metric code like `3225`, `2520`, `2016`, `5032`, `7050`.
fn parse_crystal_code(name: &str) -> Option<[f64; 3]> {
    for (code, dims) in [
        ("1612", [1.6, 1.2, 0.45]),
        ("2016", [2.0, 1.6, 0.55]),
        ("2520", [2.5, 2.0, 0.65]),
        ("3215", [3.2, 1.5, 0.75]),
        ("3225", [3.2, 2.5, 0.75]),
        ("4025", [4.0, 2.5, 0.80]),
        ("5032", [5.0, 3.2, 0.90]),
        ("6035", [6.0, 3.5, 1.00]),
        ("7050", [7.0, 5.0, 1.15]),
    ] {
        if name.contains(code) {
            return Some(dims);
        }
    }
    None
}

// ── Public entry point ──────────────────────────────────────────────────────

/// Generate a parametric 3D model for a footprint if it is a known physical
/// package family, `ParametricOutcome::None` if it is a non-populated feature
/// (mounting hole, fiducial, test point), or `ParametricOutcome::Unknown`.
pub fn generate(
    footprint_ref: &str,
    source_footprint: Option<&str>,
    model: &FootprintModel,
    origin: [f64; 2],
) -> ParametricOutcome {
    let effective = source_footprint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| footprint_ref.trim());
    let (lib, name) = split_lib_name(effective);
    let lib_l = lib.to_ascii_lowercase();
    let name_l = name.to_ascii_lowercase();
    let full_l = effective.to_ascii_lowercase();

    // ── Layer 0: Non-populated / mechanical-only features ──────────────────
    if lib_l.contains("mountinghole")
        || lib_l.contains("fiducial")
        || lib_l.contains("testpoint")
        || lib_l == "symbol"
        || lib_l == "connector_wire"
        || lib_l.contains("nettie")
        || lib_l.contains("solderjumper")
        || name_l.starts_with("mountinghole")
        || name_l.starts_with("fiducial")
        || name_l.starts_with("testpoint")
        || name_l.starts_with("solderjumper")
        || name_l.starts_with("nettie")
        || name_l.starts_with("solderwire")
    {
        return ParametricOutcome::None;
    }

    let fp = LocalFootprint::from_model(model, origin);

    // ── Family 1 & 2: SMD Chip Passives & LEDs ─────────────────────────────
    if lib_l.contains("led_smd") || name_l.starts_with("led_") {
        if let Some(out) = gen_smd_led(&name_l, &fp) {
            return out;
        }
    }
    if lib_l.contains("resistor_smd")
        || lib_l.contains("capacitor_smd")
        || lib_l.contains("inductor_smd")
        || lib_l.contains("fuse")
        || lib_l.contains("ferrite")
        || name_l.starts_with("r_")
        || name_l.starts_with("c_")
        || name_l.starts_with("l_")
    {
        // Electrolytic SMD caps have their own cylindrical generator.
        if name_l.starts_with("cp_") || name_l.contains("elec") {
            return gen_electrolytic(&name_l, &fp);
        }
        if let Some(code) = parse_chip_code(name) {
            let kind = if lib_l.contains("resistor") || name_l.starts_with("r_") {
                ChipKind::Resistor
            } else if lib_l.contains("capacitor") || name_l.starts_with("c_") {
                ChipKind::Capacitor
            } else {
                ChipKind::Inductor
            };
            return gen_smd_chip(kind, code, &fp);
        }
    }

    // ── Family 9: Electrolytic / Radial Cylindrical Capacitors ─────────────
    if name_l.starts_with("cp_") || name_l.contains("cp_elec") || name_l.contains("cp_radial") {
        return gen_electrolytic(&name_l, &fp);
    }

    // ── Family 3: QFN / DFN / WSON / LGA ──────────────────────────────────
    if lib_l.contains("dfn_qfn")
        || name_l.starts_with("qfn")
        || name_l.starts_with("dfn")
        || name_l.starts_with("vqfn")
        || name_l.starts_with("tqfn")
        || name_l.starts_with("uqfn")
        || name_l.starts_with("wson")
        || name_l.starts_with("uson")
        || name_l.starts_with("lga")
        || name_l.contains("_qfn")
        || name_l.contains("_dfn")
    {
        return gen_qfn_dfn(name, &fp);
    }

    // ── Family 5: Crystals & Oscillators ───────────────────────────────────
    if lib_l.contains("crystal")
        || lib_l.contains("oscillator")
        || name_l.starts_with("crystal")
        || name_l.starts_with("oscillator")
    {
        return gen_crystal(name, &fp);
    }

    // ── Family 7: USB Receptacles ──────────────────────────────────────────
    if lib_l.contains("connector_usb") || name_l.contains("usb_c") || name_l.contains("usb_micro") || name_l.contains("usb_mini") || name_l.contains("usb_a") {
        return gen_usb(name, &fp);
    }

    // ── Family 6: Pin Headers & Pin Sockets ────────────────────────────────
    if lib_l.contains("pinheader")
        || lib_l.contains("pinsocket")
        || name_l.starts_with("pinheader")
        || name_l.starts_with("pinsocket")
    {
        return gen_pin_header(name, &fp);
    }

    // ── Family 8: Switches & Tactile Buttons ───────────────────────────────
    if lib_l.contains("button_switch")
        || name_l.starts_with("sw_")
        || name_l.contains("tactile")
    {
        return gen_switch(name, &fp);
    }

    // ── Family 4: Leaded SMD ICs (SOIC/VSSOP/TSSOP/QFP/SOT/TO/Diodes) ─────
    if lib_l.contains("package_so")
        || lib_l.contains("package_qfp")
        || lib_l.contains("package_to_sot_smd")
        || lib_l.contains("diode_smd")
        || name_l.starts_with("soic")
        || name_l.starts_with("sop-")
        || name_l.starts_with("ssop")
        || name_l.starts_with("vssop")
        || name_l.starts_with("msop")
        || name_l.starts_with("tssop")
        || name_l.starts_with("tsop")
        || name_l.starts_with("lqfp")
        || name_l.starts_with("tqfp")
        || name_l.starts_with("qfp")
        || name_l.starts_with("sot-23")
        || name_l.starts_with("sot-223")
        || name_l.starts_with("sot-89")
        || name_l.starts_with("sot-323")
        || name_l.starts_with("sot-363")
        || name_l.starts_with("sc-70")
        || name_l.starts_with("to-252")
        || name_l.starts_with("to-263")
        || name_l.starts_with("sod-")
        || name_l.starts_with("d_sod")
        || name_l.starts_with("d_sma")
        || name_l.starts_with("d_smb")
        || name_l.starts_with("d_smc")
    {
        return gen_leaded_ic(name, &fp);
    }

    // ── Family 10a: THT DIP ICs ────────────────────────────────────────────
    if lib_l.contains("package_dip") || name_l.starts_with("dip-") {
        return gen_dip(name, &fp);
    }

    // ── Family 10b: Shrouded Wire-to-Board Connectors & Terminal Blocks ────
    if lib_l.contains("connector_jst")
        || lib_l.contains("connector_molex")
        || lib_l.contains("connector_phoenix")
        || lib_l.contains("terminalblock")
        || full_l.contains("jst_")
        || full_l.contains("molex_")
        || full_l.contains("phoenixcontact")
    {
        return gen_shrouded_connector(name, &lib_l, &fp);
    }

    ParametricOutcome::Unknown
}

// ── Family 1: SMD Chip Passive ──────────────────────────────────────────────

#[derive(Clone, Copy)]
enum ChipKind {
    Resistor,
    Capacitor,
    Inductor,
}

fn chip_dimensions(kind: ChipKind, code: &str) -> [f64; 3] {
    // [length, width, height] in mm
    match (code, kind) {
        ("0201", ChipKind::Resistor) => [0.60, 0.30, 0.23],
        ("0201", _) => [0.60, 0.30, 0.30],
        ("0402", ChipKind::Resistor) => [1.00, 0.50, 0.35],
        ("0402", _) => [1.00, 0.50, 0.50],
        ("0603", ChipKind::Resistor) => [1.60, 0.80, 0.45],
        ("0603", ChipKind::Capacitor) => [1.60, 0.80, 0.80],
        ("0603", ChipKind::Inductor) => [1.60, 0.80, 0.80],
        ("0805", ChipKind::Resistor) => [2.00, 1.25, 0.55],
        ("0805", ChipKind::Capacitor) => [2.00, 1.25, 1.25],
        ("0805", ChipKind::Inductor) => [2.00, 1.25, 0.90],
        ("1206", ChipKind::Resistor) => [3.20, 1.60, 0.60],
        ("1206", ChipKind::Capacitor) => [3.20, 1.60, 1.60],
        ("1206", ChipKind::Inductor) => [3.20, 1.60, 1.10],
        ("1210", ChipKind::Resistor) => [3.20, 2.50, 0.60],
        ("1210", _) => [3.20, 2.50, 1.80],
        ("1812", _) => [4.50, 3.20, 2.00],
        ("2010", _) => [5.00, 2.50, 0.65],
        ("2512", _) => [6.30, 3.20, 0.65],
        _ => [1.60, 0.80, 0.55],
    }
}

fn chip_axis(fp: &LocalFootprint) -> (bool, [f64; 2]) {
    if fp.pads.len() >= 2 {
        let p0 = &fp.pads[0];
        let p1 = &fp.pads[1];
        let horiz = (p1.cx - p0.cx).abs() >= (p1.cy - p0.cy).abs();
        let center = [0.5 * (p0.cx + p1.cx), 0.5 * (p0.cy + p1.cy)];
        (horiz, center)
    } else {
        let sz = fp.body_size();
        (sz[0] >= sz[1], fp.body_center())
    }
}

fn gen_smd_chip(kind: ChipKind, code: &str, fp: &LocalFootprint) -> ParametricOutcome {
    let [len, wid, h] = chip_dimensions(kind, code);
    let (horiz, c) = chip_axis(fp);
    let cap = (len * 0.21).clamp(0.15, 0.65);
    let mut solids = Vec::with_capacity(4);

    let box_along = |u0: f64, u1: f64, v0: f64, v1: f64| -> ([f64; 2], [f64; 2]) {
        if horiz {
            ([c[0] + u0, c[1] + v0], [c[0] + u1, c[1] + v1])
        } else {
            ([c[0] + v0, c[1] + u0], [c[0] + v1, c[1] + u1])
        }
    };

    let hl = len * 0.5;
    let hw = wid * 0.5;
    // Two silver metallized end terminations.
    let (lo, hi) = box_along(-hl, -hl + cap, -hw, hw);
    solids.push(rect_solid("term_1", lo, hi, 0.0, h, COL_METAL_SILVER));
    let (lo, hi) = box_along(hl - cap, hl, -hw, hw);
    solids.push(rect_solid("term_2", lo, hi, 0.0, h, COL_METAL_SILVER));

    // Central body slightly inset in width & height to show terminal wrap.
    let inset = (wid * 0.03).min(0.03);
    let (lo, hi) = box_along(-hl + cap, hl - cap, -(hw - inset), hw - inset);
    match kind {
        ChipKind::Resistor => {
            let split = h * 0.72;
            solids.push(rect_solid("substrate", lo, hi, 0.02, split, COL_CERAMIC_WHITE));
            solids.push(rect_solid("film", lo, hi, split, h - 0.01, COL_RESISTOR_TOP));
        }
        ChipKind::Capacitor => {
            solids.push(rect_solid("dielectric", lo, hi, 0.02, h - 0.02, COL_MLCC_TAN));
        }
        ChipKind::Inductor => {
            solids.push(rect_solid("ferrite", lo, hi, 0.02, h - 0.02, COL_FERRITE));
        }
    }

    let family = match kind {
        ChipKind::Resistor => "smd_resistor",
        ChipKind::Capacitor => "smd_capacitor",
        ChipKind::Inductor => "smd_inductor",
    };
    build_model(family, solids)
}

// ── Family 2: SMD LED ───────────────────────────────────────────────────────

fn gen_smd_led(name_l: &str, fp: &LocalFootprint) -> Option<ParametricOutcome> {
    let code = parse_chip_code(name_l)?;
    let [len, wid, h]: [f64; 3] = match code {
        "0402" => [1.00, 0.50, 0.45],
        "0603" => [1.60, 0.80, 0.60],
        "0805" => [2.00, 1.25, 0.80],
        "1206" => [3.20, 1.60, 1.10],
        _ => [1.60, 0.80, 0.65],
    };
    let (horiz, c) = chip_axis(fp);
    let hl = len * 0.5;
    let hw = wid * 0.5;
    let cap = (len * 0.18).clamp(0.16, 0.50);
    let box_along = |u0: f64, u1: f64, v0: f64, v1: f64| -> ([f64; 2], [f64; 2]) {
        if horiz {
            ([c[0] + u0, c[1] + v0], [c[0] + u1, c[1] + v1])
        } else {
            ([c[0] + v0, c[1] + u0], [c[0] + v1, c[1] + u1])
        }
    };
    let base_h = h * 0.42;
    let mut solids = Vec::with_capacity(5);
    // End electrodes
    let (lo, hi) = box_along(-hl, -hl + cap, -hw, hw);
    solids.push(rect_solid("term_k", lo, hi, 0.0, base_h, COL_METAL_GOLD));
    let (lo, hi) = box_along(hl - cap, hl, -hw, hw);
    solids.push(rect_solid("term_a", lo, hi, 0.0, base_h, COL_METAL_GOLD));
    // White carrier
    let (lo, hi) = box_along(-hl + cap, hl - cap, -hw, hw);
    solids.push(rect_solid("carrier", lo, hi, 0.0, base_h, COL_CERAMIC_WHITE));
    // Cathode mark on pad 1 side (typically -U)
    let k_side = fp
        .pads
        .iter()
        .find(|p| p.pin == "1" || p.pin.eq_ignore_ascii_case("K"))
        .map(|p| {
            let v = if horiz { p.cx - c[0] } else { p.cy - c[1] };
            if v <= 0.0 { -1.0 } else { 1.0 }
        })
        .unwrap_or(-1.0);
    let (lo, hi) = if k_side < 0.0 {
        box_along(-hl + cap * 0.8, -hl + cap * 1.4, -hw * 0.75, hw * 0.75)
    } else {
        box_along(hl - cap * 1.4, hl - cap * 0.8, -hw * 0.75, hw * 0.75)
    };
    solids.push(rect_solid(
        "cathode_mark",
        lo,
        hi,
        base_h,
        base_h + 0.04,
        COL_LED_CATHODE,
    ));
    // Central emitter lens
    let lens_l = (len - 2.0 * cap) * 0.85;
    let lens_w = wid * 0.88;
    let (lo, hi) = box_along(-lens_l * 0.5, lens_l * 0.5, -lens_w * 0.5, lens_w * 0.5);
    solids.push(rrect_solid("lens", lo, hi, lens_w * 0.18, base_h, h, COL_LED_LENS));
    Some(build_model("smd_led", solids))
}

// ── Family 3: QFN / DFN / WSON / LGA ────────────────────────────────────────

fn gen_qfn_dfn(name: &str, fp: &LocalFootprint) -> ParametricOutcome {
    let name_l = name.to_ascii_lowercase();
    let h = if name_l.contains("uqfn") || name_l.contains("xdfn") || name_l.contains("usn") {
        0.55
    } else if name_l.contains("wson") || name_l.contains("vqfn") || name_l.contains("dfn") {
        0.75
    } else {
        0.85
    };

    // Separate central thermal/EP pad(s) from perimeter signal pads.
    let center = fp.body_center();
    let max_area = fp.pads.iter().map(LocalPad::area).fold(0.0_f64, f64::max);
    let mut outer_pads = Vec::new();
    let mut ep_pads = Vec::new();
    for p in &fp.pads {
        let near_center = (p.cx - center[0]).hypot(p.cy - center[1]) < 0.5;
        if fp.pads.len() > 4 && near_center && p.area() > max_area * 0.5 {
            ep_pads.push(p);
        } else if !p.npth {
            outer_pads.push(p);
        }
    }

    // Body dimensions: prefer explicit WxHmm in name, else shrink pad bounding box slightly.
    let (bw, bh) = if let Some([w, hh]) = parse_wxh_mm(name) {
        (w, hh)
    } else if !outer_pads.is_empty() {
        let min_x = outer_pads.iter().map(|p| p.min_x()).fold(f64::INFINITY, f64::min);
        let max_x = outer_pads.iter().map(|p| p.max_x()).fold(f64::NEG_INFINITY, f64::max);
        let min_y = outer_pads.iter().map(|p| p.min_y()).fold(f64::INFINITY, f64::min);
        let max_y = outer_pads.iter().map(|p| p.max_y()).fold(f64::NEG_INFINITY, f64::max);
        ((max_x - min_x - 0.35).max(1.0), (max_y - min_y - 0.35).max(1.0))
    } else {
        let sz = fp.body_size();
        (sz[0], sz[1])
    };

    let bc = if !outer_pads.is_empty() {
        let min_x = outer_pads.iter().map(|p| p.min_x()).fold(f64::INFINITY, f64::min);
        let max_x = outer_pads.iter().map(|p| p.max_x()).fold(f64::NEG_INFINITY, f64::max);
        let min_y = outer_pads.iter().map(|p| p.min_y()).fold(f64::INFINITY, f64::min);
        let max_y = outer_pads.iter().map(|p| p.max_y()).fold(f64::NEG_INFINITY, f64::max);
        [0.5 * (min_x + max_x), 0.5 * (min_y + max_y)]
    } else {
        center
    };

    let bmin = [bc[0] - bw * 0.5, bc[1] - bh * 0.5];
    let bmax = [bc[0] + bw * 0.5, bc[1] + bh * 0.5];

    let mut solids = Vec::with_capacity(outer_pads.len() + 4);
    let corner_r = (bw.min(bh) * 0.03).clamp(0.05, 0.25);
    solids.push(rrect_solid("body", bmin, bmax, corner_r, 0.03, h, COL_EPOXY_DARK));

    // Exposed pad under body (if any)
    for (i, ep) in ep_pads.iter().enumerate() {
        solids.push(rect_solid(
            &format!("ep_{i}"),
            [ep.min_x().max(bmin[0] + 0.1), ep.min_y().max(bmin[1] + 0.1)],
            [ep.max_x().min(bmax[0] - 0.1), ep.max_y().min(bmax[1] - 0.1)],
            0.0,
            0.05,
            COL_METAL_SILVER,
        ));
    }

    // Perimeter metallic terminal tabs aligned to each outer pad and body wall.
    for (i, p) in outer_pads.iter().enumerate() {
        // Clip pad to body perimeter + slight 0.04mm side-wettable lip.
        let x0 = p.min_x().max(bmin[0] - 0.04);
        let x1 = p.max_x().min(bmax[0] + 0.04);
        let y0 = p.min_y().max(bmin[1] - 0.04);
        let y1 = p.max_y().min(bmax[1] + 0.04);
        if x1 - x0 > 0.04 && y1 - y0 > 0.04 {
            solids.push(rect_solid(
                &format!("pad_{i}"),
                [x0, y0],
                [x1, y1],
                0.0,
                (h * 0.28).min(0.24),
                COL_METAL_SILVER,
            ));
        }
    }

    // Pin 1 marker dot on top surface.
    add_pin1_marker(&mut solids, &outer_pads, bmin, bmax, h);

    build_model("qfn_dfn", solids)
}

// ── Family 4: Leaded SMD IC (SOIC, VSSOP, TSSOP, QFP, SOT-23, TO-252, Diodes) ─

fn gen_leaded_ic(name: &str, fp: &LocalFootprint) -> ParametricOutcome {
    let name_l = name.to_ascii_lowercase();
    let (default_h, standoff) = if name_l.starts_with("sot-23") {
        (1.10, 0.08)
    } else if name_l.starts_with("sc-70") || name_l.starts_with("sot-323") || name_l.starts_with("sot-363") {
        (0.95, 0.06)
    } else if name_l.starts_with("vssop") || name_l.starts_with("msop") {
        (0.95, 0.08)
    } else if name_l.starts_with("tssop") || name_l.starts_with("ssop") {
        (1.10, 0.10)
    } else if name_l.starts_with("soic") || name_l.starts_with("sop") {
        (1.55, 0.12)
    } else if name_l.starts_with("lqfp") || name_l.starts_with("tqfp") || name_l.starts_with("qfp") {
        (1.50, 0.10)
    } else if name_l.starts_with("sot-223") {
        (1.65, 0.08)
    } else if name_l.starts_with("sot-89") {
        (1.50, 0.04)
    } else if name_l.starts_with("to-252") || name_l.starts_with("to-263") {
        (2.30, 0.08)
    } else if name_l.starts_with("sod-323") || name_l.contains("sod-323") {
        (1.00, 0.05)
    } else if name_l.starts_with("sod-123") || name_l.contains("sod-123") {
        (1.15, 0.05)
    } else if name_l.contains("sma") {
        (2.15, 0.08)
    } else if name_l.contains("smb") || name_l.contains("smc") {
        (2.30, 0.08)
    } else {
        (1.30, 0.10)
    };

    let smd_pads: Vec<&LocalPad> = fp.pads.iter().filter(|p| !p.npth).collect();
    if smd_pads.is_empty() {
        return ParametricOutcome::Unknown;
    }

    let min_x = smd_pads.iter().map(|p| p.min_x()).fold(f64::INFINITY, f64::min);
    let max_x = smd_pads.iter().map(|p| p.max_x()).fold(f64::NEG_INFINITY, f64::max);
    let min_y = smd_pads.iter().map(|p| p.min_y()).fold(f64::INFINITY, f64::min);
    let max_y = smd_pads.iter().map(|p| p.max_y()).fold(f64::NEG_INFINITY, f64::max);
    let pc = [0.5 * (min_x + max_x), 0.5 * (min_y + max_y)];

    // Determine where the pads lie relative to center (left/right, top/bottom, or all 4 sides).
    let mut left_inner = f64::NEG_INFINITY;
    let mut right_inner = f64::INFINITY;
    let mut bot_inner = f64::NEG_INFINITY;
    let mut top_inner = f64::INFINITY;
    let mut has_lr = false;
    let mut has_tb = false;
    for p in &smd_pads {
        let dx = p.cx - pc[0];
        let dy = p.cy - pc[1];
        // Classify pad by whether its long axis or offset is horizontal vs vertical.
        let on_lr = dx.abs() > 0.2 && (p.w >= p.h * 0.9 || dx.abs() >= dy.abs());
        let on_tb = dy.abs() > 0.2 && (p.h > p.w * 1.1 || (!on_lr && dy.abs() > dx.abs()));
        if on_lr && !on_tb {
            has_lr = true;
            if dx < 0.0 {
                left_inner = left_inner.max(p.max_x());
            } else {
                right_inner = right_inner.min(p.min_x());
            }
        } else if on_tb {
            has_tb = true;
            if dy < 0.0 {
                bot_inner = bot_inner.max(p.max_y());
            } else {
                top_inner = top_inner.min(p.min_y());
            }
        }
    }

    // Derive body box between opposing lead rows, falling back to name WxHmm or pad span.
    let named = parse_wxh_mm(name);
    let (bx0, bx1) = if has_lr && right_inner > left_inner + 0.3 {
        // Let body extend slightly past inner pad edges (realistic gull-wing bend clearance).
        let span = right_inner - left_inner;
        let pad_gap = (span * 0.08).min(0.18);
        let x0 = left_inner - pad_gap;
        let x1 = right_inner + pad_gap;
        if let Some([nw, _]) = named {
            // Use named width if it fits reasonably within the outer pad span.
            if nw < (max_x - min_x) * 0.92 && nw > span * 0.6 {
                (pc[0] - nw * 0.5, pc[0] + nw * 0.5)
            } else {
                (x0, x1)
            }
        } else {
            (x0, x1)
        }
    } else if let Some([nw, _]) = named {
        (pc[0] - nw * 0.5, pc[0] + nw * 0.5)
    } else {
        (min_x, max_x)
    };

    let (by0, by1) = if has_tb && top_inner > bot_inner + 0.3 {
        let span = top_inner - bot_inner;
        let pad_gap = (span * 0.08).min(0.18);
        let y0 = bot_inner - pad_gap;
        let y1 = top_inner + pad_gap;
        if let Some([_, nh]) = named {
            if nh < (max_y - min_y) * 0.92 && nh > span * 0.6 {
                (pc[1] - nh * 0.5, pc[1] + nh * 0.5)
            } else {
                (y0, y1)
            }
        } else {
            (y0, y1)
        }
    } else if let Some([_, nh]) = named {
        (pc[1] - nh * 0.5, pc[1] + nh * 0.5)
    } else {
        // Along the pin-row axis, body extends slightly past outer pin edges.
        let margin = 0.25;
        (min_y - margin, max_y + margin)
    };

    let bmin = [bx0.min(bx1), by0.min(by1)];
    let bmax = [bx0.max(bx1), by0.max(by1)];
    let bw = (bmax[0] - bmin[0]).max(0.5);
    let bh = (bmax[1] - bmin[1]).max(0.5);

    let mut solids = Vec::with_capacity(smd_pads.len() * 3 + 2);
    let corner_r = (bw.min(bh) * 0.04).clamp(0.05, 0.22);
    solids.push(rrect_solid(
        "body",
        bmin,
        bmax,
        corner_r,
        standoff,
        default_h,
        COL_EPOXY_DARK,
    ));

    // Gull-wing 3-segment leads connecting each pad to the body wall.
    let lead_t = (default_h * 0.14).clamp(0.10, 0.22);
    let mid_z = (standoff + default_h) * 0.52;
    for (i, p) in smd_pads.iter().enumerate() {
        // Skip pads fully inside the body (e.g. exposed thermal pad).
        if p.cx > bmin[0] + 0.05 && p.cx < bmax[0] - 0.05 && p.cy > bmin[1] + 0.05 && p.cy < bmax[1] - 0.05 {
            solids.push(rect_solid(
                &format!("ep_{i}"),
                [p.min_x(), p.min_y()],
                [p.max_x(), p.max_y()],
                0.0,
                standoff,
                COL_METAL_SILVER,
            ));
            continue;
        }
        let left_of = p.cx < bmin[0];
        let right_of = p.cx > bmax[0];
        let below = p.cy < bmin[1];
        let above = p.cy > bmax[1];
        if left_of || right_of {
            let lead_w = (p.h * 0.72).clamp(0.14, 0.90);
            let y0 = p.cy - lead_w * 0.5;
            let y1 = p.cy + lead_w * 0.5;
            let body_edge = if left_of { bmin[0] } else { bmax[0] };
            let outer_x = if left_of {
                p.min_x() + p.w * 0.15
            } else {
                p.max_x() - p.w * 0.15
            };
            let bend_x = if left_of {
                (body_edge - lead_t * 1.4).max(outer_x + 0.08)
            } else {
                (body_edge + lead_t * 1.4).min(outer_x - 0.08)
            };
            // Foot on pad
            solids.push(rect_solid(
                &format!("lead_{i}_foot"),
                [outer_x.min(bend_x), y0],
                [outer_x.max(bend_x), y1],
                0.0,
                lead_t,
                COL_METAL_SILVER,
            ));
            // Rising leg
            let leg_lo = (bend_x - lead_t * 0.5).min(bend_x + lead_t * 0.5);
            let leg_hi = leg_lo + lead_t;
            solids.push(rect_solid(
                &format!("lead_{i}_leg"),
                [leg_lo, y0],
                [leg_hi, y1],
                lead_t,
                mid_z,
                COL_METAL_SILVER,
            ));
            // Shoulder into body
            let into = if left_of { body_edge + 0.12 } else { body_edge - 0.12 };
            solids.push(rect_solid(
                &format!("lead_{i}_sh"),
                [bend_x.min(into), y0],
                [bend_x.max(into), y1],
                (mid_z - lead_t).max(standoff),
                mid_z,
                COL_METAL_SILVER,
            ));
        } else if below || above {
            let lead_w = (p.w * 0.72).clamp(0.14, 0.90);
            let x0 = p.cx - lead_w * 0.5;
            let x1 = p.cx + lead_w * 0.5;
            let body_edge = if below { bmin[1] } else { bmax[1] };
            let outer_y = if below {
                p.min_y() + p.h * 0.15
            } else {
                p.max_y() - p.h * 0.15
            };
            let bend_y = if below {
                (body_edge - lead_t * 1.4).max(outer_y + 0.08)
            } else {
                (body_edge + lead_t * 1.4).min(outer_y - 0.08)
            };
            solids.push(rect_solid(
                &format!("lead_{i}_foot"),
                [x0, outer_y.min(bend_y)],
                [x1, outer_y.max(bend_y)],
                0.0,
                lead_t,
                COL_METAL_SILVER,
            ));
            let leg_lo = bend_y - lead_t * 0.5;
            let leg_hi = leg_lo + lead_t;
            solids.push(rect_solid(
                &format!("lead_{i}_leg"),
                [x0, leg_lo],
                [x1, leg_hi],
                lead_t,
                mid_z,
                COL_METAL_SILVER,
            ));
            let into = if below { body_edge + 0.12 } else { body_edge - 0.12 };
            solids.push(rect_solid(
                &format!("lead_{i}_sh"),
                [x0, bend_y.min(into)],
                [x1, bend_y.max(into)],
                (mid_z - lead_t).max(standoff),
                mid_z,
                COL_METAL_SILVER,
            ));
        }
    }

    if smd_pads.len() >= 3 {
        add_pin1_marker(&mut solids, &smd_pads, bmin, bmax, default_h);
    }

    build_model("leaded_ic", solids)
}

fn add_pin1_marker(
    solids: &mut Vec<ParametricSolid>,
    pads: &[&LocalPad],
    bmin: [f64; 2],
    bmax: [f64; 2],
    top_z: f64,
) {
    let bw = bmax[0] - bmin[0];
    let bh = bmax[1] - bmin[1];
    let r = (bw.min(bh) * 0.07).clamp(0.12, 0.40);
    let inset = r * 2.2;
    let bc = [0.5 * (bmin[0] + bmax[0]), 0.5 * (bmin[1] + bmax[1])];
    let (sx, sy) = pads
        .iter()
        .find(|p| p.pin == "1" || p.pin.eq_ignore_ascii_case("A1"))
        .map(|p| (if p.cx <= bc[0] { -1.0 } else { 1.0 }, if p.cy >= bc[1] { 1.0 } else { -1.0 }))
        .unwrap_or((-1.0, 1.0));
    let mx = if sx < 0.0 { bmin[0] + inset } else { bmax[0] - inset };
    let my = if sy > 0.0 { bmax[1] - inset } else { bmin[1] + inset };
    if mx > bmin[0] + r && mx < bmax[0] - r && my > bmin[1] + r && my < bmax[1] - r {
        solids.push(cyl_solid("pin1", [mx, my], r, top_z, top_z + 0.03, COL_PIN1_MARK));
    }
}

// ── Family 5: SMD Crystal / Oscillator ──────────────────────────────────────

fn gen_crystal(name: &str, fp: &LocalFootprint) -> ParametricOutcome {
    let [bw, bh, h] = parse_crystal_code(name)
        .or_else(|| parse_wxh_mm(name).map(|[w, d]| [w, d, (w.min(d) * 0.30).clamp(0.55, 1.30)]))
        .unwrap_or_else(|| {
            let sz = fp.body_size();
            [sz[0] * 0.88, sz[1] * 0.88, 0.75]
        });
    let c = if !fp.pads.is_empty() {
        let min_x = fp.pads.iter().map(LocalPad::min_x).fold(f64::INFINITY, f64::min);
        let max_x = fp.pads.iter().map(LocalPad::max_x).fold(f64::NEG_INFINITY, f64::max);
        let min_y = fp.pads.iter().map(LocalPad::min_y).fold(f64::INFINITY, f64::min);
        let max_y = fp.pads.iter().map(LocalPad::max_y).fold(f64::NEG_INFINITY, f64::max);
        [0.5 * (min_x + max_x), 0.5 * (min_y + max_y)]
    } else {
        fp.body_center()
    };
    let bmin = [c[0] - bw * 0.5, c[1] - bh * 0.5];
    let bmax = [c[0] + bw * 0.5, c[1] + bh * 0.5];
    let base_top = h * 0.48;
    let mut solids = Vec::with_capacity(8);
    // Ceramic base
    solids.push(rrect_solid(
        "ceramic_base",
        bmin,
        bmax,
        0.10,
        0.04,
        base_top,
        COL_CRYSTAL_BASE,
    ));
    // Metallic corner terminals
    for (i, p) in fp.pads.iter().enumerate() {
        let x0 = p.min_x().max(bmin[0] - 0.05);
        let x1 = p.max_x().min(bmax[0] + 0.05);
        let y0 = p.min_y().max(bmin[1] - 0.05);
        let y1 = p.max_y().min(bmax[1] + 0.05);
        if x1 - x0 > 0.08 && y1 - y0 > 0.08 {
            solids.push(rect_solid(
                &format!("term_{i}"),
                [x0, y0],
                [x1, y1],
                0.0,
                base_top * 0.85,
                COL_METAL_GOLD,
            ));
        }
    }
    // Inset metallic lid
    let inset = (bw.min(bh) * 0.06).clamp(0.08, 0.22);
    solids.push(rrect_solid(
        "metal_lid",
        [bmin[0] + inset, bmin[1] + inset],
        [bmax[0] - inset, bmax[1] - inset],
        0.18,
        base_top,
        h,
        COL_CRYSTAL_LID,
    ));
    build_model("crystal_smd", solids)
}

// ── Family 6: Pin Headers & Pin Sockets ─────────────────────────────────────

fn gen_pin_header(name: &str, fp: &LocalFootprint) -> ParametricOutcome {
    let name_l = name.to_ascii_lowercase();
    let is_socket = name_l.contains("socket");
    let is_horiz = name_l.contains("horizontal");
    let pitch = parse_pitch_mm(name).unwrap_or_else(|| {
        if fp.pads.len() >= 2 {
            let d = (fp.pads[1].cx - fp.pads[0].cx).hypot(fp.pads[1].cy - fp.pads[0].cy);
            if d > 0.5 && d < 6.0 { d } else { 2.54 }
        } else {
            2.54
        }
    });
    let pins: Vec<&LocalPad> = fp.pads.iter().filter(|p| !p.npth).collect();
    if pins.is_empty() {
        return ParametricOutcome::Unknown;
    }
    let is_tht = pins.iter().any(|p| p.tht);
    let pin_w = (pitch * 0.25).clamp(0.32, 0.65);
    let tail_len = if is_tht {
        (pitch * 1.15).clamp(1.8, 3.0)
    } else {
        0.0
    };

    let pmin_x = pins.iter().map(|p| p.cx).fold(f64::INFINITY, f64::min);
    let pmax_x = pins.iter().map(|p| p.cx).fold(f64::NEG_INFINITY, f64::max);
    let pmin_y = pins.iter().map(|p| p.cy).fold(f64::INFINITY, f64::min);
    let pmax_y = pins.iter().map(|p| p.cy).fold(f64::NEG_INFINITY, f64::max);
    let pc = [0.5 * (pmin_x + pmax_x), 0.5 * (pmin_y + pmax_y)];
    let bc = fp.body_center();

    let mut solids = Vec::with_capacity(pins.len() * 2 + 2);

    if is_horiz && !is_socket {
        // Right-angle pin header: determine horizontal mating direction from pads -> body center.
        let vx = bc[0] - pc[0];
        let vy = bc[1] - pc[1];
        let (dir_x, dir_y) = if vx.abs() >= vy.abs() {
            (if vx >= 0.0 { 1.0 } else { -1.0 }, 0.0)
        } else {
            (0.0, if vy >= 0.0 { 1.0 } else { -1.0 })
        };

        // Distinct rows along the mating axis (1-row or 2-row right-angle header).
        let mut row_coords: Vec<f64> = pins
            .iter()
            .map(|p| p.cx * dir_x + p.cy * dir_y)
            .collect();
        row_coords.sort_by(f64::total_cmp);
        let mut rows = Vec::<f64>::new();
        for v in row_coords {
            if rows.last().is_none_or(|&last| (v - last).abs() > pitch * 0.4) {
                rows.push(v);
            }
        }
        let n_rows = rows.len().max(1);
        let front_row = *rows.last().unwrap_or(&0.0);
        let housing_depth = pitch.clamp(1.2, 2.6);
        let housing_h = (n_rows as f64) * pitch;
        let housing_start = front_row + pitch * 0.55;
        let body_far = if dir_x > 0.0 {
            fp.body_max[0]
        } else if dir_x < 0.0 {
            -fp.body_min[0]
        } else if dir_y > 0.0 {
            fp.body_max[1]
        } else {
            -fp.body_min[1]
        };

        let pin_tip = body_far.max(housing_start + housing_depth + pitch * 2.1);

        // Black plastic housing block
        let housing_end = housing_start + housing_depth;
        let (hmin, hmax) = if dir_x != 0.0 {
            let x0 = housing_start * dir_x;
            let x1 = housing_end * dir_x;
            (
                [x0.min(x1), pmin_y - pitch * 0.5],
                [x0.max(x1), pmax_y + pitch * 0.5],
            )
        } else {
            let y0 = housing_start * dir_y;
            let y1 = housing_end * dir_y;
            (
                [pmin_x - pitch * 0.5, y0.min(y1)],
                [pmax_x + pitch * 0.5, y0.max(y1)],
            )
        };
        solids.push(rect_solid("housing", hmin, hmax, 0.0, housing_h, COL_HOUSING_BLACK));

        // L-shaped gold pins: back row bends higher, front row bends lower.
        for (i, p) in pins.iter().enumerate() {
            let along = p.cx * dir_x + p.cy * dir_y;
            let row_idx = rows
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| (*a - along).abs().total_cmp(&(*b - along).abs()))
                .map(|(idx, _)| idx)
                .unwrap_or(0);
            // Outer-most row (furthest from housing) rises highest so pins don't collide.
            let level = (n_rows - 1 - row_idx) as f64;
            let z_center = (level + 0.5) * pitch;
            let z_top = z_center + pin_w * 0.5;
            let z_bot = z_center - pin_w * 0.5;
            // Vertical leg from THT tail up to bend
            solids.push(rect_solid(
                &format!("pin_{i}_v"),
                [p.cx - pin_w * 0.5, p.cy - pin_w * 0.5],
                [p.cx + pin_w * 0.5, p.cy + pin_w * 0.5],
                -tail_len,
                z_top,
                COL_METAL_GOLD,
            ));
            // Horizontal mating bar through housing to tip
            let (lmin, lmax) = if dir_x != 0.0 {
                let x0 = p.cx - dir_x * pin_w * 0.5;
                let x1 = pin_tip * dir_x;
                ([x0.min(x1), p.cy - pin_w * 0.5], [x0.max(x1), p.cy + pin_w * 0.5])
            } else {
                let y0 = p.cy - dir_y * pin_w * 0.5;
                let y1 = pin_tip * dir_y;
                ([p.cx - pin_w * 0.5, y0.min(y1)], [p.cx + pin_w * 0.5, y0.max(y1)])
            };
            solids.push(rect_solid(
                &format!("pin_{i}_h"),
                lmin,
                lmax,
                z_bot,
                z_top,
                COL_METAL_GOLD,
            ));
        }
        return build_model("pin_header_horizontal", solids);
    }

    // Horizontal right-angle PinSocket: rear plastic shroud + perforated front cavities + L-shaped tails.
    if is_horiz && is_socket {
        let vx = bc[0] - pc[0];
        let vy = bc[1] - pc[1];
        let (dir_x, dir_y) = if vx.abs() >= vy.abs() {
            (if vx >= 0.0 { 1.0 } else { -1.0 }, 0.0)
        } else {
            (0.0, if vy >= 0.0 { 1.0 } else { -1.0 })
        };
        let mut row_coords: Vec<f64> = pins
            .iter()
            .map(|p| p.cx * dir_x + p.cy * dir_y)
            .collect();
        row_coords.sort_by(f64::total_cmp);
        let mut rows = Vec::<f64>::new();
        for v in row_coords {
            if rows.last().is_none_or(|&last| (v - last).abs() > pitch * 0.4) {
                rows.push(v);
            }
        }
        let n_rows = rows.len().max(1);
        let front_row = *rows.last().unwrap_or(&0.0);
        let housing_h = (n_rows as f64) * pitch;
        let housing_start = front_row + pitch * 0.55;
        let body_far = if dir_x > 0.0 {
            fp.body_max[0]
        } else if dir_x < 0.0 {
            -fp.body_min[0]
        } else if dir_y > 0.0 {
            fp.body_max[1]
        } else {
            -fp.body_min[1]
        };
        let sock_depth = if pitch <= 1.5 {
            4.6
        } else if pitch <= 2.1 {
            6.5
        } else {
            8.5
        };
        let housing_end = body_far.max(housing_start + sock_depth);
        let pocket_depth = (pitch * 0.65).clamp(0.9, 1.8).min((housing_end - housing_start) * 0.45);
        let pocket_u0 = housing_end - pocket_depth;

        let mut col_coords: Vec<f64> = pins
            .iter()
            .map(|p| if dir_x != 0.0 { p.cy } else { p.cx })
            .collect();
        col_coords.sort_by(f64::total_cmp);
        let mut cols = Vec::<f64>::new();
        for v in col_coords {
            if cols.last().is_none_or(|&last| (v - last).abs() > pitch * 0.4) {
                cols.push(v);
            }
        }
        let vmin = cols.first().copied().unwrap_or(0.0) - pitch * 0.5;
        let vmax = cols.last().copied().unwrap_or(0.0) + pitch * 0.5;
        let uv_rect = |ua: f64, ub: f64, va: f64, vb: f64| -> ([f64; 2], [f64; 2]) {
            if dir_x != 0.0 {
                let x0 = (ua * dir_x).min(ub * dir_x);
                let x1 = (ua * dir_x).max(ub * dir_x);
                ([x0, va.min(vb)], [x1, va.max(vb)])
            } else {
                let y0 = (ua * dir_y).min(ub * dir_y);
                let y1 = (ua * dir_y).max(ub * dir_y);
                ([va.min(vb), y0], [va.max(vb), y1])
            }
        };

        // Rear solid housing body
        let (rmin, rmax) = uv_rect(housing_start, pocket_u0, vmin, vmax);
        solids.push(rect_solid("socket_rear", rmin, rmax, 0.0, housing_h, COL_HOUSING_BLACK));

        // Perforated front mating face + internal gold spring contacts
        let hole_s = (pitch * 0.48).clamp(0.65, 1.30).min(pitch * 0.75);
        let wall_t = (pitch - hole_s) * 0.5;
        let (fmin, fmax) = uv_rect(pocket_u0, housing_end, vmin, vmax);
        solids.push(rect_solid("face_bot", fmin, fmax, 0.0, wall_t, COL_HOUSING_BLACK));
        for r in 1..n_rows {
            let z_mid = (r as f64) * pitch;
            solids.push(rect_solid(
                &format!("face_row_div_{r}"),
                fmin,
                fmax,
                z_mid - wall_t,
                z_mid + wall_t,
                COL_HOUSING_BLACK,
            ));
        }
        solids.push(rect_solid(
            "face_top",
            fmin,
            fmax,
            housing_h - wall_t,
            housing_h,
            COL_HOUSING_BLACK,
        ));

        for r in 0..n_rows {
            let z0 = (r as f64) * pitch + wall_t;
            let z1 = ((r + 1) as f64) * pitch - wall_t;
            let z_mid = 0.5 * (z0 + z1);
            let mut v_cursor = vmin;
            for (c_idx, &vc) in cols.iter().enumerate() {
                let hole_v0 = vc - hole_s * 0.5;
                let hole_v1 = vc + hole_s * 0.5;
                if hole_v0 - v_cursor > 1e-4 {
                    let (wmin, wmax) = uv_rect(pocket_u0, housing_end, v_cursor, hole_v0);
                    solids.push(rect_solid(
                        &format!("septum_{r}_{c_idx}"),
                        wmin,
                        wmax,
                        z0,
                        z1,
                        COL_HOUSING_BLACK,
                    ));
                }
                let cw = hole_s * 0.55;
                let ch = hole_s * 0.35;
                let (cmin, cmax) = uv_rect(
                    pocket_u0,
                    housing_end - pocket_depth * 0.35,
                    vc - cw * 0.5,
                    vc + cw * 0.5,
                );
                solids.push(rect_solid(
                    &format!("contact_{r}_{c_idx}"),
                    cmin,
                    cmax,
                    z_mid - ch * 0.5,
                    z_mid + ch * 0.5,
                    COL_METAL_GOLD,
                ));
                v_cursor = hole_v1;
            }
            if vmax - v_cursor > 1e-4 {
                let (wmin, wmax) = uv_rect(pocket_u0, housing_end, v_cursor, vmax);
                solids.push(rect_solid(
                    &format!("septum_{r}_end"),
                    wmin,
                    wmax,
                    z0,
                    z1,
                    COL_HOUSING_BLACK,
                ));
            }
        }

        // L-shaped THT solder tails entering rear housing
        let tail_z0 = if tail_len > 0.0 { -tail_len } else { 0.0 };
        for (i, p) in pins.iter().enumerate() {
            let along = p.cx * dir_x + p.cy * dir_y;
            let row_idx = rows
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| (*a - along).abs().total_cmp(&(*b - along).abs()))
                .map(|(idx, _)| idx)
                .unwrap_or(0);
            let level = (n_rows - 1 - row_idx) as f64;
            let z_center = (level + 0.5) * pitch;
            let z_top = z_center + pin_w * 0.5;
            let z_bot = z_center - pin_w * 0.5;
            solids.push(rect_solid(
                &format!("pin_{i}_v"),
                [p.cx - pin_w * 0.5, p.cy - pin_w * 0.5],
                [p.cx + pin_w * 0.5, p.cy + pin_w * 0.5],
                tail_z0,
                z_top,
                COL_METAL_SILVER,
            ));
            let v_coord = if dir_x != 0.0 { p.cy } else { p.cx };
            let (lmin, lmax) = uv_rect(
                along - pin_w * 0.5,
                housing_start + 0.3,
                v_coord - pin_w * 0.5,
                v_coord + pin_w * 0.5,
            );
            solids.push(rect_solid(
                &format!("pin_{i}_h"),
                lmin,
                lmax,
                z_bot,
                z_top,
                COL_METAL_SILVER,
            ));
        }
        return build_model("pin_socket_horizontal", solids);
    }

    // Vertical PinHeader or PinSocket
    let hmin = [pmin_x - pitch * 0.5, pmin_y - pitch * 0.5];
    let hmax = [pmax_x + pitch * 0.5, pmax_y + pitch * 0.5];
    if is_socket {
        let sock_h = if pitch <= 1.5 {
            4.6
        } else if pitch <= 2.1 {
            6.5
        } else {
            8.5
        };
        solids.push(rect_solid("socket_body", hmin, hmax, 0.0, sock_h, COL_HOUSING_BLACK));
        for (i, p) in pins.iter().enumerate() {
            if tail_len > 0.0 {
                solids.push(rect_solid(
                    &format!("pin_{i}"),
                    [p.cx - pin_w * 0.5, p.cy - pin_w * 0.5],
                    [p.cx + pin_w * 0.5, p.cy + pin_w * 0.5],
                    -tail_len,
                    0.2,
                    COL_METAL_SILVER,
                ));
            }
        }
        build_model("pin_socket", solids)
    } else {
        let base_h = if pitch <= 1.5 { 1.5 } else { pitch };
        let mating_h = if pitch <= 1.5 { 3.0 } else { 6.0 };
        solids.push(rect_solid("header_base", hmin, hmax, 0.0, base_h, COL_HOUSING_BLACK));
        for (i, p) in pins.iter().enumerate() {
            solids.push(rect_solid(
                &format!("pin_{i}"),
                [p.cx - pin_w * 0.5, p.cy - pin_w * 0.5],
                [p.cx + pin_w * 0.5, p.cy + pin_w * 0.5],
                -tail_len,
                base_h + mating_h,
                COL_METAL_GOLD,
            ));
        }
        build_model("pin_header_vertical", solids)
    }
}

// ── Family 7: USB Receptacles (USB-C, Micro, Mini, A) ───────────────────────

fn gen_usb(name: &str, fp: &LocalFootprint) -> ParametricOutcome {
    let name_l = name.to_ascii_lowercase();
    let (shell_h, nominal_w, wall_t): (f64, f64, f64) = if name_l.contains("usb_c") {
        (3.16, 8.94, 0.42)
    } else if name_l.contains("micro") {
        (2.85, 7.50, 0.38)
    } else if name_l.contains("mini") {
        (4.00, 7.70, 0.42)
    } else {
        (6.50, 13.10, 0.50)
    };

    // Determine opening direction: SMD signal pads sit at the rear, mating opening is opposite.
    let smd_sigs: Vec<&LocalPad> = fp
        .pads
        .iter()
        .filter(|p| !p.tht && !p.npth && !p.pin.is_empty() && !p.pin.starts_with('S'))
        .collect();
    let bc = fp.body_center();
    let (open_dx, open_dy) = if !smd_sigs.is_empty() {
        let sx = smd_sigs.iter().map(|p| p.cx).sum::<f64>() / smd_sigs.len() as f64;
        let sy = smd_sigs.iter().map(|p| p.cy).sum::<f64>() / smd_sigs.len() as f64;
        let vx = bc[0] - sx;
        let vy = bc[1] - sy;
        if vx.abs() >= vy.abs() {
            (if vx >= 0.0 { 1.0 } else { -1.0 }, 0.0)
        } else {
            (0.0, if vy >= 0.0 { 1.0 } else { -1.0 })
        }
    } else {
        (0.0, -1.0)
    };

    // Coordinate mapping: U along opening direction, V across shell width.
    let front_is_y = open_dy != 0.0;
    let body_sz = fp.body_size();
    let shell_w = nominal_w.min(if front_is_y { body_sz[0] } else { body_sz[1] }).max(5.0);

    // Shell bounds in U (from just behind signal pads to front silk/body edge).
    let (u_rear, u_front, v_center) = if front_is_y {
        let sign = open_dy;
        let rear_sig = smd_sigs
            .iter()
            .map(|p| p.cy * sign)
            .fold(f64::INFINITY, f64::min);
        let front_edge = if let (Some(smin), Some(smax)) = (fp.silk_min, fp.silk_max) {
            if sign > 0.0 { smax[1] } else { -smin[1] }
        } else if sign > 0.0 {
            fp.body_max[1]
        } else {
            -fp.body_min[1]
        };
        let rear = if rear_sig.is_finite() {
            rear_sig + 0.5
        } else {
            front_edge - 7.35
        };
        (rear, front_edge, bc[0])
    } else {
        let sign = open_dx;
        let rear_sig = smd_sigs
            .iter()
            .map(|p| p.cx * sign)
            .fold(f64::INFINITY, f64::min);
        let front_edge = if let (Some(smin), Some(smax)) = (fp.silk_min, fp.silk_max) {
            if sign > 0.0 { smax[0] } else { -smin[0] }
        } else if sign > 0.0 {
            fp.body_max[0]
        } else {
            -fp.body_min[0]
        };
        let rear = if rear_sig.is_finite() {
            rear_sig + 0.5
        } else {
            front_edge - 7.35
        };
        (rear, front_edge, bc[1])
    };
    let u0 = u_rear.min(u_front - 3.5);
    let u1 = u_front;

    let uv_rect = |ua: f64, ub: f64, va: f64, vb: f64| -> ([f64; 2], [f64; 2]) {
        if front_is_y {
            let y0 = (ua * open_dy).min(ub * open_dy);
            let y1 = (ua * open_dy).max(ub * open_dy);
            ([v_center + va, y0], [v_center + vb, y1])
        } else {
            let x0 = (ua * open_dx).min(ub * open_dx);
            let x1 = (ua * open_dx).max(ub * open_dx);
            ([x0, v_center + va], [x1, v_center + vb])
        }
    };

    let wall_t = if name_l.contains("usb_c") { 0.36 } else { wall_t };
    let hw = shell_w * 0.5;
    let r_out = if name_l.contains("usb_c") {
        (shell_h * 0.38).min(hw * 0.45)
    } else {
        (shell_h * 0.16).min(0.45)
    };
    let v_out = |z: f64| -> f64 {
        let zc = z.clamp(0.0, shell_h);
        let straight_hw = (hw - r_out).max(0.5);
        if zc < r_out {
            let dz = r_out - zc;
            straight_hw + (r_out * r_out - dz * dz).max(0.0).sqrt()
        } else if zc > shell_h - r_out {
            let dz = zc - (shell_h - r_out);
            straight_hw + (r_out * r_out - dz * dz).max(0.0).sqrt()
        } else {
            hw
        }
    };

    let mut solids = Vec::with_capacity(48);
    // Smooth stadium / obround metallic receptacle shell with flush corners
    let v_bot = v_out(wall_t * 0.5);
    let (lo, hi) = uv_rect(u0, u1, -v_bot, v_bot);
    solids.push(rect_solid("shell_bot", lo, hi, 0.0, wall_t, COL_METAL_STEEL));
    let v_top = v_out(shell_h - wall_t * 0.5);
    let (lo, hi) = uv_rect(u0, u1, -v_top, v_top);
    solids.push(rect_solid("shell_top", lo, hi, shell_h - wall_t, shell_h, COL_METAL_STEEL));

    let mut push_side_band = |idx_tag: &str, z_lo: f64, z_hi: f64, slices: usize| {
        if z_hi - z_lo <= 1e-4 {
            return;
        }
        let step = (z_hi - z_lo) / slices as f64;
        for s in 0..slices {
            let za = z_lo + (s as f64) * step;
            let zb = z_lo + ((s + 1) as f64) * step;
            let vo = v_out(0.5 * (za + zb));
            let vi = (vo - wall_t).max(0.5);
            let (l_lo, l_hi) = uv_rect(u0, u1, -vo, -vi);
            solids.push(rect_solid(&format!("shell_l_{idx_tag}_{s}"), l_lo, l_hi, za, zb, COL_METAL_STEEL));
            let (r_lo, r_hi) = uv_rect(u0, u1, vi, vo);
            solids.push(rect_solid(&format!("shell_r_{idx_tag}_{s}"), r_lo, r_hi, za, zb, COL_METAL_STEEL));
        }
    };
    push_side_band("bot", wall_t, r_out, 3);
    push_side_band("mid", r_out.max(wall_t), (shell_h - r_out).min(shell_h - wall_t), 1);
    push_side_band("top", shell_h - r_out, shell_h - wall_t, 3);

    // Subtle front mating lip collar
    let (lo, hi) = uv_rect(u1 - 0.30, u1, -(hw - r_out).max(1.0), (hw - r_out).max(1.0));
    solids.push(rect_solid("front_lip", lo, hi, shell_h, shell_h + 0.08, COL_METAL_STEEL));

    // Rear insulator and central tongue with gold contacts
    let inner_hw = (hw - r_out * 0.55).max(1.5);
    let (lo, hi) = uv_rect(u0, u0 + 1.15, -inner_hw, inner_hw);
    solids.push(rect_solid("rear_insulator", lo, hi, wall_t, shell_h - wall_t, COL_HOUSING_BLACK));

    let tongue_w = (shell_w - 2.0 * wall_t - 1.5).clamp(2.5, 6.7);
    let tongue_t = (shell_h * 0.20).clamp(0.50, 0.70);
    let mid_z = shell_h * 0.5;
    let t_u0 = u0 + 1.15;
    let t_u1 = (u1 - 0.85).max(t_u0 + 0.5);
    let (lo, hi) = uv_rect(t_u0, t_u1, -tongue_w * 0.5, tongue_w * 0.5);
    solids.push(rect_solid(
        "tongue",
        lo,
        hi,
        mid_z - tongue_t * 0.5,
        mid_z + tongue_t * 0.5,
        COL_HOUSING_BLACK,
    ));
    let n_contacts = if name_l.contains("usb_c") { 8 } else { 5 };
    let contact_span = (tongue_w - 0.9).max(1.5);
    let contact_pitch = contact_span / (n_contacts.max(2) - 1) as f64;
    let contact_w = (contact_pitch * 0.42).clamp(0.14, 0.28);
    for c_idx in 0..n_contacts {
        let vc = -0.5 * contact_span + (c_idx as f64) * contact_pitch;
        let (lo, hi) = uv_rect(t_u0 + 0.25, t_u1 - 0.20, vc - contact_w * 0.5, vc + contact_w * 0.5);
        solids.push(rect_solid(
            &format!("tongue_ct_top_{c_idx}"),
            lo,
            hi,
            mid_z + tongue_t * 0.5,
            mid_z + tongue_t * 0.5 + 0.05,
            COL_METAL_GOLD,
        ));
        solids.push(rect_solid(
            &format!("tongue_ct_bot_{c_idx}"),
            lo,
            hi,
            mid_z - tongue_t * 0.5 - 0.05,
            mid_z - tongue_t * 0.5,
            COL_METAL_GOLD,
        ));
    }

    // Individual rear SMD signal leads + slim rear carrier bar
    if !smd_sigs.is_empty() {
        let sign = if front_is_y { open_dy } else { open_dx };
        let mut lead_entries: Vec<(f64, f64, f64)> = Vec::new();
        for p in &smd_sigs {
            let v_val = (if front_is_y { p.cx } else { p.cy }) - v_center;
            let v_w = if front_is_y { p.w } else { p.h };
            let u_center = (if front_is_y { p.cy } else { p.cx }) * sign;
            let u_len = if front_is_y { p.h } else { p.w };
            let u_rear = u_center - 0.5 * u_len;
            if let Some(existing) = lead_entries.iter_mut().find(|e| (e.0 - v_val).abs() < 0.15) {
                existing.1 = existing.1.max(v_w);
                existing.2 = existing.2.min(u_rear);
            } else {
                lead_entries.push((v_val, v_w, u_rear));
            }
        }
        lead_entries.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut min_v = f64::INFINITY;
        let mut max_v = f64::NEG_INFINITY;
        for (idx, (vc, vw, u_rear)) in lead_entries.iter().enumerate() {
            let lw = (vw * 0.65).clamp(0.18, 0.42);
            let lu0 = (u_rear + 0.12).min(u0 - 0.20);
            min_v = min_v.min(vc - lw * 0.5);
            max_v = max_v.max(vc + lw * 0.5);
            let (lo, hi) = uv_rect(lu0, u0 + 0.05, vc - lw * 0.5, vc + lw * 0.5);
            solids.push(rect_solid(&format!("smd_lead_{idx}"), lo, hi, 0.0, 0.30, COL_METAL_SILVER));
        }
        if min_v < max_v {
            let (lo, hi) = uv_rect(u0 - 0.45, u0, min_v - 0.25, max_v + 0.25);
            solids.push(rect_solid("lead_carrier", lo, hi, 0.30, 0.95, COL_HOUSING_BLACK));
        }
    }

    // Through-hole shield mounting legs aligned flush within [-hw, +hw]
    let tab_w = 0.36;
    for (i, p) in fp.pads.iter().filter(|p| p.tht && !p.npth).enumerate() {
        let th = (if front_is_y { p.h } else { p.w } * 0.55).clamp(0.40, 1.30);
        let pv = (if front_is_y { p.cx } else { p.cy }) - v_center;
        let clamped_v = if pv >= 0.0 {
            pv.min(hw - tab_w * 0.5)
        } else {
            pv.max(-hw + tab_w * 0.5)
        };
        let cu = (if front_is_y { p.cy } else { p.cx }) * (if front_is_y { open_dy } else { open_dx });
        let (lo, hi) = uv_rect(cu - th * 0.5, cu + th * 0.5, clamped_v - tab_w * 0.5, clamped_v + tab_w * 0.5);
        solids.push(rect_solid(
            &format!("shield_tab_{i}"),
            lo,
            hi,
            -1.35,
            r_out.max(0.45),
            COL_METAL_STEEL,
        ));
    }

    build_model("usb_receptacle", solids)
}

// ── Family 8: Tactile & Slide Switches ──────────────────────────────────────

fn gen_switch(name: &str, fp: &LocalFootprint) -> ParametricOutcome {
    let name_l = name.to_ascii_lowercase();
    let is_dip = name_l.contains("dip");
    let is_side = name_l.contains("b3u-3") || name_l.contains("side");
    let sz = fp.body_size();
    let bc = fp.body_center();
    let mut solids = Vec::with_capacity(12);

    if is_dip {
        let body_h = 3.2;
        solids.push(rrect_solid("dip_body", fp.body_min, fp.body_max, 0.20, 0.10, body_h, COL_HOUSING_BLUE));
        // Sliding toggles along the long axis
        let horiz = sz[0] >= sz[1];
        let count = (fp.pads.len() / 2).clamp(1, 12);
        for i in 0..count {
            let t = (i as f64 + 0.5) / count as f64;
            let (lo, hi) = if horiz {
                let x = fp.body_min[0] + 0.6 + t * (sz[0] - 1.2);
                ([x - 0.35, bc[1] - 0.8], [x + 0.35, bc[1] + 0.4])
            } else {
                let y = fp.body_min[1] + 0.6 + t * (sz[1] - 1.2);
                ([bc[0] - 0.8, y - 0.35], [bc[0] + 0.4, y + 0.35])
            };
            solids.push(rect_solid(&format!("act_{i}"), lo, hi, body_h, body_h + 0.7, COL_HOUSING_WHITE));
        }
        return build_model("dip_switch", solids);
    }

    if is_side {
        // Side-actuated micro tactile switch (e.g. Omron B3U-3000P: 3.0 x 2.5 x 1.6 mm)
        let body_h = 1.55;
        // Pads are left & right; button protrudes toward the edge furthest from pad centroid.
        let pcy = if !fp.pads.is_empty() {
            fp.pads.iter().map(|p| p.cy).sum::<f64>() / fp.pads.len() as f64
        } else {
            bc[1]
        };
        let btn_up = (fp.body_max[1] - pcy) >= (pcy - fp.body_min[1]);
        let bw = (sz[0] * 0.70).clamp(2.2, 5.0);
        let bd = (sz[1] * 0.68).clamp(1.8, 4.0);
        let bmin = [bc[0] - bw * 0.5, pcy - bd * 0.5];
        let bmax = [bc[0] + bw * 0.5, pcy + bd * 0.5];
        solids.push(rrect_solid("sw_base", bmin, bmax, 0.15, 0.0, body_h - 0.22, COL_HOUSING_BLACK));
        solids.push(rrect_solid(
            "sw_cover",
            [bmin[0] - 0.05, bmin[1] - 0.05],
            [bmax[0] + 0.05, bmax[1] + 0.05],
            0.15,
            body_h - 0.22,
            body_h,
            COL_METAL_STEEL,
        ));
        // Side button actuator
        let btn_w = (bw * 0.52).clamp(1.0, 2.6);
        let btn_protrude = 0.65;
        let (alo, ahi) = if btn_up {
            ([bc[0] - btn_w * 0.5, bmax[1]], [bc[0] + btn_w * 0.5, bmax[1] + btn_protrude])
        } else {
            ([bc[0] - btn_w * 0.5, bmin[1] - btn_protrude], [bc[0] + btn_w * 0.5, bmin[1]])
        };
        solids.push(rrect_solid(
            "sw_actuator",
            alo,
            ahi,
            0.18,
            0.25,
            body_h - 0.25,
            COL_BUTTON_ACCENT,
        ));
        for (i, p) in fp.pads.iter().filter(|p| !p.npth).enumerate() {
            solids.push(rect_solid(
                &format!("term_{i}"),
                [p.min_x() + 0.08, p.min_y() + 0.15],
                [p.max_x() - 0.08, p.max_y() - 0.15],
                0.0,
                0.35,
                COL_METAL_SILVER,
            ));
        }
        return build_model("tactile_switch", solids);
    }

    // Standard top-actuated tactile push switch
    let min_dim = sz[0].min(sz[1]);
    let base_h = (min_dim * 0.42).clamp(1.2, 3.0);
    let btn_h = (min_dim * 0.26).clamp(0.5, 1.8);
    let bw = (sz[0] * 0.80).max(2.0);
    let bh = (sz[1] * 0.80).max(2.0);
    let bmin = [bc[0] - bw * 0.5, bc[1] - bh * 0.5];
    let bmax = [bc[0] + bw * 0.5, bc[1] + bh * 0.5];
    solids.push(rrect_solid("sw_base", bmin, bmax, 0.20, 0.0, base_h - 0.25, COL_HOUSING_BLACK));
    solids.push(rrect_solid("sw_bezel", bmin, bmax, 0.20, base_h - 0.25, base_h, COL_METAL_STEEL));
    let btn_r = (bw.min(bh) * 0.28).clamp(0.55, 1.8);
    solids.push(cyl_solid("sw_button", bc, btn_r, base_h, base_h + btn_h, COL_BUTTON_ACCENT));
    for (i, p) in fp.pads.iter().filter(|p| !p.npth).enumerate() {
        let z0 = if p.tht { -2.2 } else { 0.0 };
        solids.push(rect_solid(
            &format!("term_{i}"),
            [p.min_x() + 0.08, p.min_y() + 0.08],
            [p.max_x() - 0.08, p.max_y() - 0.08],
            z0,
            0.35,
            COL_METAL_SILVER,
        ));
    }
    build_model("tactile_switch", solids)
}

// ── Family 9: Electrolytic / Cylindrical Capacitors ─────────────────────────

fn gen_electrolytic(name_l: &str, fp: &LocalFootprint) -> ParametricOutcome {
    let sz = fp.body_size();
    let bc = fp.body_center();
    let diam = sz[0].min(sz[1]).clamp(3.0, 25.0);
    let h = if name_l.contains("elec") {
        (diam * 1.15).clamp(4.5, 16.0)
    } else {
        (diam * 1.4).clamp(5.0, 20.0)
    };
    let is_tht = fp.pads.iter().any(|p| p.tht);
    let mut solids = Vec::with_capacity(6);
    let base_h = if is_tht { 0.0 } else { 0.55 };
    if !is_tht {
        let hb = diam * 0.52;
        solids.push(rrect_solid(
            "elec_base",
            [bc[0] - hb, bc[1] - hb],
            [bc[0] + hb, bc[1] + hb],
            0.30,
            0.0,
            base_h,
            COL_HOUSING_BLACK,
        ));
    }
    solids.push(cyl_solid("elec_can", bc, diam * 0.48, base_h, h, COL_METAL_SILVER));
    // Polarity mark strip on top
    solids.push(rect_solid(
        "polarity",
        [bc[0] - diam * 0.40, bc[1] - diam * 0.25],
        [bc[0] - diam * 0.15, bc[1] + diam * 0.25],
        h,
        h + 0.03,
        COL_HOUSING_BLACK,
    ));
    if is_tht {
        for (i, p) in fp.pads.iter().filter(|p| p.tht && !p.npth).enumerate() {
            solids.push(cyl_solid(&format!("lead_{i}"), [p.cx, p.cy], 0.30, -2.5, 0.2, COL_METAL_SILVER));
        }
    }
    build_model("electrolytic_cap", solids)
}

// ── Family 10a: THT DIP IC ──────────────────────────────────────────────────

fn gen_dip(_name: &str, fp: &LocalFootprint) -> ParametricOutcome {
    let pins: Vec<&LocalPad> = fp.pads.iter().filter(|p| !p.npth).collect();
    if pins.is_empty() {
        return ParametricOutcome::Unknown;
    }
    let min_x = pins.iter().map(|p| p.cx).fold(f64::INFINITY, f64::min);
    let max_x = pins.iter().map(|p| p.cx).fold(f64::NEG_INFINITY, f64::max);
    let min_y = pins.iter().map(|p| p.cy).fold(f64::INFINITY, f64::min);
    let max_y = pins.iter().map(|p| p.cy).fold(f64::NEG_INFINITY, f64::max);
    let span_x = max_x - min_x;
    let span_y = max_y - min_y;
    let (bmin, bmax) = if span_y >= span_x {
        ([min_x + 0.6, min_y - 1.2], [max_x - 0.6, max_y + 1.2])
    } else {
        ([min_x - 1.2, min_y + 0.6], [max_x + 1.2, max_y - 0.6])
    };
    let mut solids = Vec::with_capacity(pins.len() + 2);
    solids.push(rrect_solid("dip_body", bmin, bmax, 0.20, 0.5, 3.8, COL_EPOXY_DARK));
    for (i, p) in pins.iter().enumerate() {
        solids.push(rect_solid(
            &format!("pin_{i}"),
            [p.cx - 0.25, p.cy - 0.25],
            [p.cx + 0.25, p.cy + 0.25],
            -2.8,
            1.8,
            COL_METAL_SILVER,
        ));
    }
    add_pin1_marker(&mut solids, &pins, bmin, bmax, 3.8);
    build_model("dip_ic", solids)
}

// ── Family 10b: Shrouded Connectors (JST, Molex, Phoenix, Terminal Blocks) ──

fn gen_shrouded_connector(name: &str, lib_l: &str, fp: &LocalFootprint) -> ParametricOutcome {
    let name_l = name.to_ascii_lowercase();
    let is_green = lib_l.contains("phoenix") || lib_l.contains("terminalblock") || name_l.contains("phoenix");
    let housing_col = if is_green { COL_HOUSING_GREEN } else { COL_HOUSING_WHITE };
    let h = if is_green {
        10.0
    } else if name_l.contains("horizontal") {
        4.5
    } else {
        6.0
    };
    let sz = fp.body_size();
    let wall = (sz[0].min(sz[1]) * 0.14).clamp(0.45, 1.0);
    let mut solids = Vec::with_capacity(fp.pads.len() + 5);
    // Base + 4 shroud walls (open top cavity)
    solids.push(rect_solid("conn_base", fp.body_min, fp.body_max, 0.0, 1.2, housing_col));
    solids.push(rect_solid(
        "wall_s",
        fp.body_min,
        [fp.body_max[0], fp.body_min[1] + wall],
        1.2,
        h,
        housing_col,
    ));
    solids.push(rect_solid(
        "wall_n",
        [fp.body_min[0], fp.body_max[1] - wall],
        fp.body_max,
        1.2,
        h,
        housing_col,
    ));
    solids.push(rect_solid(
        "wall_w",
        [fp.body_min[0], fp.body_min[1] + wall],
        [fp.body_min[0] + wall, fp.body_max[1] - wall],
        1.2,
        h,
        housing_col,
    ));
    solids.push(rect_solid(
        "wall_e",
        [fp.body_max[0] - wall, fp.body_min[1] + wall],
        [fp.body_max[0], fp.body_max[1] - wall],
        1.2,
        h,
        housing_col,
    ));
    for (i, p) in fp.pads.iter().filter(|p| !p.npth).enumerate() {
        let z0 = if p.tht { -2.6 } else { 0.0 };
        solids.push(rect_solid(
            &format!("pin_{i}"),
            [p.cx - 0.25, p.cy - 0.25],
            [p.cx + 0.25, p.cy + 0.25],
            z0,
            (h * 0.72).max(2.0),
            COL_METAL_SILVER,
        ));
    }
    build_model("shrouded_connector", solids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_state::{FootprintBody, FootprintModel, FootprintPad};

    fn pad(pin: &str, x: f64, y: f64, w: f64, h: f64, tht: bool) -> FootprintPad {
        FootprintPad {
            pin: pin.into(),
            x,
            y,
            width: w,
            height: h,
            round: Some(tht),
            shape: Some(if tht { "oval" } else { "rect" }.into()),
            angle: None,
            roundrect_rratio: None,
            plated_through: Some(tht),
            hole_diameter: tht.then_some(10.0),
            hole_shape: None,
            hole_width: tht.then_some(10.0),
            hole_height: tht.then_some(10.0),
            opposite_side: None,
        }
    }

    fn model(w: f64, h: f64, pads: Vec<FootprintPad>) -> FootprintModel {
        FootprintModel {
            width: w,
            height: h,
            body: FootprintBody {
                x: 0.0,
                y: 0.0,
                width: w,
                height: h,
                round: None,
            },
            pads,
            silk: Vec::new(),
        }
    }

    #[test]
    fn mounting_holes_emit_no_body() {
        let m = model(40.0, 40.0, vec![pad("1", 10.0, 10.0, 20.0, 20.0, true)]);
        assert!(matches!(
            generate("MountingHole:MountingHole_2.2mm_M2", None, &m, [20.0, 20.0]),
            ParametricOutcome::None
        ));
    }

    #[test]
    fn smd_chip_and_led_produce_multi_solid_accurate_heights() {
        let m = model(
            30.0,
            14.0,
            vec![
                pad("1", 2.0, 2.0, 9.0, 10.0, false),
                pad("2", 19.0, 2.0, 9.0, 10.0, false),
            ],
        );
        let ParametricOutcome::Model(r) =
            generate("Resistor_SMD:R_0603_1608Metric", None, &m, [15.0, 7.0])
        else {
            panic!("expected parametric resistor");
        };
        assert_eq!(r.family, "smd_resistor");
        assert!(r.solids.len() >= 4);
        assert!((r.height_mm - 0.45).abs() < 1e-6);

        let ParametricOutcome::Model(c) =
            generate("Capacitor_SMD:C_0603_1608Metric", None, &m, [15.0, 7.0])
        else {
            panic!("expected parametric capacitor");
        };
        assert!((c.height_mm - 0.80).abs() < 1e-6);

        let ParametricOutcome::Model(led) =
            generate("LED_SMD:LED_0603_1608Metric", None, &m, [15.0, 7.0])
        else {
            panic!("expected parametric LED");
        };
        assert!((led.height_mm - 0.60).abs() < 1e-6);

        // Standalone STEP output must be valid STEP Part 21 with preserved solid colours.
        let step = render_parametric_step("R_0603", &r);
        assert!(step.starts_with("ISO-10303-21;"));
        assert!(step.contains("MANIFOLD_SOLID_BREP"));
        assert!(step.contains("STYLED_ITEM"));
        assert!(step.contains("MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION"));
        assert!(!step.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE"));
    }

    #[test]
    fn unknown_custom_footprint_returns_unknown() {
        let m = model(20.0, 10.0, vec![pad("1", 0.0, 0.0, 5.0, 10.0, false)]);
        assert!(matches!(
            generate("T:PLAIN", None, &m, [10.0, 5.0]),
            ParametricOutcome::Unknown
        ));
    }

    #[test]
    fn horizontal_pin_header_has_protruding_tails_and_horizontal_pins() {
        let pads = (0..4)
            .map(|i| pad(&(i + 1).to_string(), 9.5, 9.5 + i as f64 * 25.4, 17.0, 17.0, true))
            .collect();
        let m = model(123.5, 110.0, pads);
        let ParametricOutcome::Model(hdr) = generate(
            "Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Horizontal",
            None,
            &m,
            [18.0, 18.0],
        ) else {
            panic!("expected parametric header");
        };
        assert_eq!(hdr.family, "pin_header_horizontal");
        assert!(hdr.bounds[0][2] < -2.0, "THT tail extends below Z=0");
        assert!(hdr.height_mm > 2.4 && hdr.height_mm < 2.7);
        assert!(hdr.bounds[1][0] > 8.0, "pins protrude in +X");
    }

    #[test]
    fn all_parametric_families_produce_valid_watertight_step() {
        let two_smd = model(
            30.0,
            14.0,
            vec![
                pad("1", 2.0, 2.0, 9.0, 10.0, false),
                pad("2", 19.0, 2.0, 9.0, 10.0, false),
            ],
        );
        let sot6 = model(
            46.0,
            36.5,
            vec![
                pad("1", 5.0, 6.5, 13.25, 6.0, false),
                pad("2", 5.0, 16.0, 13.25, 6.0, false),
                pad("3", 5.0, 25.5, 13.25, 6.0, false),
                pad("4", 27.75, 25.5, 13.25, 6.0, false),
                pad("5", 27.75, 16.0, 13.25, 6.0, false),
                pad("6", 27.75, 6.5, 13.25, 6.0, false),
            ],
        );
        let qfn = model(
            80.0,
            80.0,
            vec![
                pad("1", 2.0, 15.0, 8.0, 3.0, false),
                pad("2", 2.0, 60.0, 8.0, 3.0, false),
                pad("3", 70.0, 60.0, 8.0, 3.0, false),
                pad("4", 70.0, 15.0, 8.0, 3.0, false),
                pad("5", 25.0, 25.0, 30.0, 30.0, false),
            ],
        );
        let crystal = model(
            46.0,
            39.0,
            vec![
                pad("1", 5.0, 22.0, 14.0, 12.0, false),
                pad("2", 27.0, 22.0, 14.0, 12.0, false),
                pad("3", 27.0, 5.0, 14.0, 12.0, false),
                pad("4", 5.0, 5.0, 14.0, 12.0, false),
            ],
        );
        let usb = model(
            106.4,
            94.2,
            vec![
                pad("A1", 17.7, 5.0, 6.0, 14.5, false),
                pad("B1", 82.7, 5.0, 6.0, 14.5, false),
                pad("S1", 5.0, 10.9, 10.0, 21.0, true),
                pad("S1", 91.4, 55.2, 10.0, 16.0, true),
            ],
        );
        let tht_hdr = model(
            123.5,
            110.0,
            (0..4)
                .map(|i| pad(&(i + 1).to_string(), 9.5, 9.5 + i as f64 * 25.4, 17.0, 17.0, true))
                .collect(),
        );
        let cases: &[(&str, &FootprintModel, [f64; 2])] = &[
            ("Resistor_SMD:R_0603_1608Metric", &two_smd, [15.0, 7.0]),
            ("Capacitor_SMD:C_0603_1608Metric", &two_smd, [15.0, 7.0]),
            ("Inductor_SMD:L_0805_2012Metric", &two_smd, [15.0, 7.0]),
            ("LED_SMD:LED_0603_1608Metric", &two_smd, [15.0, 7.0]),
            ("Package_TO_SOT_SMD:SOT-23-6", &sot6, [23.0, 19.0]),
            ("Package_DFN_QFN:QFN-56-1EP_7x7mm_P0.4mm", &qfn, [40.0, 40.0]),
            ("Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm", &crystal, [23.0, 19.5]),
            ("Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12", &usb, [53.2, 52.7]),
            ("Button_Switch_SMD:SW_SPST_B3U-3000P", &two_smd, [15.0, 7.0]),
            ("Button_Switch_SMD:SW_SPST_PTS645", &two_smd, [15.0, 7.0]),
            ("Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Horizontal", &tht_hdr, [18.0, 18.0]),
            ("Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical", &tht_hdr, [18.0, 18.0]),
            ("Connector_PinSocket_2.54mm:PinSocket_1x04_P2.54mm_Vertical", &tht_hdr, [18.0, 18.0]),
            ("Capacitor_SMD:CP_Elec_5x5.3", &two_smd, [15.0, 7.0]),
            ("Package_DIP:DIP-8_W7.62mm", &sot6, [23.0, 19.0]),
            ("Connector_JST:JST_PH_B3B-PH-K_1x03_P2.00mm_Vertical", &tht_hdr, [18.0, 18.0]),
        ];
        for &(fp_ref, m, origin) in cases {
            let ParametricOutcome::Model(pm) = generate(fp_ref, None, m, origin) else {
                panic!("expected parametric model for {fp_ref}");
            };
            let step = render_parametric_step(fp_ref, &pm);
            let mut uses = std::collections::BTreeMap::<String, (usize, usize)>::new();
            for line in step.lines().filter(|l| l.contains("ORIENTED_EDGE")) {
                let args = line.split("ORIENTED_EDGE('',*,*,").nth(1).unwrap();
                let (edge, sense) = args.trim_end_matches(");").split_once(',').unwrap();
                let entry = uses.entry(edge.to_string()).or_default();
                if sense == ".T." {
                    entry.0 += 1;
                } else {
                    entry.1 += 1;
                }
            }
            let edges = step.matches("EDGE_CURVE(").count();
            assert_eq!(uses.len(), edges, "{fp_ref}: edge count mismatch");
            assert!(
                uses.values().all(|&(t, f)| t == 1 && f == 1),
                "{fp_ref}: non-manifold edge usage"
            );
        }
    }

    #[test]
    fn non_populated_solder_wire_returns_none() {
        let m = model(31.5, 31.5, vec![pad("1", 5.0, 5.0, 27.5, 27.5, true)]);
        assert!(matches!(
            generate(
                "Connector_Wire:SolderWire-1sqmm_1x01_D1.4mm_OD2.7mm",
                None,
                &m,
                [18.75, 18.75],
            ),
            ParametricOutcome::None
        ));
    }

    #[test]
    fn horizontal_pin_socket_extends_horizontally_with_cavities_and_l_pins() {
        let mut pads = Vec::new();
        for row in 0..6 {
            let y = 9.5 + row as f64 * 25.4;
            pads.push(pad(&(row * 2 + 1).to_string(), 122.0, y, 17.0, 17.0, true));
            pads.push(pad(&(row * 2 + 2).to_string(), 96.6, y, 17.0, 17.0, true));
        }
        let m = FootprintModel {
            width: 148.5,
            height: 162.5,
            body: FootprintBody {
                x: 3.6,
                y: 4.1,
                width: 138.6,
                height: 154.8,
                round: None,
            },
            pads,
            silk: vec![],
        };
        let ParametricOutcome::Model(sock) = generate(
            "Connector_PinSocket_2.54mm:PinSocket_2x06_P2.54mm_Horizontal",
            None,
            &m,
            [130.5, 18.0],
        ) else {
            panic!("expected horizontal pin socket");
        };
        assert_eq!(sock.family, "pin_socket_horizontal");
        assert!((sock.height_mm - 5.08).abs() < 1e-6);
        assert!(sock.bounds[0][0] <= -12.0, "socket should extend horizontally toward mating edge");
        assert!(sock.solids.iter().any(|s| s.name.starts_with("contact_")));
        assert!(sock.solids.iter().any(|s| s.name.ends_with("_h")));
    }

    #[test]
    fn usb_c_receptacle_has_stadium_shell_and_individual_smd_leads() {
        let mut pads = vec![
            pad("S1", 5.0, 10.9, 10.0, 21.0, true),
            pad("S1", 5.0, 55.2, 10.0, 16.0, true),
            pad("S1", 91.4, 10.9, 10.0, 21.0, true),
            pad("S1", 91.4, 55.2, 10.0, 16.0, true),
        ];
        for (pin, x, w) in [
            ("A1", 17.7, 6.0),
            ("A4", 25.7, 6.0),
            ("A5", 39.2, 3.0),
            ("A7", 54.2, 3.0),
            ("A9", 74.7, 6.0),
            ("A12", 82.7, 6.0),
        ] {
            pads.push(pad(pin, x, 5.0, w, 14.5, false));
        }
        let m = FootprintModel {
            width: 106.4,
            height: 94.2,
            body: FootprintBody {
                x: 3.0,
                y: 3.0,
                width: 100.4,
                height: 89.3,
                round: None,
            },
            pads,
            silk: vec![],
        };
        let ParametricOutcome::Model(usb) = generate(
            "Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12",
            None,
            &m,
            [53.2, 52.7],
        ) else {
            panic!("expected USB-C parametric model");
        };
        assert_eq!(usb.family, "usb_receptacle");
        let lead_count = usb.solids.iter().filter(|s| s.name.starts_with("smd_lead_")).count();
        assert_eq!(lead_count, 6);
        assert!(usb.solids.iter().any(|s| s.name.starts_with("shell_l_bot_")));
        assert!(usb.solids.iter().any(|s| s.name.starts_with("tongue_ct_top_")));
    }
}
